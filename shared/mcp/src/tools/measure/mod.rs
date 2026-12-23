//! Mesurer la page : traces de performance, audits, mémoire, enregistrement vidéo.
//!
//! - [`trace`] enregistre ; [`events`], [`analysis`], [`tracks`] et
//!   [`insights`] lisent la trace et l'expliquent ;
//! - [`audit`] note la page (axe-core et vérifications propres) ;
//! - [`heap`] photographie la mémoire ;
//! - [`screencast`] filme la page ([`avi`] : vidéo sans ffmpeg).

mod analysis;
mod audit;
mod avi;
mod events;
mod heap;
mod insights;
mod screencast;
mod trace;
mod tracks;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};

use super::Tool;
use crate::ctx::{Ctx, PageId, PageState, lock};

pub const TOOLS: &[Tool] = &[
    trace::START,
    trace::STOP,
    trace::ANALYZE_INSIGHT,
    trace::ANALYZE_TRACK,
    audit::TOOL,
    heap::TOOL,
    screencast::START,
    screencast::STOP,
];

/// État gardé pour une page.
#[derive(Default)]
pub struct State {
    trace: trace::State,
    audit: audit::State,
    heap: heap::State,
    screencast: screencast::State,
    /// Chargements de page terminés.
    loads: u32,
}

/// Événement DevTools d'une page suivie ; ne doit pas appeler le navigateur.
pub fn on_event(page: &PageState, session: Option<&str>, method: &str, params: &Value) {
    // Les cadres d'autres sites ont leur session : seule la page compte ici.
    if session.is_some() {
        return;
    }
    let mut state = lock(&page.measure);
    match method {
        "Page.loadEventFired" => state.loads += 1,
        "Tracing.tracingComplete" => state.trace.complete(params),
        "HeapProfiler.addHeapSnapshotChunk" => state.heap.chunk(params),
        "Page.screencastFrame" => state.screencast.frame(params),
        _ => state.audit.on_event(method, params),
    }
}

/// Attend que l'état de la page donne une valeur.
fn wait<T>(page: &PageState, limit: Duration, mut read: impl FnMut(&mut State) -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(value) = read(&mut lock(&page.measure)) {
            return Some(value);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Recharge la page et attend la fin du chargement, au plus trente secondes.
fn reload(ctx: &Ctx, page: PageId, ignore_cache: bool) -> Result<(), String> {
    let state = ctx.sessions.page(page);
    ctx.backend.watch(page, &["Page.loadEventFired"])?;
    ctx.cdp(page, "Page.enable", json!({}))?;
    let before = lock(&state.measure).loads;
    ctx.cdp(page, "Page.reload", json!({ "ignoreCache": ignore_cache }))?;
    wait(&state, Duration::from_secs(30), |state| (state.loads > before).then_some(()));
    Ok(())
}

/// Chemin demandé par l'assistant, ou fichier d'un dossier temporaire neuf.
/// `extension` est ajoutée si elle manque.
fn output_file(ctx: &Ctx, path: Option<&str>, name: &str, extension: &str) -> Result<PathBuf, String> {
    match path {
        Some(path) => Ok(with_extension(ctx.file(path)?, extension)),
        None => Ok(temporary_dir()?.join(format!("{name}{extension}"))),
    }
}

fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path.to_string_lossy().to_lowercase().ends_with(extension) {
        return path;
    }
    let mut path = path.into_os_string();
    path.push(extension);
    path.into()
}

fn temporary_dir() -> Result<PathBuf, String> {
    let mut random = [0u8; 6];
    getrandom::fill(&mut random).map_err(|error| error.to_string())?;
    let name: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let dir = std::env::temp_dir().join(format!("titanfox-mcp-{name}"));
    std::fs::create_dir_all(&dir).map_err(|error| format!("{} : {error}", dir.display()))?;
    Ok(dir)
}

fn create(path: &Path) -> Result<std::fs::File, String> {
    std::fs::File::create(path).map_err(|error| format!("{} : {error}", path.display()))
}

/// Recopie un flux du moteur (`IO.read`) jusqu'au bout, puis le ferme.
fn read_stream(ctx: &Ctx, page: PageId, handle: &str, out: &mut impl Write) -> Result<(), String> {
    loop {
        let part = ctx.cdp(page, "IO.read", json!({ "handle": handle, "size": 1 << 20 }))?;
        let data = part["data"].as_str().unwrap_or_default();
        let written = if part["base64Encoded"] == true {
            out.write_all(&BASE64.decode(data).map_err(|error| error.to_string())?)
        } else {
            out.write_all(data.as_bytes())
        };
        written.map_err(|error| error.to_string())?;
        if part["eof"] == true {
            break;
        }
    }
    let _ = ctx.cdp(page, "IO.close", json!({ "handle": handle }));
    Ok(())
}

/// Évalue une expression dans la page et rend sa valeur.
fn evaluate(ctx: &Ctx, page: PageId, expression: &str) -> Result<Value, String> {
    let reply = ctx.cdp(page, "Runtime.evaluate", json!({ "expression": expression, "returnByValue": true }))?;
    Ok(reply["result"]["value"].clone())
}
