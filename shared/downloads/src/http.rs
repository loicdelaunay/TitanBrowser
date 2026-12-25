//! Téléchargements HTTP : sonde, segments parallèles, reprise, nouvelles tentatives.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use ureq::http::Response;
use ureq::{Agent, Body, ResponseExt};

use crate::names::{self, DEFAULT_NAME};
use crate::state::Segment;
use crate::{HttpRequest, Inner, Job, State, lock};

/// User-Agent par défaut : Chrome 131 sous Windows.
pub(crate) const DEFAULT_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// Nouvelles tentatives par segment (en plus de la première).
const RETRIES: u32 = 3;
/// Taille du tampon de lecture.
const BUF_SIZE: usize = 64 * 1024;

/// Contexte d'une exécution (« run ») d'un téléchargement HTTP.
pub(crate) struct Ctx {
    pub job: Arc<Job>,
    /// Drapeau d'arrêt propre à cette exécution (pause, annulation, arrêt).
    pub stop: Arc<AtomicBool>,
    pub inner: Weak<Inner>,
    pub dirty: Arc<AtomicBool>,
    pub max_segments: u8,
    pub default_dir: PathBuf,
}

/// Issue d'une exécution ou d'un segment.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    Stopped,
}

/// Échec d'une tentative : message et possibilité de réessayer.
struct Fail {
    msg: String,
    retry: bool,
}

impl Fail {
    fn retry(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), retry: true }
    }
    fn fatal(msg: impl Into<String>) -> Self {
        Self { msg: msg.into(), retry: false }
    }
}

/// Point d'entrée du thread de téléchargement.
pub(crate) fn run(ctx: Ctx) {
    let result = download(&ctx);

    // Le nom final a-t-il été pris entre-temps (fichier créé par un tiers) ?
    if let Ok(Outcome::Done) = result {
        let (path, name, removed) = {
            let d = lock(&ctx.job.data);
            (d.path.clone(), d.name.clone(), d.removed)
        };
        if !removed && path.exists()
            && let (Some(inner), Some(dir)) = (ctx.inner.upgrade(), path.parent()) {
                inner.reserve_path(&ctx.job, dir, &name);
            }
    }

    {
        let mut d = lock(&ctx.job.data);
        d.workers = d.workers.saturating_sub(1);
        let current = d.run.as_ref().is_some_and(|r| Arc::ptr_eq(r, &ctx.stop));
        if d.removed {
            if d.workers == 0 && !d.path.as_os_str().is_empty() {
                let _ = fs::remove_file(names::part_path(&d.path));
            }
        } else if current {
            match result {
                Ok(Outcome::Done) => {
                    d.run = None;
                    let part = names::part_path(&d.path);
                    match fs::rename(&part, &d.path) {
                        Ok(()) => {
                            let received = d.received_total(crate::Kind::Http);
                            d.total = Some(received);
                            d.state = State::Completed;
                        }
                        Err(e) => d.state = State::Failed(format!("Impossible de renommer le fichier terminé : {e}")),
                    }
                }
                Ok(Outcome::Stopped) => {}
                Err(msg) => {
                    d.run = None;
                    d.state = State::Failed(msg);
                }
            }
        }
    }
    ctx.dirty.store(true, Ordering::SeqCst);
    if let Some(inner) = ctx.inner.upgrade() {
        inner.schedule();
    }
}

fn stopped(ctx: &Ctx, abort: &AtomicBool) -> bool {
    ctx.stop.load(Ordering::SeqCst) || abort.load(Ordering::SeqCst)
}

/// Attente croissante avant une nouvelle tentative ; `false` si arrêt demandé.
fn backoff(ctx: &Ctx, abort: &AtomicBool, attempt: u32) -> bool {
    let total = Duration::from_millis(1000 << (attempt.saturating_sub(1)).min(4));
    let step = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    while waited < total {
        if stopped(ctx, abort) {
            return false;
        }
        thread::sleep(step);
        waited += step;
    }
    !stopped(ctx, abort)
}

pub(crate) fn make_agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into()
}

/// Envoie une requête GET avec les en-têtes du navigateur et une plage éventuelle.
fn request(
    agent: &Agent,
    url: &str,
    req: &HttpRequest,
    range: Option<(u64, Option<u64>)>,
) -> Result<Response<Body>, ureq::Error> {
    let ua = req.user_agent.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(DEFAULT_UA);
    let mut b = agent.get(url).header("Accept-Encoding", "identity").header("User-Agent", ua);
    if let Some(r) = req.referrer.as_deref().filter(|s| !s.is_empty()) {
        b = b.header("Referer", r);
    }
    if let Some(c) = req.cookies.as_deref().filter(|s| !s.is_empty()) {
        b = b.header("Cookie", c);
    }
    if let Some((start, end)) = range {
        let value = match end {
            Some(e) => format!("bytes={start}-{e}"),
            None => format!("bytes={start}-"),
        };
        b = b.header("Range", value);
    }
    b.call()
}

fn header<'a>(resp: &'a Response<Body>, name: &str) -> Option<&'a str> {
    resp.headers().get(name).and_then(|v| v.to_str().ok())
}

/// Analyse `bytes début-fin/total` (total `*` = inconnu).
pub(crate) fn parse_content_range(v: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?, total))
}

/// Statut HTTP → erreur éventuelle (réessayable ou non).
fn check_status(status: u16, offset: u64) -> Result<(), Fail> {
    match status {
        206 => Ok(()),
        200 if offset == 0 => Ok(()),
        200 => Err(Fail::fatal("Le serveur ne permet plus la reprise (plages HTTP refusées)")),
        408 | 429 | 500..=599 => Err(Fail::retry(format!("Le serveur a répondu avec le statut HTTP {status}"))),
        _ => Err(Fail::fatal(format!("Le serveur a répondu avec le statut HTTP {status}"))),
    }
}

/// Écrit tout le tampon à la position donnée.
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(file, buf, offset)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(file, buf, offset)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "écriture nulle"));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

/// Sonde le serveur (première requête `Range: bytes=0-`) avec nouvelles tentatives.
fn probe(ctx: &Ctx, agent: &Agent, url: &str, req: &HttpRequest, abort: &AtomicBool) -> Result<Option<Response<Body>>, String> {
    let mut attempt = 0;
    loop {
        if stopped(ctx, abort) {
            return Ok(None);
        }
        let fail = match request(agent, url, req, Some((0, None))) {
            Ok(r) => match check_status(r.status().as_u16(), 0) {
                Ok(()) => return Ok(Some(r)),
                Err(f) => f,
            },
            Err(e) => Fail::retry(format!("Erreur réseau : {e}")),
        };
        attempt += 1;
        if !fail.retry || attempt > RETRIES {
            return Err(fail.msg);
        }
        if !backoff(ctx, abort, attempt) {
            return Ok(None);
        }
    }
}

/// Télécharge tout ce qui reste ; ne touche pas à l'état final.
fn download(ctx: &Ctx) -> Result<Outcome, String> {
    // Fichier fabriqué par une page : elle seule peut le redonner.
    if ["blob:", "data:"].iter().any(|scheme| lock(&ctx.job.data).url.starts_with(scheme)) {
        return Err(crate::PAGE_FILE.into());
    }
    let agent = make_agent();
    let abort = AtomicBool::new(false);
    let (url, req, probed) = {
        let d = lock(&ctx.job.data);
        (d.url.clone(), d.request.clone(), !d.segments.is_empty() && !d.path.as_os_str().is_empty())
    };

    let mut first: Option<Response<Body>> = None;
    let file: File;
    let resumable: bool;

    if !probed {
        let Some(resp) = probe(ctx, &agent, &url, &req, &abort)? else {
            return Ok(Outcome::Stopped);
        };
        let status = resp.status().as_u16();
        let content_length = header(&resp, "content-length").and_then(|v| v.trim().parse::<u64>().ok());
        let (ranges, total) = if status == 206 {
            match header(&resp, "content-range").and_then(parse_content_range) {
                Some((0, _, total)) => (total.is_some(), total),
                _ => (false, None),
            }
        } else {
            (false, content_length)
        };
        resumable = ranges;

        let name = req
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| header(&resp, "content-disposition").and_then(names::parse_content_disposition))
            .or_else(|| names::name_from_url(&resp.get_uri().to_string()))
            .or_else(|| names::name_from_url(&url))
            .unwrap_or_else(|| DEFAULT_NAME.to_string());
        let name = names::sanitize(&name);
        let dir = req.dir.clone().unwrap_or_else(|| ctx.default_dir.clone());
        fs::create_dir_all(&dir).map_err(|e| format!("Impossible de créer le dossier « {} » : {e}", dir.display()))?;
        let Some(inner) = ctx.inner.upgrade() else {
            return Ok(Outcome::Stopped);
        };
        let path = inner.reserve_path(&ctx.job, &dir, &name);
        drop(inner);

        let segments = match total {
            Some(t) if resumable => names::split_segments(t, ctx.max_segments),
            Some(t) => vec![Segment { start: 0, end: t, received: 0 }],
            None => vec![Segment { start: 0, end: u64::MAX, received: 0 }],
        };
        let part = names::part_path(&path);
        file = File::create(&part).map_err(|e| format!("Impossible de créer « {} » : {e}", part.display()))?;
        if let Some(t) = total {
            file.set_len(t).map_err(|e| format!("Impossible de réserver l'espace disque : {e}"))?;
        }
        {
            let mut d = lock(&ctx.job.data);
            d.total = total;
            d.resumable = resumable;
            d.segments = segments;
        }
        ctx.dirty.store(true, Ordering::SeqCst);
        first = Some(resp);
    } else {
        let mut d = lock(&ctx.job.data);
        resumable = d.resumable;
        let part = names::part_path(&d.path);
        let fresh = !resumable || !part.exists();
        if fresh {
            for s in d.segments.iter_mut() {
                s.received = 0;
            }
        }
        let opened = OpenOptions::new().write(true).create(true).truncate(fresh).open(&part);
        file = opened.map_err(|e| format!("Impossible d'ouvrir « {} » : {e}", part.display()))?;
        if let (Some(t), true) = (d.total, resumable) {
            let len = file.metadata().map(|m| m.len()).unwrap_or(0);
            if len != t {
                file.set_len(t).map_err(|e| format!("Impossible de réserver l'espace disque : {e}"))?;
            }
        }
        drop(d);
    }

    let pending: Vec<usize> = {
        let d = lock(&ctx.job.data);
        d.segments.iter().enumerate().filter(|(_, s)| !s.is_done()).map(|(i, _)| i).collect()
    };

    let results: Vec<Result<Outcome, String>> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for idx in pending {
            let first = if idx == 0 { first.take() } else { None };
            let (agent, file, abort, url, req) = (&agent, &file, &abort, url.as_str(), &req);
            let handle = thread::Builder::new()
                .name(format!("tf-dl-{}-{idx}", ctx.job.id))
                .spawn_scoped(scope, move || segment(ctx, agent, file, idx, first, abort, resumable, url, req));
            match handle {
                Ok(h) => handles.push(h),
                Err(e) => {
                    abort.store(true, Ordering::SeqCst);
                    handles.clear();
                    return vec![Err(format!("Impossible de démarrer un thread : {e}"))];
                }
            }
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("Erreur interne du téléchargement".to_string())))
            .collect()
    });
    drop(file);

    if let Some(Err(msg)) = results.iter().find(|r| r.is_err()) {
        return Err(msg.clone());
    }
    if ctx.stop.load(Ordering::SeqCst) {
        return Ok(Outcome::Stopped);
    }
    let d = lock(&ctx.job.data);
    if d.segments.iter().all(Segment::is_done) {
        Ok(Outcome::Done)
    } else {
        Err("Téléchargement incomplet".to_string())
    }
}

/// Télécharge un segment, avec nouvelles tentatives.
#[allow(clippy::too_many_arguments)]
fn segment(
    ctx: &Ctx,
    agent: &Agent,
    file: &File,
    idx: usize,
    mut first: Option<Response<Body>>,
    abort: &AtomicBool,
    resumable: bool,
    url: &str,
    req: &HttpRequest,
) -> Result<Outcome, String> {
    let mut attempt = 0u32;
    let mut buf = vec![0u8; BUF_SIZE];
    loop {
        if stopped(ctx, abort) {
            return Ok(Outcome::Stopped);
        }
        let seg = {
            let mut d = lock(&ctx.job.data);
            if !resumable {
                // Pas de plages : on repart du début du flux.
                d.segments[idx].received = 0;
            }
            d.segments[idx]
        };
        if seg.is_done() {
            return Ok(Outcome::Done);
        }
        let offset = seg.start + seg.received;
        let resp = match first.take() {
            Some(r) => Ok(r),
            None => {
                let range = resumable.then(|| (offset, (seg.end != u64::MAX).then(|| seg.end - 1)));
                request(agent, url, req, range)
            }
        };
        let result = match resp {
            Ok(r) => stream(ctx, file, idx, r, offset, seg.end, &mut buf, abort),
            Err(e) => Err(Fail::retry(format!("Erreur réseau : {e}"))),
        };
        match result {
            Ok(o) => return Ok(o),
            Err(fail) => {
                let progressed = lock(&ctx.job.data).segments[idx].received > seg.received;
                if progressed {
                    attempt = 0;
                }
                attempt += 1;
                if !fail.retry || attempt > RETRIES {
                    abort.store(true, Ordering::SeqCst);
                    return Err(fail.msg);
                }
                log::debug!("segment {idx} du téléchargement {} : {} (tentative {attempt})", ctx.job.id, fail.msg);
                if !backoff(ctx, abort, attempt) {
                    return Ok(Outcome::Stopped);
                }
            }
        }
    }
}

/// Recopie le corps de la réponse dans le fichier à partir de `offset`.
#[allow(clippy::too_many_arguments)]
fn stream(
    ctx: &Ctx,
    file: &File,
    idx: usize,
    resp: Response<Body>,
    offset: u64,
    end: u64,
    buf: &mut [u8],
    abort: &AtomicBool,
) -> Result<Outcome, Fail> {
    let status = resp.status().as_u16();
    check_status(status, offset)?;
    if status == 206
        && let Some((start, _, _)) = header(&resp, "content-range").and_then(parse_content_range)
            && start != offset {
                return Err(Fail::retry("Le serveur a renvoyé une plage inattendue"));
            }
    let mut reader = resp.into_body().into_reader();
    let mut pos = offset;
    loop {
        if stopped(ctx, abort) {
            return Ok(Outcome::Stopped);
        }
        let want = if end == u64::MAX { buf.len() } else { (end - pos).min(buf.len() as u64) as usize };
        if want == 0 {
            return Ok(Outcome::Done);
        }
        let n = match reader.read(&mut buf[..want]) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Fail::retry(format!("Connexion interrompue : {e}"))),
        };
        if n == 0 {
            if end == u64::MAX {
                let mut d = lock(&ctx.job.data);
                let seg = &mut d.segments[idx];
                seg.end = pos;
                seg.received = pos - seg.start;
                d.total = Some(pos);
                ctx.dirty.store(true, Ordering::SeqCst);
                return Ok(Outcome::Done);
            }
            return Err(Fail::retry("La connexion s'est fermée avant la fin du segment"));
        }
        write_all_at(file, &buf[..n], pos).map_err(|e| Fail::fatal(format!("Erreur d'écriture sur le disque : {e}")))?;
        pos += n as u64;
        {
            let mut d = lock(&ctx.job.data);
            if stopped(ctx, abort) {
                return Ok(Outcome::Stopped);
            }
            let seg = &mut d.segments[idx];
            seg.received = pos - seg.start;
        }
        ctx.dirty.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range() {
        assert_eq!(parse_content_range("bytes 0-99/100"), Some((0, 99, Some(100))));
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, 9, None)));
        assert_eq!(parse_content_range("octets 0-1/2"), None);
    }

    #[test]
    fn statuts() {
        assert!(check_status(206, 10).is_ok());
        assert!(check_status(200, 0).is_ok());
        assert!(!check_status(200, 10).unwrap_err().retry);
        assert!(check_status(503, 0).unwrap_err().retry);
        assert!(!check_status(404, 0).unwrap_err().retry);
    }
}
