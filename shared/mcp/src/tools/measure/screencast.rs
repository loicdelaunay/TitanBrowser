//! Enregistrement vidéo de la page.
//!
//! Les moteurs récents filment eux-mêmes (`Page.startScreenRecording`, mp4).
//! Sinon la page envoie ses images une à une (`Page.startScreencast`) : elles
//! forment un AVI, converti en mp4 si ffmpeg est là.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Instant;

use base64::Engine as _;
use serde_json::{Value, json};

use super::avi::Avi;
use super::{BASE64, create, evaluate, output_file, read_stream};
use crate::ctx::{Backend, CDP_TIMEOUT, Ctx, Output, PageId, flag, lock};
use crate::tools::{Tool, page_id};

#[derive(Default)]
pub struct State(Option<Recording>);

enum Recording {
    /// Le moteur filme : flux à lire à la fin.
    Engine { stream: String, path: PathBuf },
    /// Images reçues une à une, écrites par un thread. Fermer l'envoi le termine.
    Frames { sender: Sender<Frame>, writer: JoinHandle<Result<(), String>>, avi: PathBuf, path: PathBuf },
}

pub struct Frame {
    data: String,
    session: Value,
    /// Date de l'image, en secondes.
    time: Option<f64>,
}

impl State {
    pub fn frame(&mut self, params: &Value) {
        if let Some(Recording::Frames { sender, .. }) = &self.0 {
            let data = params["data"].as_str().unwrap_or_default().to_owned();
            let _ = sender.send(Frame { data, session: params["sessionId"].clone(), time: params["metadata"]["timestamp"].as_f64() });
        }
    }
}

pub const START: Tool = Tool {
    name: "screencast_start",
    description: "Commence à filmer la page. Vidéo mp4 ; avec un moteur ancien et sans ffmpeg, vidéo .avi (la réponse le dit).",
    read_only: false,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("filePath", json!({ "type": "string", "description": "Chemin absolu de la vidéo (.mp4). Sans lui, un fichier temporaire." })),
            ("browserWindow", json!({ "type": "boolean", "description": "Filmer toute la fenêtre du navigateur : non pris en charge par TitanFox, seule la page est filmée." })),
        ]
    },
    run: start,
};

pub const STOP: Tool = Tool {
    name: "screencast_stop",
    description: "Arrête de filmer la page et enregistre la vidéo.",
    read_only: false,
    concurrent: false,
    params: || vec![page_id()],
    run: stop,
};

fn start(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    if flag(args, "browserWindow") == Some(true) {
        return Err("TitanFox ne filme que la page, pas la fenêtre du navigateur : recommencez sans browserWindow".into());
    }
    let page = ctx.web_page(args)?.id;
    let state = ctx.sessions.page(page);
    if lock(&state.measure).screencast.0.is_some() {
        return Err("un enregistrement est déjà en cours : arrêtez-le avec screencast_stop".into());
    }
    let path = output_file(ctx, args["filePath"].as_str(), "video", ".mp4")?;
    // Le fichier est créé tout de suite : un dossier absent se sait au départ.
    drop(create(&path)?);

    // Sans limite, le moteur réduit les images : la vraie taille de la page.
    let size = evaluate(ctx, page, "[Math.round(innerWidth * devicePixelRatio), Math.round(innerHeight * devicePixelRatio)]")?;
    let (width, height) = (size[0].as_u64().unwrap_or(1280).max(1), size[1].as_u64().unwrap_or(720).max(1));
    let recording = match ctx.cdp(page, "Page.startScreenRecording", json!({ "maxWidth": width, "maxHeight": height })) {
        Ok(reply) if reply["stream"].is_string() => Recording::Engine { stream: reply["stream"].as_str().unwrap_or_default().to_owned(), path: path.clone() },
        _ => record_frames(ctx, page, &path)?,
    };
    let frames = matches!(recording, Recording::Frames { .. });
    lock(&state.measure).screencast.0 = Some(recording);
    if frames {
        let options = json!({ "format": "jpeg", "quality": 80, "maxWidth": width, "maxHeight": height });
        if let Err(error) = ctx.cdp(page, "Page.enable", json!({})).and_then(|_| ctx.cdp(page, "Page.startScreencast", options)) {
            lock(&state.measure).screencast.0 = None;
            return Err(error);
        }
    }
    Ok(Output::text(format!("La page est filmée. La vidéo ira dans {} ; screencast_stop l'arrête.", path.display())))
}

/// Prépare la réception des images : un thread les écrit et en accuse
/// réception, sans quoi le moteur n'envoie pas les suivantes.
fn record_frames(ctx: &Ctx, page: PageId, path: &Path) -> Result<Recording, String> {
    ctx.backend.watch(page, &["Page.screencastFrame"])?;
    let avi = path.with_extension("avi");
    let video = Avi::new(create(&avi)?).map_err(|error| error.to_string())?;
    let (sender, receiver) = channel();
    let backend = ctx.backend.clone();
    let writer = std::thread::spawn(move || write_frames(&*backend, page, video, receiver));
    Ok(Recording::Frames { sender, writer, avi, path: path.to_owned() })
}

fn write_frames(backend: &dyn Backend, page: PageId, mut video: Avi, frames: Receiver<Frame>) -> Result<(), String> {
    let mut first = None;
    let mut last = (0., Instant::now());
    for frame in frames {
        // Une erreur ici veut dire que la page se ferme : la boucle va finir.
        let _ = backend.cdp(page, None, "Page.screencastFrameAck", json!({ "sessionId": frame.session }), CDP_TIMEOUT);
        let date = frame.time.unwrap_or(first.unwrap_or(0.) + last.0 + last.1.elapsed().as_secs_f64());
        let time = date - *first.get_or_insert(date);
        let jpeg = BASE64.decode(&frame.data).map_err(|error| error.to_string())?;
        video.add(time, jpeg).map_err(|error| error.to_string())?;
        last = (time, Instant::now());
    }
    if first.is_none() {
        return Err("la page n'a envoyé aucune image : est-elle affichée ?".into());
    }
    video.finish(last.0 + last.1.elapsed().as_secs_f64()).map(drop).map_err(|error| error.to_string())
}

fn stop(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?.id;
    let state = ctx.sessions.page(page);
    let recording = lock(&state.measure).screencast.0.take().ok_or("aucun enregistrement en cours sur cette page")?;
    match recording {
        Recording::Engine { stream, path } => {
            ctx.cdp(page, "Page.stopScreenRecording", json!({}))?;
            read_stream(ctx, page, &stream, &mut create(&path)?)?;
            if std::fs::metadata(&path).is_ok_and(|file| file.len() == 0) {
                return Err("le moteur a rendu une vidéo vide : la page est-elle affichée ?".into());
            }
            Ok(Output::text(format!("Enregistrement arrêté. Vidéo : {}", path.display())))
        },
        Recording::Frames { sender, writer, avi, path } => {
            let stopped = ctx.cdp(page, "Page.stopScreencast", json!({}));
            drop(sender);
            writer.join().map_err(|_| "l'écriture de la vidéo a échoué")??;
            stopped?;
            if convert(ctx, &avi, &path) {
                let _ = std::fs::remove_file(&avi);
                return Ok(Output::text(format!("Enregistrement arrêté. Vidéo : {}", path.display())));
            }
            // Le fichier mp4 réservé au départ est resté vide.
            let _ = std::fs::remove_file(&path);
            Ok(Output::text(format!("Enregistrement arrêté. Sans ffmpeg, la vidéo est en .avi (MJPEG) et non en .mp4 : {}", avi.display())))
        },
    }
}

/// Convertit en mp4 par le ffmpeg du navigateur ou celui du PATH.
fn convert(ctx: &Ctx, avi: &Path, mp4: &Path) -> bool {
    let program = ctx.browser("ffmpeg", json!({})).ok().and_then(|path| path.as_str().map(str::to_owned)).unwrap_or_else(|| "ffmpeg".into());
    let mut command = Command::new(program);
    command.args(["-loglevel", "error", "-y", "-i"]).arg(avi);
    // H.264 veut des dimensions paires ; `yuv420p` se lit partout.
    command.args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-movflags", "+faststart"]).arg(mp4);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.status().is_ok_and(|status| status.success()) && std::fs::metadata(mp4).is_ok_and(|file| file.len() > 0)
}

