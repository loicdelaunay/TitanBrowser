//! Vidéos et musiques des sites (YouTube…) : qualités proposées, puis
//! téléchargement et conversion en MP4 ou en MP3.
//!
//! Le travail est fait par yt-dlp (recherche et téléchargement) et ffmpeg
//! (conversion), voir `tools.rs`. Une page ne choisit que des valeurs de
//! [`MediaRequest`], toutes vérifiées : elle n'écrit jamais de ligne de commande.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::session::{PrivateFile, Session};
use crate::tools::Tools;
use crate::{Inner, Job, Stage, State, lock, names};

/// Ce qui est demandé (reçu d'une page : tout est vérifié par [`MediaRequest::check`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaRequest {
    pub url: String,
    /// Titre affiché en attendant celui du site.
    #[serde(default)]
    pub title: String,
    pub output: Output,
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// Au nom du compte de l'utilisateur. La session elle-même n'est pas ici :
    /// elle ne doit pas être enregistrée avec le téléchargement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum Output {
    Mp3 {
        /// Débit en kbit/s ; 0 : variable (la meilleure qualité utile).
        #[serde(default)]
        kbps: u32,
        #[serde(default)]
        mono: bool,
    },
    Mp4 {
        /// Hauteur d'image (1080, 720…).
        height: u32,
        /// Format précis, donné par [`probe`].
        #[serde(default)]
        id: String,
        #[serde(default)]
        compression: Compression,
        /// Débit du son en kbit/s, si la vidéo est convertie.
        #[serde(default = "default_audio")]
        audio_kbps: u32,
    },
}

fn default_audio() -> u32 {
    128
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "codec", rename_all = "snake_case")]
pub enum Compression {
    /// Telle que le site la donne, sans perte.
    #[default]
    None,
    /// Qualité constante (CRF : plus petit, plus beau).
    H264 { crf: u32 },
    H265 { crf: u32 },
    /// Taille visée, en Mo.
    Size { mb: f64 },
}

const MP3_RATES: [u32; 8] = [0, 64, 96, 128, 160, 192, 256, 320];

impl MediaRequest {
    pub fn check(&self) -> Result<(), String> {
        let web = url::Url::parse(&self.url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
        if !web {
            return Err("adresse de vidéo refusée".into());
        }
        match &self.output {
            Output::Mp3 { kbps, .. } if !MP3_RATES.contains(kbps) => Err(format!("débit de {kbps} kbit/s inconnu")),
            Output::Mp4 { height, .. } if !(100..=8640).contains(height) => Err("qualité inconnue".into()),
            Output::Mp4 { audio_kbps, .. } if !(32..=320).contains(audio_kbps) => Err("débit du son inconnu".into()),
            Output::Mp4 { compression: Compression::H264 { crf } | Compression::H265 { crf }, .. } if !(10..=45).contains(crf) => {
                Err("compression inconnue".into())
            },
            Output::Mp4 { compression: Compression::Size { mb }, .. } if !(1.0..=50_000.0).contains(mb) => {
                Err("taille visée hors limites".into())
            },
            _ => Ok(()),
        }
    }

    fn extension(&self) -> &'static str {
        match self.output {
            Output::Mp3 { .. } => "mp3",
            Output::Mp4 { .. } => "mp4",
        }
    }

    /// Nom du fichier : « Titre.mp3 », « Titre (1080p).mp4 ».
    pub(crate) fn file_name(&self, title: &str) -> String {
        let title = if title.trim().is_empty() { "Vidéo" } else { title.trim() };
        // Les noms trop longs sont refusés par Windows, dossier compris.
        let title: String = title.chars().take(120).collect();
        let name = match &self.output {
            Output::Mp3 { .. } => format!("{title}.mp3"),
            Output::Mp4 { height, .. } => format!("{title} ({height}p).mp4"),
        };
        names::sanitize(&name)
    }

    /// Sélecteur de yt-dlp. L'identifiant choisi, sinon la qualité la plus proche.
    fn selector(&self) -> String {
        match &self.output {
            Output::Mp3 { .. } => "ba/b".into(),
            Output::Mp4 { height, id, .. } => {
                let near = format!("bv*[height<=?{height}]");
                let video = if is_format_id(id) { vec![id.clone(), near] } else { vec![near] };
                let mut choices: Vec<String> = Vec::new();
                for one in video {
                    // Son AAC d'abord : lu partout dans un MP4.
                    choices.extend([format!("{one}+ba[ext=m4a]"), format!("{one}+ba"), one]);
                }
                choices.push("b".into());
                choices.join("/")
            },
        }
    }
}

fn is_format_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        // Mots réservés de yt-dlp (« best », « all »…).
        && id.chars().any(|c| c.is_ascii_digit())
}

// --- Processus -----------------------------------------------------------------

/// Programme lancé sans fenêtre, arrêté avec tous ses descendants.
struct Running(Child);

impl Running {
    fn start(command: &mut Command) -> Result<Self, String> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let name = command.get_program().to_string_lossy().into_owned();
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map(Self).map_err(|e| format!("{name} ne démarre pas : {e}"))
    }

    /// yt-dlp se relance lui-même : arrêter le seul premier processus ne suffit pas.
    fn kill(&mut self) {
        let id = self.0.id();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &id.to_string()]).creation_flags(0x0800_0000).output();
        }
        #[cfg(unix)]
        {
            let _ = Command::new("kill").args(["-KILL", "--", &format!("-{id}")]).output();
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Fin d'un programme : `Ok(false)` s'il a été arrêté à la demande.
struct Ended {
    finished: bool,
    ok: bool,
    /// Dernières lignes d'erreur.
    errors: Vec<String>,
}

/// Lance `command` et donne chaque ligne de sa sortie à `line`, jusqu'à la fin ou à l'arrêt.
fn run_lines(command: &mut Command, stop: &AtomicBool, mut line: impl FnMut(&str)) -> Result<Ended, String> {
    let mut child = Running::start(command)?;
    let (sender, receiver) = mpsc::channel::<(bool, String)>();
    for (is_error, stream) in [
        (false, child.0.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
        (true, child.0.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
    ] {
        let Some(stream) = stream else { continue };
        let sender = sender.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut bytes = Vec::new();
            // Octets, et non texte : une sortie mal encodée ne doit rien bloquer.
            while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&bytes).trim_end().to_owned();
                bytes.clear();
                if sender.send((is_error, text)).is_err() {
                    break;
                }
            }
        });
    }
    drop(sender);
    let mut errors: Vec<String> = Vec::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            child.kill();
            return Ok(Ended { finished: false, ok: false, errors });
        }
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok((false, text)) => line(&text),
            // Une ligne refusée du fichier de session est citée par yt-dlp : jamais gardée.
            Ok((true, text)) if !text.is_empty() && !text.contains("cookie file entry") => {
                errors.push(text);
                if errors.len() > 40 {
                    errors.remove(0);
                }
            },
            Ok(_) | Err(RecvTimeoutError::Timeout) => {},
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.0.wait().map_err(|e| e.to_string())?;
    Ok(Ended { finished: true, ok: status.success(), errors })
}

// --- yt-dlp ---------------------------------------------------------------------

/// `cookies` : session prêtée par l'utilisateur, dans un fichier qui lui est
/// réservé (jamais en argument : la ligne de commande se lit).
fn yt_dlp(tools: &Tools, cookies: Option<&PrivateFile>) -> Command {
    let mut command = Command::new(&tools.yt_dlp);
    // Aucune configuration ni extension de l'utilisateur : le résultat est le même partout.
    command
        .args(["--ignore-config", "--no-plugin-dirs", "--no-playlist", "--no-colors", "--encoding", "utf-8", "--socket-timeout", "20"])
        .args(["--js-runtimes", &format!("deno:{}", tools.deno.display())])
        .arg("--ffmpeg-location")
        .arg(&tools.ffmpeg);
    if let Some(file) = cookies {
        command.arg("--cookies").arg(file.path());
    }
    command
}

/// Réponses du site qu'un compte peut lever.
const ROBOT: &str = "le site demande de prouver que vous n'êtes pas un robot";
const ADULTS: &str = "vidéo réservée aux adultes : elle demande un compte";
const PRIVATE: &str = "vidéo privée";
const MEMBERS: &str = "vidéo réservée aux membres de la chaîne";
const SIGN_IN: &str = "vidéo réservée aux personnes connectées";
/// Trop de demandes : inutile d'insister.
const TOO_MANY: &str = "trop de demandes : réessayez dans quelques minutes";
pub(crate) const NO_SESSION: &str = "vidéo demandée avec votre compte, dont la session n'est pas gardée : relancez le téléchargement depuis la page de la vidéo";

/// Refus qu'un compte peut lever : se connecter est ce que le site demande.
pub fn wants_account(reason: &str) -> bool {
    [ROBOT, ADULTS, PRIVATE, MEMBERS, SIGN_IN].contains(&reason)
}

/// Dernière erreur de yt-dlp ; ses avertissements n'en sont pas.
fn last_error(errors: &[String]) -> &str {
    errors
        .iter()
        .rev()
        .find(|line| line.starts_with("ERROR:"))
        .or_else(|| errors.iter().rev().find(|line| !line.starts_with("WARNING:")))
        .map(String::as_str)
        .unwrap_or_default()
}

/// Message clair à la place de celui de yt-dlp. `signed` : demandé avec la
/// session de l'utilisateur.
fn explain(errors: &[String], signed: bool) -> String {
    let last = last_error(errors);
    let lower = last.to_lowercase();
    let known = [
        ("not a bot", ROBOT),
        ("confirm your age", ADULTS),
        ("private video", PRIVATE),
        ("members-only", MEMBERS),
        ("join this channel", MEMBERS),
        ("available to this channel's members", MEMBERS),
        ("live event will begin", "direct pas encore commencé"),
        ("premieres in", "vidéo pas encore sortie"),
        ("not available in your country", "vidéo indisponible dans ce pays"),
        ("drm protected", "vidéo protégée contre la copie"),
        ("rate-limited by youtube", TOO_MANY),
        ("video unavailable", "vidéo indisponible"),
        ("http error 429", TOO_MANY),
        ("no space left", "plus de place sur le disque"),
        ("please sign in", SIGN_IN),
        ("unable to download", "connexion au site impossible"),
        ("getaddrinfo", "connexion au site impossible"),
    ];
    if let Some((_, text)) = known.iter().find(|(part, _)| lower.contains(part)) {
        if !signed || !wants_account(text) {
            return (*text).to_owned();
        }
        // Le compte a déjà été présenté : le proposer encore ne servirait à rien.
        if errors.iter().any(|line| line.contains("cookies are no longer valid")) {
            return "vidéo refusée : YouTube a renouvelé votre session. Rechargez la page, puis réessayez".into();
        }
        return match *text {
            ROBOT => "vidéo refusée : le site demande encore de prouver que vous n'êtes pas un robot, même avec votre session. Réessayez plus tard".into(),
            ADULTS => "vidéo réservée aux adultes : votre compte ne permet pas de la voir".into(),
            MEMBERS => "vidéo réservée aux membres : votre compte n'est pas membre de la chaîne".into(),
            _ => "vidéo inaccessible avec votre compte".into(),
        };
    }
    let text = last.trim_start_matches("ERROR:").trim();
    // « [youtube] abc: raison ; please report this issue… »
    let text = text.split("; please report").next().unwrap_or(text);
    if text.is_empty() { "le téléchargeur s'est arrêté sans explication".into() } else { text.chars().take(200).collect() }
}

/// Échec qu'une version plus récente de yt-dlp ne réglerait pas.
fn is_final(reason: &str) -> bool {
    ["vidéo ", "direct pas", "plus de place", "connexion au site", "trop de demandes"].iter().any(|start| reason.starts_with(start))
}

/// Journal d'un échec : la raison du site et ce qui a pu y conduire (moteur
/// JavaScript absent, session renouvelée…). Rien de la session n'y figure.
fn log_failure(url: &str, errors: &[String]) {
    log::warn!("média {url} : {}", last_error(errors));
    for line in errors.iter().filter(|line| line.starts_with("WARNING:")).take(5) {
        log::warn!("yt-dlp : {}", line.chars().take(300).collect::<String>());
    }
}

// --- Analyse --------------------------------------------------------------------

/// Analyse gardée : la fenêtre rouverte et le téléchargement ne la refont pas.
/// Les adresses qu'elle contient valent environ six heures.
const FRESH: Duration = Duration::from_secs(3600);
/// Refus gardé : insister aussitôt ne ferait que l'aggraver.
const REFUSED: Duration = Duration::from_secs(60);
const MAX_ANALYSES: usize = 6;

/// Adresse, et compte au nom duquel elle est demandée.
type Asked = (String, Option<u64>);
/// Réponse de yt-dlp (JSON), ou raison du refus.
type Answer = Result<Arc<str>, String>;

/// Analyses récentes, une seule à la fois : deux demandes de la même vidéo
/// n'interrogent le site qu'une fois.
#[derive(Default)]
pub(crate) struct Analyses {
    known: Mutex<HashMap<Asked, (Instant, Answer)>>,
    turn: Mutex<()>,
}

impl Analyses {
    fn get(&self, asked: &Asked) -> Option<Answer> {
        let known = lock(&self.known);
        let (at, result) = known.get(asked)?;
        let limit = if result.is_ok() { FRESH } else { REFUSED };
        (at.elapsed() < limit).then(|| result.clone())
    }

    fn keep(&self, asked: Asked, result: Answer) {
        let mut known = lock(&self.known);
        known.retain(|_, (at, _)| at.elapsed() < FRESH);
        if known.len() >= MAX_ANALYSES
            && let Some(oldest) = known.iter().min_by_key(|(_, (at, _))| *at).map(|(asked, _)| asked.clone())
        {
            known.remove(&oldest);
        }
        known.insert(asked, (Instant::now(), result));
    }

    fn forget(&self, asked: &Asked) {
        lock(&self.known).remove(asked);
    }

    pub fn running(&self) -> bool {
        matches!(self.turn.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }
}

/// Qualités proposées pour une adresse (bloquant).
pub(crate) fn analyse(inner: &Inner, url: &str, session: Option<&Session>) -> Result<Value, String> {
    let _turn = lock(&inner.analyses.turn);
    let asked = (url.to_owned(), session.map(Session::account));
    let found = match inner.analyses.get(&asked) {
        Some(found) => found?,
        None => {
            let tools = inner.tools.ensure(false)?;
            let result = probe(inner, &tools, url, session).or_else(|reason| {
                // Les sites changent : une version plus récente de yt-dlp répare souvent.
                let newer = if is_final(&reason) { None } else { inner.tools.ensure(true).ok() };
                newer.filter(|newer| newer.version != tools.version).map_or(Err(reason), |newer| probe(inner, &newer, url, session))
            });
            let refused = |reason: &str| wants_account(reason) || reason == TOO_MANY || reason.starts_with("vidéo refusée");
            if result.as_ref().map_or_else(|reason| refused(reason), |_| true) {
                inner.analyses.keep(asked, result.clone());
            }
            result?
        },
    };
    let info: Value = serde_json::from_str(&found).map_err(|_| "réponse illisible du téléchargeur".to_owned())?;
    Ok(describe(&info))
}

/// Interroge le site : la réponse de yt-dlp, réutilisable par le téléchargement.
fn probe(inner: &Inner, tools: &Tools, url: &str, session: Option<&Session>) -> Answer {
    let mut text = String::new();
    let file = session.map(|session| session.write(&inner.state_dir)).transpose()?;
    let ended = run_lines(yt_dlp(tools, file.as_ref()).args(["-J", "--", url]), &inner.stopping, |line| {
        if line.starts_with('{') {
            text = line.to_owned();
        }
    });
    drop(file);
    let ended = ended?;
    if !ended.finished {
        return Err("TitanFox se ferme".into());
    }
    if !ended.ok {
        log_failure(url, &ended.errors);
        return Err(explain(&ended.errors, session.is_some()));
    }
    let mut info: Value = serde_json::from_str(&text).map_err(|_| "réponse illisible du téléchargeur".to_owned())?;
    if info["is_live"] == true {
        return Err("direct en cours : à télécharger une fois terminé".into());
    }
    trim(&mut info);
    Ok(info.to_string().into())
}

/// Retire de l'analyse ce qui ne sert pas, et tout cookie : une session n'est
/// jamais gardée avec elle.
fn trim(info: &mut Value) {
    if let Some(info) = info.as_object_mut() {
        for key in ["subtitles", "automatic_captions", "requested_subtitles", "heatmap", "cookies"] {
            info.remove(key);
        }
        for key in ["formats", "requested_formats", "requested_downloads"] {
            for format in info.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(format) = format.as_object_mut() {
                    format.remove("cookies");
                    if let Some(headers) = format.get_mut("http_headers").and_then(Value::as_object_mut) {
                        headers.retain(|name, _| !name.eq_ignore_ascii_case("cookie"));
                    }
                }
            }
        }
    }
}

/// Réponse de yt-dlp ramenée à ce qui se choisit : une ligne par qualité.
fn describe(info: &Value) -> Value {
    let duration = info["duration"].as_f64().unwrap_or(0.);
    let empty = Vec::new();
    let formats = info["formats"].as_array().unwrap_or(&empty);
    let has = |format: &Value, key: &str| format[key].as_str().is_some_and(|codec| codec != "none");
    let size = |format: &Value| {
        format["filesize"].as_f64().or(format["filesize_approx"].as_f64()).or_else(|| Some(format["tbr"].as_f64()? * 125. * duration).filter(|s| *s > 0.))
    };
    // Meilleur son, AAC de préférence : c'est lui qui ira dans le MP4.
    let audio = formats
        .iter()
        .filter(|f| has(f, "acodec") && !has(f, "vcodec"))
        // Versions doublées et sons retouchés (« drc ») : jamais par défaut.
        .max_by_key(|f| {
            let preferred = f["language_preference"].as_i64().unwrap_or(0);
            let plain = !f["format_id"].as_str().unwrap_or_default().ends_with("-drc");
            (preferred, plain, f["ext"] == "m4a", (f["abr"].as_f64().or(f["tbr"].as_f64()).unwrap_or(0.) * 10.) as i64)
        });
    let audio_size = audio.and_then(size).unwrap_or(0.);

    let mut best: Vec<(u64, bool, i64, Value)> = Vec::new();
    for format in formats.iter().filter(|f| has(f, "vcodec")) {
        let (Some(width), Some(height)) = (format["width"].as_u64(), format["height"].as_u64()) else { continue };
        // Vidéo verticale : la « qualité » est le petit côté.
        let shown = width.min(height);
        let fps = format["fps"].as_f64().unwrap_or(0.).round() as u64;
        let fast = fps > 32;
        let codec = format["vcodec"].as_str().unwrap_or_default();
        let hdr = format["dynamic_range"].as_str().is_some_and(|range| range != "SDR");
        let (rank, name) = match codec.split('.').next().unwrap_or_default() {
            "avc1" | "avc3" | "h264" => (4, "H.264"),
            "hev1" | "hvc1" | "h265" => (3, "H.265"),
            "av01" => (2, "AV1"),
            "vp9" | "vp09" => (1, "VP9"),
            _ => (0, "autre"),
        };
        // Couleurs ordinaires, codec lu partout, puis débit (le plus élevé).
        let score = i64::from(!hdr) * 10_000_000 + rank * 1_000_000 + format["tbr"].as_f64().unwrap_or(0.) as i64;
        let entry = json!({
            "id": format["format_id"], "height": height, "label": format!("{shown}p{}", if fast { fps.to_string() } else { String::new() }),
            "codec": name, "hdr": hdr,
            "size": size(format).map(|bytes| (bytes + if has(format, "acodec") { 0. } else { audio_size }) as u64),
        });
        match best.iter_mut().find(|(s, f, _, _)| *s == shown && *f == fast) {
            Some(known) if known.2 >= score => {},
            Some(known) => *known = (shown, fast, score, entry),
            None => best.push((shown, fast, score, entry)),
        }
    }
    best.sort_by_key(|(shown, fast, _, _)| std::cmp::Reverse((*shown, *fast)));
    json!({
        "title": info["title"], "author": info["uploader"], "duration": duration,
        "video": best.into_iter().map(|(_, _, _, entry)| entry).collect::<Vec<_>>(),
        "audio": audio.map(|f| json!({
            "kbps": f["abr"].as_f64().or(f["tbr"].as_f64()).map(|v| v.round()),
            "codec": if f["acodec"].as_str().is_some_and(|c| c.starts_with("mp4a")) { "AAC" } else { "Opus" },
        })),
    })
}

// --- Conversion --------------------------------------------------------------------

/// Passes de ffmpeg (une ou deux) pour obtenir `out` depuis `source`.
fn conversions(request: &MediaRequest, source: &Path, cover: Option<&Path>, out: &Path, meta: &Meta) -> Result<Vec<Vec<String>>, String> {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let list = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>();
    let mut base = list(&["-hide_banner", "-nostdin", "-y", "-v", "error", "-progress", "pipe:1", "-nostats", "-i"]);
    base.push(text(source));
    let mut tags = vec!["-map_metadata".into(), "-1".into()];
    for (key, value) in [("title", &meta.title), ("artist", &meta.author)] {
        if !value.is_empty() {
            tags.extend(["-metadata".into(), format!("{key}={value}")]);
        }
    }
    match &request.output {
        Output::Mp3 { kbps, mono } => {
            let mut args = base;
            if let Some(cover) = cover {
                args.extend(["-i".into(), text(cover)]);
            }
            args.extend(list(&["-map", "0:a:0", "-c:a", "libmp3lame"]));
            args.extend(if *kbps == 0 { list(&["-q:a", "0"]) } else { vec!["-b:a".into(), format!("{kbps}k")] });
            if *mono {
                args.extend(list(&["-ac", "1"]));
            }
            if cover.is_some() {
                args.extend(list(&["-map", "1:v:0", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-vf", "scale='min(800,iw)':-2", "-disposition:v:0", "attached_pic"]));
            }
            args.extend(tags);
            args.extend(list(&["-id3v2_version", "3", "-f", "mp3"]));
            args.push(text(out));
            Ok(vec![args])
        },
        Output::Mp4 { compression, audio_kbps, .. } => {
            base.extend(list(&["-map", "0:v:0", "-map", "0:a:0?"]));
            let sound = ["-c:a".to_owned(), "aac".into(), "-b:a".into(), format!("{audio_kbps}k"), "-ac".into(), "2".into()];
            // Dimensions paires, couleurs lues partout.
            let picture = list(&["-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"]);
            let end = |mut args: Vec<String>| {
                args.extend(tags.clone());
                args.extend(list(&["-movflags", "+faststart", "-f", "mp4"]));
                args.push(text(out));
                args
            };
            match compression {
                Compression::None => {
                    base.extend(list(&["-c", "copy"]));
                    Ok(vec![end(base)])
                },
                Compression::H264 { crf } | Compression::H265 { crf } => {
                    let h265 = matches!(compression, Compression::H265 { .. });
                    base.extend(list(if h265 { &["-c:v", "libx265", "-tag:v", "hvc1", "-x265-params", "log-level=error"] } else { &["-c:v", "libx264"] }));
                    base.extend(["-preset".into(), if h265 { "fast".into() } else { "medium".into() }, "-crf".into(), crf.to_string()]);
                    base.extend(picture);
                    base.extend(sound);
                    Ok(vec![end(base)])
                },
                Compression::Size { mb } => {
                    let rate = video_rate(*mb, meta.duration, *audio_kbps)?;
                    // Deux passes : la première mesure, la seconde répartit.
                    base.extend(list(&["-c:v", "libx264", "-preset", "medium", "-b:v"]));
                    base.push(format!("{rate}k"));
                    base.extend(picture);
                    base.extend(["-passlogfile".into(), text(&out.with_extension("passe"))]);
                    let mut first = base.clone();
                    first.extend(list(&["-pass", "1", "-an", "-f", "null", "-"]));
                    base.extend(list(&["-pass", "2"]));
                    base.extend(sound);
                    Ok(vec![first, end(base)])
                },
            }
        },
    }
}

/// Débit d'image (kbit/s) pour tenir dans `mb` Mo.
fn video_rate(mb: f64, duration: f64, audio_kbps: u32) -> Result<u32, String> {
    if duration <= 0. {
        return Err("durée inconnue : choisissez une compression par qualité".into());
    }
    // 3 % gardés pour l'emballage du fichier.
    let rate = mb * 8000. * 0.97 / duration - f64::from(audio_kbps);
    if rate < 60. {
        let least = ((60. + f64::from(audio_kbps)) * duration / 8000. / 0.97).ceil();
        return Err(format!("{mb} Mo est trop peu pour cette durée : au moins {least} Mo"));
    }
    Ok(rate as u32)
}

// --- Un téléchargement ---------------------------------------------------------------

#[derive(Default)]
struct Meta {
    title: String,
    author: String,
    duration: f64,
}

pub(crate) struct Ctx {
    pub job: Arc<Job>,
    pub stop: Arc<AtomicBool>,
    pub inner: Weak<Inner>,
    pub default_dir: PathBuf,
    pub state_dir: PathBuf,
}

/// Fichiers en cours, gardés pendant une pause.
pub(crate) fn work_dir(state_dir: &Path, id: u64) -> PathBuf {
    state_dir.join("media").join(id.to_string())
}

pub(crate) fn run(ctx: Ctx) {
    let work = work_dir(&ctx.state_dir, ctx.job.id);
    let result = download(&ctx, &work);
    let finished = matches!(result, Ok(true));
    {
        let mut data = lock(&ctx.job.data);
        data.workers = data.workers.saturating_sub(1);
        data.stage = None;
        if finished || data.removed || result.is_err() {
            data.session = None;
        }
        let current = data.run.as_ref().is_some_and(|run| Arc::ptr_eq(run, &ctx.stop));
        if current && !data.removed {
            match result {
                Ok(true) => {
                    data.run = None;
                    let size = fs::metadata(&data.path).map(|m| m.len()).unwrap_or(0);
                    data.total = Some(size);
                    data.received = size;
                    data.state = State::Completed;
                },
                Ok(false) => {},
                Err(reason) => {
                    data.run = None;
                    data.state = State::Failed(reason);
                },
            }
        }
        if finished || (data.removed && data.workers == 0) {
            let _ = fs::remove_dir_all(&work);
        }
    }
    if let Some(inner) = ctx.inner.upgrade() {
        inner.dirty.store(true, Ordering::SeqCst);
        inner.schedule();
    }
}

/// `Ok(false)` : arrêté à la demande.
fn download(ctx: &Ctx, work: &Path) -> Result<bool, String> {
    let (request, session) = {
        let data = lock(&ctx.job.data);
        (data.media.clone().ok_or("demande perdue")?, data.session.clone())
    };
    request.check()?;
    if request.session && session.is_none() {
        return Err(NO_SESSION.into());
    }
    let inner = || ctx.inner.upgrade().ok_or_else(|| "TitanFox se ferme".to_owned());
    let stage = |label: String, fraction: f32| lock(&ctx.job.data).stage = Some(Stage { label, fraction });
    stage("Préparation des outils".into(), 0.);
    let mut tools = inner()?.tools.ensure(false)?;
    fs::create_dir_all(work).map_err(|e| format!("dossier de travail : {e}"))?;

    let mut meta = Meta::default();
    let mut updated = false;
    // L'analyse faite pour la fenêtre de téléchargement évite d'interroger le site deux fois.
    let asked = (request.url.clone(), session.as_ref().map(Session::account));
    let mut analysis = inner()?.analyses.get(&asked).and_then(Result::ok);
    loop {
        if ctx.stop.load(Ordering::SeqCst) {
            return Ok(false);
        }
        stage("Recherche de la vidéo".into(), 0.);
        let ended = fetch(ctx, &tools, &request, session.as_ref(), analysis.as_deref(), work, &mut meta)?;
        if !ended.finished {
            return Ok(false);
        }
        if ended.ok {
            break;
        }
        let reason = explain(&ended.errors, session.is_some());
        log_failure(&request.url, &ended.errors);
        inner()?.analyses.forget(&asked);
        // Adresses périmées : une analyse neuve, une seule fois.
        if analysis.take().is_some() && !reason.starts_with("plus de place") {
            continue;
        }
        // Les sites changent : une version plus récente répare souvent.
        if updated || is_final(&reason) {
            return Err(reason);
        }
        updated = true;
        let newer = inner()?.tools.ensure(true)?;
        if newer.version == tools.version {
            return Err(reason);
        }
        tools = newer;
    }

    let source = find(work, "media.", &["mkv", "mp4", "webm", "m4a", "mp3", "opus", "ogg", "mov", "flv", "ts", "aac"])
        .ok_or("fichier téléchargé introuvable")?;
    if meta.duration <= 0. {
        meta.duration = measure(&tools, &source).unwrap_or(0.);
    }
    let cover = matches!(request.output, Output::Mp3 { .. }).then(|| find(work, "media.", &["jpg", "jpeg", "png", "webp"])).flatten();
    let out = work.join(format!("sortie.{}", request.extension()));
    let converted = convert(ctx, &tools, &conversions(&request, &source, cover.as_deref(), &out, &meta)?, &meta, &request);
    // Une image illisible ne doit pas faire perdre la musique.
    let done = match (converted, &cover) {
        (Err(_), Some(_)) => convert(ctx, &tools, &conversions(&request, &source, None, &out, &meta)?, &meta, &request)?,
        (result, _) => result?,
    };
    if !done {
        return Ok(false);
    }
    let dir = request.dir.clone().unwrap_or_else(|| ctx.default_dir.clone());
    fs::create_dir_all(&dir).map_err(|e| format!("dossier {} : {e}", dir.display()))?;
    let path = inner()?.reserve_path(&ctx.job, &dir, &request.file_name(&meta.title));
    // Autre disque : copie.
    if fs::rename(&out, &path).is_err() {
        fs::copy(&out, &path).map_err(|e| {
            let _ = fs::remove_file(&path);
            format!("enregistrement impossible : {e}")
        })?;
    }
    Ok(true)
}

/// Durée lue dans le fichier, quand le site ne la donne pas.
fn measure(tools: &Tools, file: &Path) -> Option<f64> {
    // ffmpeg décrit le fichier parmi ses « erreurs », faute de sortie demandée.
    let ended = run_lines(Command::new(&tools.ffmpeg).args(["-hide_banner", "-nostdin", "-i"]).arg(file), &AtomicBool::new(false), |_| {}).ok()?;
    ended.errors.iter().find_map(|line| parse_duration(line))
}

/// « Duration: 00:03:25.40, start: … » en secondes.
fn parse_duration(line: &str) -> Option<f64> {
    let text = line.trim().strip_prefix("Duration: ")?.split(',').next()?;
    let mut parts = text.split(':').map(|part| part.parse::<f64>().ok());
    Some(parts.next()?? * 3600. + parts.next()?? * 60. + parts.next()??)
}

fn find(work: &Path, start: &str, extensions: &[&str]) -> Option<PathBuf> {
    fs::read_dir(work).ok()?.flatten().map(|entry| entry.path()).find(|path| {
        path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(start))
            // « media.f137.mp4 » : morceau pas encore assemblé.
            && path.file_name().is_some_and(|name| name.to_string_lossy().matches('.').count() == 1)
            && path.extension().is_some_and(|ext| extensions.contains(&ext.to_string_lossy().to_lowercase().as_str()))
    })
}

/// `analysis` : réponse de [`probe`], sinon yt-dlp interroge le site.
fn fetch(
    ctx: &Ctx,
    tools: &Tools,
    request: &MediaRequest,
    session: Option<&Session>,
    analysis: Option<&str>,
    work: &Path,
    meta: &mut Meta,
) -> Result<Ended, String> {
    // Effacés à la sortie de cette fonction, quelle qu'en soit la raison.
    let cookies = session.map(|session| session.write(&ctx.state_dir)).transpose()?;
    let analysis = analysis.map(|text| PrivateFile::new(work, "analyse", text.as_bytes())).transpose().map_err(|e| format!("dossier de travail : {e}"))?;
    let mut command = yt_dlp(tools, cookies.as_ref());
    command
        .args(["--newline", "--no-simulate", "--progress", "--no-mtime", "-N", "4", "-R", "5"])
        .args(["--print", "before_dl:TFT%(.{title,uploader,duration,filesize,filesize_approx})j"])
        .args(["--progress-template", "download:TFX %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(info.format_id)s"])
        .args(["--merge-output-format", "mkv", "-f", &request.selector()]);
    if matches!(request.output, Output::Mp3 { .. }) {
        command.arg("--write-thumbnail");
    }
    command.arg("-o").arg(work.join("media.%(ext)s"));
    match &analysis {
        Some(file) => command.arg("--load-info-json").arg(file.path()),
        None => command.args(["--", &request.url]),
    };

    // Image puis son : les octets des formats terminés s'ajoutent.
    let mut before = 0;
    let mut current = (String::new(), 0);
    let mut expected = None;
    run_lines(&mut command, &ctx.stop, |line| {
        if let Some(text) = line.strip_prefix("TFT") {
            let Ok(info) = serde_json::from_str::<Value>(text) else { return };
            meta.title = info["title"].as_str().unwrap_or_default().to_owned();
            meta.author = info["uploader"].as_str().unwrap_or_default().to_owned();
            meta.duration = info["duration"].as_f64().unwrap_or(0.);
            expected = info["filesize"].as_u64().or(info["filesize_approx"].as_f64().map(|v| v as u64)).filter(|v| *v > 0);
            let mut data = lock(&ctx.job.data);
            data.stage = None;
            data.total = expected;
            data.name = request.file_name(&meta.title);
        } else if let Some(text) = line.strip_prefix("TFX ") {
            let mut parts = text.split(' ');
            let mut number = || parts.next().and_then(|v| v.parse::<f64>().ok()).map(|v| v as u64);
            let (received, exact, estimate) = (number(), number(), number());
            let format = parts.next().unwrap_or_default();
            if current.0 != format {
                before += current.1;
                current = (format.to_owned(), 0);
            }
            current.1 = received.unwrap_or(current.1);
            let mut data = lock(&ctx.job.data);
            data.received = before + current.1;
            data.total = expected.or_else(|| exact.or(estimate).map(|size| before + size)).map(|total| total.max(data.received));
        }
    })
}

fn convert(ctx: &Ctx, tools: &Tools, passes: &[Vec<String>], meta: &Meta, request: &MediaRequest) -> Result<bool, String> {
    let label = match &request.output {
        Output::Mp3 { .. } => "Conversion en MP3",
        Output::Mp4 { compression: Compression::None, .. } => "Assemblage",
        Output::Mp4 { .. } => "Compression",
    };
    for (index, args) in passes.iter().enumerate() {
        let show = |done: f64| {
            let fraction = ((index as f64 + done.clamp(0., 1.)) / passes.len() as f64) as f32;
            lock(&ctx.job.data).stage = Some(Stage { label: label.into(), fraction });
        };
        show(0.);
        let ended = run_lines(Command::new(&tools.ffmpeg).args(args), &ctx.stop, |line| {
            // Microsecondes, malgré le nom.
            if let Some(time) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok())
                && meta.duration > 0.
            {
                show(time / 1e6 / meta.duration);
            }
        })?;
        if !ended.finished {
            return Ok(false);
        }
        if !ended.ok {
            log::warn!("ffmpeg : {}", ended.errors.join(" | "));
            return Err(format!("conversion impossible : {}", ended.errors.last().map(String::as_str).unwrap_or("raison inconnue")));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4(compression: Compression) -> MediaRequest {
        MediaRequest {
            url: "https://www.youtube.com/watch?v=abc".into(),
            title: String::new(),
            output: Output::Mp4 { height: 1080, id: "137".into(), compression, audio_kbps: 128 },
            dir: None,
            session: false,
        }
    }

    #[test]
    fn page_values_are_checked() {
        let read = |output: Value| serde_json::from_value::<MediaRequest>(json!({ "url": "https://a.fr/v", "output": output })).map_err(|e| e.to_string()).and_then(|r| r.check());
        assert!(read(json!({ "format": "mp3", "kbps": 192 })).is_ok());
        assert!(read(json!({ "format": "mp3", "kbps": 193 })).is_err());
        assert!(read(json!({ "format": "mp4", "height": 720, "compression": { "codec": "h265", "crf": 27 } })).is_ok());
        assert!(read(json!({ "format": "mp4", "height": 720, "compression": { "codec": "h265", "crf": 99 } })).is_err());
        assert!(read(json!({ "format": "exe" })).is_err());
        let mut file = mp4(Compression::None);
        file.url = "file:///etc/passwd".into();
        assert!(file.check().is_err());
    }

    #[test]
    fn a_page_cannot_write_a_selector() {
        assert!(is_format_id("137") && is_format_id("399-drc") && is_format_id("hls-1080"));
        for bad in ["", "best", "137+ba", "--exec", "137/b", "1 2", "137[ext=mp4]"] {
            assert!(!is_format_id(bad), "{bad}");
        }
        let mut request = mp4(Compression::None);
        assert!(request.selector().starts_with("137+ba[ext=m4a]/137+ba/137/bv*[height<=?1080]+ba"));
        if let Output::Mp4 { id, .. } = &mut request.output {
            *id = "--exec rm".into();
        }
        assert!(request.selector().starts_with("bv*[height<=?1080]+ba"));
    }

    #[test]
    fn names_say_the_quality() {
        assert_eq!(mp4(Compression::None).file_name("Mon clip"), "Mon clip (1080p).mp4");
        let name = mp4(Compression::None).file_name(&format!("a/b:{}", "é".repeat(300)));
        assert!(name.ends_with("(1080p).mp4") && name.chars().count() < 140 && !name.contains(['/', ':']), "{name}");
    }

    #[test]
    fn target_size_gives_a_rate() {
        // 25 Mo pour 200 s : 970 kbit/s en tout.
        assert_eq!(video_rate(25., 200., 128).unwrap(), 842);
        assert!(video_rate(5., 3600., 128).unwrap_err().contains("au moins"));
        assert!(video_rate(25., 0., 128).is_err());
    }

    #[test]
    fn one_line_per_quality() {
        let video = |id: &str, w: u64, h: u64, fps: u64, codec: &str, range: &str, size: u64| json!({ "format_id": id, "width": w, "height": h, "fps": fps, "vcodec": codec, "acodec": "none", "dynamic_range": range, "filesize": size, "tbr": 100 });
        let audio = |id: &str, ext: &str, codec: &str, abr: f64, size: u64| json!({ "format_id": id, "ext": ext, "vcodec": "none", "acodec": codec, "abr": abr, "filesize": size });
        let info = json!({ "title": "T", "uploader": "U", "duration": 100, "formats": [
            audio("251", "webm", "opus", 140., 900), audio("140", "m4a", "mp4a.40.2", 129.5, 1000), audio("140-drc", "m4a", "mp4a.40.2", 129.6, 1000),
            video("248", 1920, 1080, 30, "vp9", "SDR", 5000), video("137", 1920, 1080, 30, "avc1.640028", "SDR", 9000),
            video("299", 1920, 1080, 60, "avc1.64002a", "SDR", 12000), video("701", 3840, 2160, 60, "av01.0.13M", "HDR10", 90000),
            video("315", 3840, 2160, 60, "vp9", "SDR", 80000), video("sb0", 48, 27, 1, "none", "SDR", 1),
        ] });
        let shown = describe(&info);
        let labels: Vec<String> = shown["video"].as_array().unwrap().iter().map(|v| format!("{} {} {} {}", v["label"].as_str().unwrap(), v["id"].as_str().unwrap(), v["codec"].as_str().unwrap(), v["size"])).collect();
        assert_eq!(labels, ["2160p60 315 VP9 81000", "1080p60 299 H.264 13000", "1080p 137 H.264 10000"]);
        assert_eq!(shown["audio"], json!({ "kbps": 130.0, "codec": "AAC" }));
        // Vidéo verticale.
        let short = describe(&json!({ "formats": [video("1", 1080, 1920, 30, "avc1", "SDR", 5)] }));
        assert_eq!(short["video"][0]["label"], "1080p");
        assert_eq!(short["video"][0]["height"], 1920);
    }

    #[test]
    fn duration_is_read_from_ffmpeg() {
        assert_eq!(parse_duration("  Duration: 01:02:03.50, start: 0.0, bitrate: 1 kb/s"), Some(3723.5));
        assert_eq!(parse_duration("  Duration: N/A, bitrate: N/A"), None);
    }

    #[test]
    fn errors_are_translated() {
        let one = |text: &str| explain(&["autre".into(), text.into()], false);
        assert!(is_final(&one("ERROR: [youtube] x: Private video. Sign in")));
        assert_eq!(one("ERROR: [youtube] x: Bizarre; please report this issue on…"), "[youtube] x: Bizarre");
        // Un avertissement n'est pas la raison de l'échec.
        assert_eq!(explain(&["raison".into(), "WARNING: détail".into()], false), "raison");
    }

    #[test]
    fn an_account_is_offered_only_when_it_helps() {
        let of = |text: &str, signed| explain(&[format!("ERROR: [youtube] x: {text}")], signed);
        for text in [
            "Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication",
            "Sign in to confirm your age. This video may be inappropriate for some users",
            "Private video. Sign in if you've been granted access to this video",
            "Join this channel to get access to members-only content like this video",
            "Please sign in. Use --cookies-from-browser or --cookies for the authentication",
        ] {
            assert!(wants_account(&of(text, false)), "{text}");
            // Déjà présenté : jamais proposé une seconde fois, ni réessayé tout seul.
            let again = of(text, true);
            assert!(!wants_account(&again) && is_final(&again), "{again}");
        }
        for text in ["Video unavailable", "HTTP Error 429: Too Many Requests", "Unable to download webpage", "Requested format is not available"] {
            assert!(!wants_account(&of(text, false)), "{text}");
        }
        let rotated = ["WARNING: The provided YouTube account cookies are no longer valid.".into(), "ERROR: x: Sign in to confirm you're not a bot".into()];
        assert!(explain(&rotated, true).contains("Rechargez la page"));
    }

    #[test]
    fn a_kept_analysis_has_no_cookie() {
        let mut info = json!({ "title": "T", "cookies": "SID=secret", "subtitles": { "fr": [] }, "formats": [
            { "format_id": "137", "cookies": "SID=secret", "http_headers": { "Cookie": "SID=secret", "User-Agent": "x" } },
        ] });
        trim(&mut info);
        assert_eq!(info, json!({ "title": "T", "formats": [{ "format_id": "137", "http_headers": { "User-Agent": "x" } }] }));
    }

    #[test]
    fn analyses_are_kept_by_account() {
        let analyses = Analyses::default();
        let asked = |account| ("https://a.fr/v".to_owned(), account);
        analyses.keep(asked(Some(1)), Ok("{}".into()));
        assert!(analyses.get(&asked(Some(1))).is_some());
        assert!(analyses.get(&asked(None)).is_none() && analyses.get(&asked(Some(2))).is_none());
        for n in 0..20 {
            analyses.keep((n.to_string(), None), Err(ROBOT.into()));
        }
        assert!(lock(&analyses.known).len() <= MAX_ANALYSES);
        assert_eq!(analyses.get(&("19".into(), None)), Some(Err(ROBOT.into())));
    }
}
