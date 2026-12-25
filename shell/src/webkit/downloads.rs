//! Téléchargements demandés par une page (macOS).
//!
//! Une adresse web passe au gestionnaire de TitanFox (segments, reprise), avec
//! les cookies du site : sans eux, un fichier réservé aux connectés serait
//! refusé. Un fichier fabriqué par la page (`blob:`, `data:` : exports, Google
//! Cloud Shell…) n'existe que dans WebKit : il l'écrit lui-même dans un dossier
//! provisoire, d'où l'interface le range avec les autres.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use objc2_web_kit::WKWebView;
use titanfox_ipc::{Cookie, EngineMsg, TabId};

use super::{Emit, capture, page_url};

thread_local! {
    /// Fichiers que WebKit est en train d'écrire (il ne redonne que l'adresse).
    static WRITING: RefCell<HashMap<(TabId, String), Vec<PathBuf>>> = RefCell::default();
}

/// Dossier neuf, propre à l'utilisateur, pour un seul fichier.
fn staging() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("titanfox-fichier-{}-{next}", std::process::id()));
    // Un export peut être une clé d'accès : lisible par l'utilisateur seul.
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "fichier".into())
}

/// Un téléchargement commence. `true` : WebKit écrit le fichier dans `path`.
pub(super) fn started(id: TabId, url: String, path: &mut PathBuf, webview: Option<&WKWebView>, emit: &Emit) -> bool {
    let web = ["http://", "https://"].iter().any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)));
    if !web {
        let name = file_name(path);
        return match staging() {
            Ok(dir) => {
                *path = dir.join(&name);
                WRITING.with_borrow_mut(|writing| writing.entry((id, url)).or_default().push(path.clone()));
                true
            },
            Err(error) => {
                log::warn!("fichier d'une page : {error}");
                emit(EngineMsg::PageFile { id, url, name, path: None });
                false
            },
        };
    }
    let Some(webview) = webview else {
        emit(EngineMsg::Download { id, url, referrer: None, cookies: None, user_agent: None, filename: None, size: None });
        return false;
    };
    let referrer = Some(page_url(webview)).filter(|page| page.starts_with("http"));
    // SAFETY: WKWebView vivante, sur le fil principal.
    let user_agent = unsafe { webview.customUserAgent() }.map(|agent| agent.to_string()).filter(|agent| !agent.is_empty());
    let emit = emit.clone();
    capture::site_cookies(webview, &url.clone(), move |cookies| {
        emit(EngineMsg::Download {
            id,
            url: url.clone(),
            referrer: referrer.clone(),
            cookies: cookie_header(&url, &cookies),
            user_agent: user_agent.clone(),
            filename: None,
            size: None,
        });
    });
    false
}

/// WebKit a fini d'écrire (ou a renoncé).
pub(super) fn completed(id: TabId, url: String, saved: bool, emit: &Emit) {
    let path = WRITING.with_borrow_mut(|writing| {
        let key = (id, url.clone());
        let paths = writing.get_mut(&key)?;
        let path = (!paths.is_empty()).then(|| paths.remove(0));
        if paths.is_empty() {
            writing.remove(&key);
        }
        path
    });
    // Repris par le gestionnaire : l'annulation côté WebKit ne dit rien.
    let Some(path) = path else { return };
    let saved = saved && path.is_file();
    emit(EngineMsg::PageFile { id, url, name: file_name(&path), path: saved.then(|| path.to_string_lossy().into_owned()) });
}

/// En-tête `Cookie` d'une requête vers `url`, parmi les cookies de son hôte.
fn cookie_header(url: &str, cookies: &[Cookie]) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let sent: Vec<String> = cookies
        .iter()
        .filter(|cookie| !cookie.secure || url.scheme() == "https")
        .filter(|cookie| {
            let path = cookie.path.trim_end_matches('/');
            url.path().strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .map(|cookie| format!("{}={}", cookie.name, cookie.value.expose()))
        .collect();
    (!sent.is_empty()).then(|| sent.join("; "))
}
