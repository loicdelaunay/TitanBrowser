//! Messages des scripts de TitanFox (`window.ipc.postMessage`).
//!
//! wry les reçoit aussi, mais jette ceux dont l'adresse n'entre pas dans son
//! type `Uri` : tous ceux d'une page de l'ordinateur (`file:///…`). Raccourcis,
//! choix d'un élément, icônes… n'y marchaient donc pas. Ce relais prend sa
//! place, sous le même nom ; wry le retire avec la page.

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSString, NSURLRequest, ns_string};
use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};

/// Adresse du document qui parle, donnée par WebKit, puis son message.
type OnMessage = Box<dyn Fn(&str, &str)>;

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes ; pas de `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OnMessage]
    pub(super) struct Relay;

    unsafe impl NSObjectProtocol for Relay {}

    unsafe impl WKScriptMessageHandler for Relay {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn received(&self, _: &WKUserContentController, message: &WKScriptMessage) {
            // SAFETY: méthodes sans argument d'un message vivant, sur le fil
            // principal ; la requête d'un cadre peut manquer.
            let (body, request) = unsafe {
                let frame = message.frameInfo();
                let request: Option<Retained<NSURLRequest>> = msg_send![&*frame, request];
                (message.body(), request)
            };
            let Ok(body) = body.downcast::<NSString>() else { return };
            let address = request.and_then(|request| request.URL()).and_then(|url| url.absoluteString());
            let address = address.map_or_else(|| "about:blank".to_owned(), |address| address.to_string());
            (self.ivars())(without_fragment(&address), &body.to_string());
        }
    }
);

/// Adresse sans son ancre, comme la donnait wry.
fn without_fragment(address: &str) -> &str {
    address.split('#').next().unwrap_or(address)
}

/// Remplace le relais de wry pour la page de `controller`, qui retient le nôtre.
pub(super) fn attach(controller: &WKUserContentController, on_message: OnMessage, mtm: MainThreadMarker) {
    let relay = mtm.alloc::<Relay>().set_ivars(on_message);
    // SAFETY: initialiseur de NSObject. Le nom est libéré d'abord : le donner
    // deux fois est une erreur.
    unsafe {
        let relay: Retained<Relay> = msg_send![super(relay), init];
        let name = ns_string!("ipc");
        controller.removeScriptMessageHandlerForName(name);
        controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*relay), name);
    }
}
