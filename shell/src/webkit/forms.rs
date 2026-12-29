//! Adresses et cartes bancaires sous macOS : script des pages, messages et
//! remplissage, y compris dans les cadres d'un autre site (paiement chez
//! Stripe, Adyen…).
//!
//! Ce script a sa propre messagerie : WebKit y dit de quel cadre vient chaque
//! message et de quel site il est, ce que celle de wry ne garde pas.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSString, ns_string};
use objc2_web_kit::{WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKWebView};
use titanfox_ipc::{EngineMsg, FormFrame, FramePlace, Secret, TabId};
use titanfox_pages::forms as pages;
use titanfox_pages::passwords::web_origin;
use wry::WebViewExtMacOS as _;

use super::{Shared, State, page_url};

/// Cadres retenus par page : ceux des derniers messages.
const MAX_FRAMES: usize = 32;

pub(super) struct HandlerIvars {
    shared: Weak<Shared>,
    id: TabId,
    /// Vue de l'onglet : une fenêtre popup de la page partage sa messagerie.
    view: usize,
    frames: RefCell<VecDeque<(u32, Retained<WKFrameInfo>)>>,
    last_key: Cell<u32>,
}

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes ; pas de `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = HandlerIvars]
    pub(super) struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    unsafe impl WKScriptMessageHandler for Handler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            self.on_message(message);
        }
    }
);

/// Adresse du site d'un cadre, donnée par WebKit.
fn frame_site(frame: &WKFrameInfo) -> String {
    // SAFETY: méthodes sans argument d'objets vivants, sur le fil principal.
    let (protocol, host, port) = unsafe {
        let origin = frame.securityOrigin();
        (origin.protocol().to_string(), origin.host().to_string(), origin.port())
    };
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host };
    if port > 0 { format!("{protocol}://{host}:{port}/") } else { format!("{protocol}://{host}/") }
}

impl Handler {
    fn on_message(&self, message: &WKScriptMessage) {
        let ivars = self.ivars();
        let Some(shared) = ivars.shared.upgrade() else { return };
        // SAFETY: méthodes sans argument d'un message vivant, sur le fil principal.
        let (webview, frame, body, main) = unsafe {
            let frame = message.frameInfo();
            let main = frame.isMainFrame();
            (message.webView(), frame, message.body(), main)
        };
        let Some(webview) = webview.filter(|webview| std::ptr::from_ref::<WKWebView>(webview) as usize == ivars.view) else { return };
        let Ok(text) = body.downcast::<NSString>() else { return };
        // Mesuré avant d'être copié (en unités UTF-16, donc au plus un tiers des octets).
        if text.length() > pages::MAX_MESSAGE + pages::MESSAGE_PREFIX.len() {
            return;
        }
        let text = Secret::from(text.to_string());
        let Some(body) = text.expose().strip_prefix(pages::MESSAGE_PREFIX).map(Secret::from) else { return };
        let (id, page, source) = (ivars.id, page_url(&webview), frame_site(&frame));
        if main {
            return shared.emit(EngineMsg::FormMessage { id, page, source, frame: None, body });
        }
        let focus = matches!(pages::parse(body.expose()), Some(pages::PageMessage::Focus(_)));
        // Les autres messages n'appellent pas de réponse dans leur cadre.
        let key = if focus { self.keep(frame) } else { 0 };
        let message = move |place: Option<FramePlace>| EngineMsg::FormMessage {
            id,
            page: page.clone(),
            source: source.clone(),
            frame: Some(FormFrame { key, place }),
            body: body.clone(),
        };
        if !focus {
            return shared.emit(message(None));
        }
        // La page qui contient le cadre dit où il est.
        let emit = shared.emit.clone();
        let answered = RcBlock::new(move |answer: *mut AnyObject, _: *mut NSError| {
            // SAFETY: réponse de WebKit, vivante pendant l'appel, ou nulle.
            let answer = unsafe { answer.as_ref() }.and_then(|answer| answer.downcast_ref::<NSString>()).map(ToString::to_string);
            emit(message(answer.as_deref().and_then(pages::frame_place)));
        });
        // SAFETY: WKWebView vivante, sur le fil principal.
        unsafe { webview.evaluateJavaScript_completionHandler(&NSString::from_str(pages::FRAME_PLACE_SCRIPT), Some(&answered)) };
    }

    /// Retient un cadre, pour le remplir ; donne son numéro.
    fn keep(&self, frame: Retained<WKFrameInfo>) -> u32 {
        let ivars = self.ivars();
        let key = ivars.last_key.get() + 1;
        ivars.last_key.set(key);
        let mut frames = ivars.frames.borrow_mut();
        frames.push_back((key, frame));
        if frames.len() > MAX_FRAMES {
            frames.pop_front();
        }
        key
    }
}

/// Reçoit les messages de la page `id`.
pub(super) fn attach(
    webview: &WKWebView,
    controller: &WKUserContentController,
    shared: &Rc<Shared>,
    id: TabId,
    mtm: MainThreadMarker,
) -> Retained<Handler> {
    let handler = mtm.alloc::<Handler>().set_ivars(HandlerIvars {
        shared: Rc::downgrade(shared),
        id,
        view: std::ptr::from_ref(webview) as usize,
        frames: RefCell::default(),
        last_key: Cell::default(),
    });
    // SAFETY: initialiseur de NSObject ; le contrôleur retient ce qu'on lui
    // donne. Le nom est libéré d'abord : le donner deux fois est une erreur.
    unsafe {
        let handler: Retained<Handler> = msg_send![super(handler), init];
        let name = ns_string!("titanfoxForms");
        controller.removeScriptMessageHandlerForName(name);
        controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*handler), name);
        handler
    }
}

impl State {
    /// Remplissage activé, changé ou arrêté : dans les prochains documents et
    /// dans les pages ouvertes.
    pub(super) fn set_form_filler(&mut self, addresses: bool, cards: bool, capture: bool) {
        let enabled = addresses || cards;
        let script = if enabled { pages::document_script(addresses, cards, capture) } else { String::new() };
        if self.form_script == script {
            return;
        }
        let live = if enabled { script.clone() } else { pages::STOP_SCRIPT.to_owned() };
        self.form_script = script;
        self.replace_addon_scripts();
        for page in self.pages.values() {
            let _ = page.view.evaluate_script(&live);
        }
    }

    /// Remplit un formulaire. L'origine de l'onglet est comparée à l'adresse
    /// que WebKit donne maintenant ; le script revérifie, dans la page ou dans
    /// le cadre, qu'il est encore chez `origin`.
    pub(super) fn fill_form(&self, id: TabId, page: &str, origin: &str, frame: Option<u32>, field: u32, values: &Secret) {
        let Some((tab, handler)) = self.pages.get(&id).and_then(|tab| Some((tab, tab.forms.as_ref()?))) else { return };
        let webview = tab.view.webview();
        if web_origin(&page_url(&webview)).as_deref() != Some(page) {
            return;
        }
        let script = pages::fill_script(origin, frame.is_some(), field, values);
        let Some(key) = frame else {
            if origin == page {
                let _ = tab.view.evaluate_script(script.expose());
            }
            return;
        };
        let Some(mtm) = MainThreadMarker::new() else { return };
        let frame = handler.ivars().frames.borrow().iter().find(|(known, _)| *known == key).map(|(_, frame)| frame.clone());
        if let Some(frame) = frame {
            // SAFETY: WKWebView et cadre vivants, sur le fil principal. Un cadre
            // disparu ne donne qu'une erreur.
            unsafe {
                webview.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(script.expose()),
                    Some(&frame),
                    &WKContentWorld::pageWorld(mtm),
                    None,
                );
            }
        }
    }
}
