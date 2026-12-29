//! Téléchargements demandés par une page (macOS).
//!
//! WebKit attend que l'interface choisisse : son gestionnaire (segments,
//! reprise), qui redemande l'adresse avec les cookies du site, ou un
//! téléchargement classique, que WebKit écrit lui-même à l'endroit indiqué.
//! Un fichier fabriqué par la page (`blob:`, `data:` : exports, Google Cloud
//! Shell…) ou réponse à un formulaire n'existe que pour WebKit : toujours lui.
//!
//! Le délégué de wry ne connaît ni la requête, ni la taille, ni l'avancement :
//! celui-ci prend sa place (voir `delegates::Navigation`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;
use std::time::Duration;

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{NSData, NSError, NSObjectProtocol, NSString, NSURL, NSURLResponse};
use objc2_web_kit::{WKDownload, WKDownloadDelegate};
use titanfox_ipc::{Cookie, EngineMsg, TabId};

use super::{Emit, after, capture, page_url};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Réponse due à WebKit : où écrire le fichier. WebKit lève une exception si
/// elle n'est jamais donnée : abandonnée, elle annule.
struct Destination(Option<RcBlock<dyn Fn(*mut NSURL)>>);

impl Destination {
    fn answer(mut self, path: Option<&str>) {
        let Some(handler) = self.0.take() else { return };
        match path {
            Some(path) => {
                let url = NSURL::fileURLWithPath(&NSString::from_str(path));
                handler.call((Retained::as_ptr(&url).cast_mut(),));
            },
            None => handler.call((ptr::null_mut(),)),
        }
    }
}

impl Drop for Destination {
    fn drop(&mut self) {
        if let Some(handler) = self.0.take() {
            handler.call((ptr::null_mut(),));
        }
    }
}

struct Transfer {
    download: Retained<WKDownload>,
    /// WebKit ne retient pas son délégué.
    _delegate: Retained<Delegate>,
    emit: Emit,
    /// En attente de l'interface ; `None` : WebKit écrit.
    destination: Option<Destination>,
}

thread_local! {
    static TRANSFERS: RefCell<HashMap<u64, Transfer>> = RefCell::default();
    static NEXT_TICKET: Cell<u64> = const { Cell::new(1) };
}

fn take(ticket: u64) -> Option<Transfer> {
    TRANSFERS.with_borrow_mut(|transfers| transfers.remove(&ticket))
}

pub(super) struct Ivars {
    ticket: u64,
    id: TabId,
    emit: Emit,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub(super) struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKDownloadDelegate for Delegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_destination(
            &self,
            download: &WKDownload,
            response: &NSURLResponse,
            name: &NSString,
            handler: &Block<dyn Fn(*mut NSURL)>,
        ) {
            let destination = Destination(Some(handler.copy()));
            // SAFETY: réponse vivante pendant le rappel ; -1 : taille inconnue.
            let size = u64::try_from(response.expectedContentLength()).ok().filter(|size| *size > 0);
            self.ask(download, name.to_string(), size, destination);
        }

        #[unsafe(method(downloadDidFinish:))]
        fn did_finish(&self, _download: &WKDownload) {
            self.ended(None);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn did_fail(&self, _download: &WKDownload, error: &NSError, _resume: Option<&NSData>) {
            self.ended(Some(error.localizedDescription().to_string()));
        }
    }
);

impl Delegate {
    fn ask(&self, download: &WKDownload, name: String, size: Option<u64>, destination: Destination) {
        let Ivars { ticket, id, emit } = self.ivars();
        let (ticket, id) = (*ticket, *id);
        // SAFETY: objets WebKit vivants, sur le fil principal.
        let (request, webview) = unsafe { (download.originalRequest(), download.webView()) };
        let url = request.as_ref().and_then(|request| request.URL()).and_then(|url| url.absoluteString()).map(|url| url.to_string());
        let Some(url) = url else {
            take(ticket);
            return;
        };
        let get = request.and_then(|request| request.HTTPMethod()).is_none_or(|method| method.to_string().eq_ignore_ascii_case("GET"));
        let engine_only = !get || !is_web(&url) || super::delegates::is_protected(&url);
        TRANSFERS.with_borrow_mut(|transfers| {
            if let Some(transfer) = transfers.get_mut(&ticket) {
                transfer.destination = Some(destination);
            }
        });
        let page = webview.as_ref().map(|webview| page_url(webview)).filter(|page| page.starts_with("http"));
        // SAFETY: idem.
        let user_agent = webview
            .as_ref()
            .and_then(|webview| unsafe { webview.customUserAgent() })
            .map(|agent| agent.to_string())
            .filter(|agent| !agent.is_empty());
        let (emit, address) = (emit.clone(), url.clone());
        let send = move |cookies: &[Cookie]| {
            emit(EngineMsg::Download {
                id,
                url: url.clone(),
                referrer: page.clone(),
                cookies: cookie_header(&url, cookies),
                user_agent: user_agent.clone(),
                filename: Some(name.clone()),
                size,
                ticket: Some(ticket),
                engine_only,
            });
        };
        match webview {
            // Les cookies du site, pour les fichiers réservés aux connectés.
            Some(webview) if !engine_only => capture::site_cookies(&webview, &address, move |cookies| send(&cookies)),
            _ => send(&[]),
        }
    }

    fn ended(&self, error: Option<String>) {
        let ticket = self.ivars().ticket;
        // Annulé par TitanFox : déjà oublié, WebKit le signale quand même.
        if let Some(transfer) = take(ticket) {
            (transfer.emit)(EngineMsg::DownloadEnded { ticket, error });
        }
    }
}

fn is_web(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// WebKit transforme une navigation de l'onglet `id` en téléchargement.
pub(super) fn follow(id: TabId, download: &WKDownload, emit: &Emit) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let ticket = NEXT_TICKET.replace(NEXT_TICKET.get() + 1);
    let delegate = mtm.alloc::<Delegate>().set_ivars(Ivars { ticket, id, emit: emit.clone() });
    // SAFETY: `init` de NSObject ; le délégué est gardé jusqu'à la fin.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    let transfer = Transfer { download: download.retain(), _delegate: delegate, emit: emit.clone(), destination: None };
    TRANSFERS.with_borrow_mut(|transfers| transfers.insert(ticket, transfer));
}

/// Réponse de l'interface : WebKit écrit le fichier dans `path`, ou l'abandonne.
pub(super) fn save(ticket: u64, path: Option<&str>, emit: &Emit) {
    let Some(path) = path else {
        // Sa fin répond à WebKit (voir `Destination`).
        drop(take(ticket));
        return;
    };
    let destination = TRANSFERS.with_borrow_mut(|transfers| transfers.get_mut(&ticket).and_then(|transfer| transfer.destination.take()));
    match destination {
        Some(destination) => {
            destination.answer(Some(path));
            watch(ticket);
        },
        None => emit(EngineMsg::DownloadEnded { ticket, error: Some("La page a été fermée.".into()) }),
    }
}

/// Retiré de la liste par l'utilisateur.
pub(super) fn cancel(ticket: u64) {
    if let Some(transfer) = take(ticket) {
        // SAFETY: téléchargement vivant, sur le fil principal.
        unsafe { transfer.download.cancel(None) };
    }
}

/// Donne l'avancement, puis recommence tant que WebKit écrit.
fn watch(ticket: u64) {
    let alive = TRANSFERS.with_borrow(|transfers| {
        transfers.get(&ticket).map(|transfer| {
            // SAFETY: `NSProgressReporting`, auquel WKDownload se conforme.
            let (received, total): (i64, i64) = unsafe {
                let progress: Retained<AnyObject> = msg_send![&*transfer.download, progress];
                (msg_send![&*progress, completedUnitCount], msg_send![&*progress, totalUnitCount])
            };
            let total = u64::try_from(total).ok().filter(|total| *total > 0);
            (transfer.emit.clone(), EngineMsg::DownloadProgress { ticket, received: u64::try_from(received).unwrap_or(0), total })
        })
    });
    if let Some((emit, progress)) = alive {
        emit(progress);
        after(PROGRESS_EVERY, move || watch(ticket));
    }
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
