//! Fenêtres de connexion ouvertes par les pages (macOS) : « Se connecter
//! avec Google », Apple, Microsoft, paiements…
//!
//! Une page qui demande une fenêtre d'une taille donnée (`window.open(url,
//! nom, "width=…,height=…")`) obtient, comme dans Safari et comme avec
//! WebView2 sous Windows, une vraie fenêtre au-dessus de TitanFox. Elle est
//! créée avec la configuration que WebKit fournit : elle garde son lien avec
//! la page (`window.opener`, `postMessage`), indispensable pour que la
//! connexion revienne au site, et se ferme quand le site la ferme
//! (`window.close()`). Les autres fenêtres demandées restent des onglets.

use std::cell::RefCell;

use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowOrderingMode, NSWindowStyleMask};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{WKUIDelegate, WKWebView};
use wry::NewWindowFeatures;

/// Bornes de la taille demandée par la page.
const MIN_SIZE: (f64, f64) = (320., 320.);
const MAX_SIZE: (f64, f64) = (1200., 1000.);

struct Popup {
    window: Retained<NSWindow>,
    _webview: Retained<WKWebView>,
    _delegate: Retained<PopupUi>,
}

thread_local! {
    /// Fenêtres ouvertes : AppKit ne garde pas une fenêtre créée hors d'un
    /// contrôleur, et la WKWebView ne retient pas son délégué.
    static POPUPS: RefCell<Vec<Popup>> = const { RefCell::new(Vec::new()) };
}

pub(super) struct PopupUiIvars {
    window: Retained<NSWindow>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PopupUiIvars]
    struct PopupUi;

    unsafe impl NSObjectProtocol for PopupUi {}

    unsafe impl WKUIDelegate for PopupUi {
        /// `window.close()` : le site a fini (connexion renvoyée à la page).
        #[unsafe(method(webViewDidClose:))]
        fn web_view_did_close(&self, _webview: &WKWebView) {
            let window = MainThreadBound::new(self.ivars().window.clone(), self.mtm());
            // Hors de ce rappel : fermer la fenêtre libère ce délégué.
            DispatchQueue::main().exec_async(move || {
                if let Some(mtm) = MainThreadMarker::new() {
                    close(window.get(mtm));
                }
            });
        }
    }
);

impl PopupUi {
    fn new(mtm: MainThreadMarker, window: Retained<NSWindow>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(PopupUiIvars { window });
        // SAFETY: `init` de NSObject.
        unsafe { msg_send![super(this), init] }
    }
}

/// Fenêtre de connexion demandée par la page `features.opener` vers `url` :
/// `None` si elle n'a pas demandé de taille (un onglet suffit) ou si la
/// fenêtre n'a pas pu être créée.
pub(super) fn open(url: &str, features: &NewWindowFeatures) -> Option<Retained<WKWebView>> {
    let size = features.size?;
    let mtm = MainThreadMarker::new()?;
    prune();
    let opener = &features.opener.webview;
    let size = NSSize::new(
        size.width.clamp(MIN_SIZE.0, MAX_SIZE.0),
        size.height.clamp(MIN_SIZE.1, MAX_SIZE.1),
    );
    // Centrée sur la fenêtre de TitanFox (la position demandée par la page
    // vise souvent un autre écran ou un coin).
    let parent = opener.window();
    let origin = parent.as_ref().map_or(NSPoint::new(200., 200.), |parent| {
        let frame = parent.frame();
        NSPoint::new(
            frame.origin.x + (frame.size.width - size.width) / 2.,
            frame.origin.y + (frame.size.height - size.height) / 2.,
        )
    });
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    // SAFETY: objets AppKit et WebKit créés sur le fil principal ; la
    // configuration est celle que WebKit impose pour cette fenêtre.
    unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(origin, size),
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned));
        window.setTitle(&NSString::from_str(host.as_deref().unwrap_or("TitanFox")));
        let webview = WKWebView::initWithFrame_configuration(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0., 0.), size),
            &features.opener.target_configuration,
        );
        // Même agent utilisateur que la page : sans lui, celui de WebKit
        // (sans « Safari »), que Google refuse pour se connecter.
        if let Some(agent) = opener.customUserAgent() {
            webview.setCustomUserAgent(Some(&agent));
        }
        let delegate = PopupUi::new(mtm, window.clone());
        webview.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        window.setContentView(Some(&webview));
        // Au-dessus de TitanFox, et suit sa fenêtre.
        if let Some(parent) = &parent {
            parent.addChildWindow_ordered(&window, NSWindowOrderingMode::Above);
        }
        window.makeKeyAndOrderFront(None);
        POPUPS.with(|popups| {
            popups.borrow_mut().push(Popup { window, _webview: webview.clone(), _delegate: delegate });
        });
        Some(webview)
    }
}

/// Ferme une fenêtre de connexion et l'oublie.
fn close(window: &NSWindow) {
    if let Some(parent) = window.parentWindow() {
        parent.removeChildWindow(window);
    }
    window.close();
    prune();
}

/// Oublie les fenêtres fermées (par le site ou par l'utilisateur).
fn prune() {
    POPUPS.with(|popups| {
        popups.borrow_mut().retain(|popup| popup.window.isVisible() || popup.window.isMiniaturized());
    });
}
