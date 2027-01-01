//! Délégués de TitanFox posés devant ceux de wry sur chaque WKWebView.
//!
//! wry implémente les délégués de navigation et d'interface de WebKit
//! (chargements, téléchargements, nouvelles fenêtres, sélecteur de
//! fichiers…) sans offrir tout ce dont TitanFox a besoin. Ces délégués
//! traitent eux-mêmes quelques messages de WebKit et transmettent tous les
//! autres à ceux de wry, intacts (`forwardingTargetForSelector:`) :
//! - navigation : pages entières bloquées (« Bloquer ce site »), fenêtres
//!   publicitaires redirigées, liens ouverts en arrière-plan (Cmd+clic, clic
//!   molette), liens magnet ou vers une autre application, début de chargement et compteur du bouclier ;
//! - interface : `alert()`, `confirm()`, `prompt()` (que wry laisse sans
//!   réponse) et caméra / micro (que wry accorde sans demander), confiés aux
//!   dialogues de TitanFox ;
//! - observateur de l'adresse : pages à une seule page (`pushState`).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::rc::Rc;

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::NSEventModifierFlags;
use objc2_foundation::{
    NSDictionary, NSError, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSString, NSURL, NSURLAuthenticationChallenge, NSURLCredential, NSURLCredentialPersistence, NSURLErrorCancelled,
    NSURLErrorFailingURLErrorKey, NSURLSessionAuthChallengeDisposition, ns_string,
};
use objc2_web_kit::{
    WKDownload, WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationType, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebExtensionTabChangedProperties, WKWebView,
};
use titanfox_ipc::{DialogKind, EngineMsg, LoadState, LoginChallenge, TabId};

use super::{Shared, later, page_url};

thread_local! {
    /// Serveurs qui ont demandé des identifiants (« hôte:port »).
    static PROTECTED: RefCell<HashSet<String>> = RefCell::default();
}

/// Site protégé par mot de passe : TitanFox n'a pas les identifiants, ses
/// fichiers sont téléchargés par la page.
pub(super) fn is_protected(address: &str) -> bool {
    let Ok(url) = url::Url::parse(address) else { return false };
    let server = format!("{}:{}", url.host_str().unwrap_or_default(), url.port_or_known_default().unwrap_or_default());
    PROTECTED.with_borrow(|known| known.contains(&server))
}

/// L'objet `inner` répond-il au message `selector` ?
fn responds(inner: &AnyObject, selector: Sel) -> bool {
    // SAFETY: tout objet Objective-C répond à `respondsToSelector:`.
    unsafe { msg_send![inner, respondsToSelector: selector] }
}

// --- Navigation -----------------------------------------------------------------

pub(super) struct NavigationIvars {
    /// Délégué de wry, qui reçoit tout le reste.
    inner: Retained<ProtocolObject<dyn WKNavigationDelegate>>,
    shared: Rc<Shared>,
    id: TabId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = NavigationIvars]
    pub(super) struct Navigation;

    unsafe impl NSObjectProtocol for Navigation {}

    unsafe impl WKNavigationDelegate for Navigation {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            webview: &WKWebView,
            action: &WKNavigationAction,
            handler: &Block<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            if self.intercept(webview, action) {
                handler.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            // Le reste (téléchargements notamment) : wry.
            let inner: &AnyObject = self.inner();
            if responds(inner, sel!(webView:decidePolicyForNavigationAction:decisionHandler:)) {
                // SAFETY: même message, mêmes arguments, transmis au délégué de wry.
                unsafe {
                    let () = msg_send![inner, webView: webview, decidePolicyForNavigationAction: action, decisionHandler: handler];
                }
            } else {
                handler.call((WKNavigationActionPolicy::Allow,));
            }
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, _webview: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            super::downloads::follow(self.ivars().id, download, &self.ivars().shared.emit);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, _webview: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            super::downloads::follow(self.ivars().id, download, &self.ivars().shared.emit);
        }

        // Sans ce message, WebKit refuse toute demande d'identifiants : un site
        // protégé par mot de passe (« htaccess ») n'affiche que son refus.
        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn did_receive_challenge(&self, webview: &WKWebView, challenge: &NSURLAuthenticationChallenge, handler: &ChallengeBlock) {
            let space = challenge.protectionSpace();
            let method = space.authenticationMethod().to_string();
            if method == "NSURLAuthenticationMethodServerTrust"
                && let Some(credential) = super::certificates::answer(&self.ivars().shared, &space)
            {
                handler.call((NSURLSessionAuthChallengeDisposition::UseCredential, Retained::as_ptr(&credential).cast_mut()));
                return;
            }
            let host = space.host().to_string();
            let page = url::Url::parse(&page_url(webview)).ok().and_then(|url| url.host_str().map(str::to_owned));
            // Une image ou un cadre d'un autre site ne demande rien : la question
            // passerait pour celle de la page. Certificats : décision de WebKit.
            let ours = space.isProxy() || page.is_some_and(|page| page.trim_matches(['[', ']']).eq_ignore_ascii_case(host.trim_matches(['[', ']'])));
            let known = ["HTTPBasic", "HTTPDigest", "NTLM", "Default"].iter().any(|name| method == format!("NSURLAuthenticationMethod{name}"));
            if !known || !ours {
                handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
                return;
            }
            let port = space.port();
            PROTECTED.with_borrow_mut(|known| known.insert(format!("{host}:{port}")));
            let named = if matches!(port, 0 | 80 | 443) { host.clone() } else { format!("{host}:{port}") };
            let scheme = space.protocol().map_or_else(|| "https".to_owned(), |scheme| scheme.to_string());
            let server = if space.isProxy() {
                named
            } else {
                titanfox_pages::passwords::web_origin(&format!("{scheme}://{host}:{port}")).unwrap_or(named)
            };
            let challenge = LoginChallenge {
                server,
                realm: space.realm().map(|realm| realm.to_string()).unwrap_or_default(),
                own: !space.isProxy(),
                proxy: space.isProxy(),
                refused: challenge.previousFailureCount() > 0,
            };
            let NavigationIvars { shared, id, .. } = self.ivars();
            hold_dialog(shared, *id, Answer::Login(handler.copy()));
            shared.emit(EngineMsg::Login { id: *id, challenge });
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start_provisional_navigation(&self, _webview: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().shared.navigation_started(self.ivars().id);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional_navigation(&self, webview: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.navigation_failed(webview, error, true);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail_navigation(&self, webview: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            self.navigation_failed(webview, error, false);
        }

        #[unsafe(method(webView:didReceiveServerRedirectForProvisionalNavigation:))]
        fn did_receive_redirect(&self, webview: &WKWebView, _navigation: Option<&WKNavigation>) {
            // Fenêtre ouverte par une page puis redirigée par le serveur vers
            // un domaine publicitaire (pop-under) : fermée.
            let url = page_url(webview);
            let NavigationIvars { shared, id, .. } = self.ivars();
            if shared.refuse_fresh_window(*id, &url) {
                // SAFETY: WKWebView vivante, sur le fil principal.
                unsafe { webview.stopLoading() };
            } else {
                // Redirigée vers un site autorisé (ou l'inverse) : listes de
                // règles à suivre avant que la page ne charge quoi que ce soit.
                shared.sync_rules(*id, &url);
            }
        }
    }

    impl Navigation {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            // SAFETY: méthode de NSObject.
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || responds(self.inner(), selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast::<AnyObject>().cast_mut()
        }

        /// Message privé de WebKit : une liste de règles a agi sur une
        /// ressource de la page (macOS 10.15 et suivants). Seul moyen de
        /// compter les ressources que WebKit bloque lui-même ; s'il manque,
        /// le bouclier ne compte que ce que TitanFox refuse lui-même.
        #[unsafe(method(_webView:contentRuleListWithIdentifier:performedAction:forURL:))]
        fn content_rule_list_action(
            &self,
            _webview: &WKWebView,
            identifier: Option<&NSString>,
            action: Option<&AnyObject>,
            url: Option<&NSURL>,
        ) {
            let ours = identifier.is_some_and(|identifier| {
                identifier.to_string().starts_with(titanfox_pages::content_rules::IDENTIFIER_PREFIX)
            });
            let blocked = action.is_some_and(|action| {
                // SAFETY: propriété booléenne de `_WKContentRuleListAction`, vérifiée avant l'appel.
                responds(action, sel!(blockedLoad)) && unsafe { msg_send![action, blockedLoad] }
            });
            if ours && blocked {
                let url = url.and_then(|url| url.absoluteString()).map(|url| url.to_string()).unwrap_or_default();
                self.ivars().shared.count_blocked(self.ivars().id, &url);
            }
        }
    }
);

impl Navigation {
    /// Pose le délégué de TitanFox devant celui de wry ; `None` si la page
    /// n'en a pas (elle garde alors celui de wry seul).
    pub(super) fn install(webview: &WKWebView, shared: Rc<Shared>, id: TabId, mtm: MainThreadMarker) -> Option<Retained<Self>> {
        // SAFETY: WKWebView vivante, sur le fil principal.
        let inner = unsafe { webview.navigationDelegate() }?;
        let this = mtm.alloc::<Self>().set_ivars(NavigationIvars { inner, shared, id });
        // SAFETY: `init` de NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: la WKWebView ne retient pas son délégué : la page le garde.
        unsafe { webview.setNavigationDelegate(Some(ProtocolObject::from_ref(&*this))) };
        Some(this)
    }

    fn inner(&self) -> &AnyObject {
        let inner: &ProtocolObject<dyn WKNavigationDelegate> = &self.ivars().inner;
        // SAFETY: un objet de protocole est un objet Objective-C.
        unsafe { &*(inner as *const ProtocolObject<dyn WKNavigationDelegate>).cast::<AnyObject>() }
    }

    /// Chargement interrompu : le shell arrête d'attendre la page. Si
    /// l'adresse n'a pas pu être ouverte (réseau, certificat…), une page
    /// d'erreur de TitanFox la remplace, comme celle de WebView2.
    fn navigation_failed(&self, webview: &WKWebView, error: &NSError, provisional: bool) {
        let NavigationIvars { shared, id, .. } = self.ivars();
        let id = *id;
        let url = page_url(webview);
        if !url.is_empty() {
            shared.emit(EngineMsg::UrlChanged { id, url });
        }
        shared.emit(EngineMsg::LoadStateChanged { id, state: LoadState::Complete });
        // SAFETY: WKWebView vivante, sur le fil principal.
        let (back, forward) = unsafe { (webview.canGoBack(), webview.canGoForward()) };
        shared.emit(EngineMsg::HistoryChanged { id, can_go_back: back, can_go_forward: forward });
        // Chargement remplacé par un autre, devenu téléchargement, ou adresse
        // qu'une autre application ouvre : pas une erreur.
        let (domain, code) = (error.domain().to_string(), error.code());
        let ignored = (domain == "NSURLErrorDomain" && code == NSURLErrorCancelled)
            || (domain == "WebKitErrorDomain" && matches!(code, 101 | 102 | 204));
        if !provisional || ignored {
            return;
        }
        // SAFETY: clé constante de Foundation.
        let failed = error
            .userInfo()
            .objectForKey(unsafe { NSURLErrorFailingURLErrorKey })
            .and_then(|value| value.downcast::<NSURL>().ok())
            .and_then(|value| value.absoluteString())
            .map(|value| value.to_string());
        if let Some(failed) = failed.filter(|url| url.starts_with("http://") || url.starts_with("https://")) {
            let message = error.localizedDescription().to_string();
            later(shared.key, move |state| {
                if domain != "NSURLErrorDomain" || !state.show_certificate_page(id, &failed, code) {
                    state.show_error_page(id, failed, message);
                }
            });
        }
    }

    /// Navigation traitée par TitanFox (et annulée côté WebKit) ?
    fn intercept(&self, webview: &WKWebView, action: &WKNavigationAction) -> bool {
        let NavigationIvars { shared, id, .. } = self.ivars();
        let id = *id;
        // SAFETY: objets passés par WebKit, vivants pendant le rappel.
        let (request, main_frame, kind, flags, button) = unsafe {
            (
                action.request(),
                action.targetFrame().is_some_and(|frame| frame.isMainFrame()),
                action.navigationType(),
                action.modifierFlags(),
                action.buttonNumber(),
            )
        };
        let Some(url) = request.URL().and_then(|url| url.absoluteString()).map(|url| url.to_string()) else {
            return false;
        };
        if super::certificates::follow(shared, id, &url) {
            return true;
        }
        // Les liens magnet vont au gestionnaire de téléchargements.
        if url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:")) {
            shared.emit(EngineMsg::Download {
                id,
                url,
                referrer: None,
                cookies: None,
                user_agent: None,
                filename: None,
                size: None,
                ticket: None,
                engine_only: false,
            });
            return true;
        }
        // Une autre application (`claude://`, `mailto:`…), dans la page comme
        // dans un cadre invisible.
        if shared.hand_over(id, &page_url(webview), &url, kind == WKNavigationType::LinkActivated) {
            return true;
        }
        // Cmd+clic ou clic molette sur un lien : nouvel onglet, en arrière-plan
        // (au premier plan avec Maj), comme dans Safari.
        let web = url.starts_with("http://") || url.starts_with("https://");
        if kind == WKNavigationType::LinkActivated
            && web
            && (flags.contains(NSEventModifierFlags::Command) || button == 2)
        {
            let background = !flags.contains(NSEventModifierFlags::Shift);
            later(shared.key, move |state| state.open_child(id, url, None, background));
            return true;
        }
        if !main_frame {
            return false;
        }
        // Page de TitanFox d'un site bloqué, qui s'affiche à son adresse.
        if shared.take_allowed_once(id, &url) {
            shared.sync_rules(id, &url);
            return false;
        }
        // Fenêtre publicitaire : l'onglet tout juste ouvert part vers une publicité.
        if shared.refuse_fresh_window(id, &url) {
            return true;
        }
        // Site bloqué en entier : la page de TitanFox remplace la sienne (pas
        // comptée au bouclier, comme avec WebView2).
        if shared.blocks_document(&url) {
            later(shared.key, move |state| state.show_blocked_page(id, url));
            return true;
        }
        // Page qui va se charger : sans listes de règles sur un site autorisé.
        shared.sync_rules(id, &url);
        false
    }
}

// --- Interface : dialogues, caméra et micro -------------------------------------------

/// Réponse attendue par WebKit (il exige qu'elle arrive, une fois).
pub(super) enum Answer {
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt(RcBlock<dyn Fn(*mut NSString)>),
    Login(RcBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>),
}

type ChallengeBlock = Block<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>;

/// Identifiants saisis dans le dialogue de connexion d'un serveur.
#[derive(serde::Deserialize)]
struct Login {
    user: String,
    password: String,
}

impl Answer {
    fn send(self, ok: bool, value: Option<String>) {
        match self {
            Self::Alert(handler) => handler.call(()),
            Self::Confirm(handler) => handler.call((Bool::new(ok),)),
            Self::Prompt(handler) => match ok.then(|| NSString::from_str(&value.unwrap_or_default())) {
                Some(text) => handler.call((Retained::as_ptr(&text).cast_mut(),)),
                None => handler.call((std::ptr::null_mut(),)),
            },
            // Retenus par WebKit jusqu'à la fermeture de TitanFox. Annulé : le
            // serveur affiche sa page de refus, comme dans les autres navigateurs.
            Self::Login(handler) => match value.filter(|_| ok).and_then(|value| serde_json::from_str::<Login>(&value).ok()) {
                Some(login) => {
                    let credential = NSURLCredential::credentialWithUser_password_persistence(
                        &NSString::from_str(&login.user),
                        &NSString::from_str(&login.password),
                        NSURLCredentialPersistence::ForSession,
                    );
                    handler.call((NSURLSessionAuthChallengeDisposition::UseCredential, Retained::as_ptr(&credential).cast_mut()));
                },
                None => handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut())),
            },
        }
    }
}

/// Dialogue JavaScript ouvert dans le shell. Sans réponse (onglet fermé,
/// autre dialogue), il est annulé.
pub(super) struct PendingDialog {
    tab: TabId,
    answer: Option<Answer>,
}

impl PendingDialog {
    pub(super) fn tab(&self) -> TabId {
        self.tab
    }

    pub(super) fn answer(mut self, ok: bool, value: Option<String>) {
        if let Some(answer) = self.answer.take() {
            answer.send(ok, value);
        }
    }
}

impl Drop for PendingDialog {
    fn drop(&mut self) {
        if let Some(answer) = self.answer.take() {
            answer.send(false, None);
        }
    }
}

/// Réponse de l'application à une demande de caméra ou de micro.
type Decision = RcBlock<dyn Fn(WKPermissionDecision)>;

/// Demande de caméra et/ou de micro : une question du shell par appareil.
pub(super) struct MediaRequest {
    tab: TabId,
    handler: RefCell<Option<Decision>>,
    /// Réponses encore attendues.
    remaining: Cell<u8>,
}

impl MediaRequest {
    pub(super) fn tab(&self) -> TabId {
        self.tab
    }

    /// Réponse du shell pour un appareil : un refus suffit à tout refuser.
    pub(super) fn answer(&self, allow: bool) {
        self.remaining.set(self.remaining.get().saturating_sub(1));
        if !allow {
            self.decide(WKPermissionDecision::Deny);
        } else if self.remaining.get() == 0 {
            self.decide(WKPermissionDecision::Grant);
        }
    }

    fn decide(&self, decision: WKPermissionDecision) {
        let handler = self.handler.borrow_mut().take();
        if let Some(handler) = handler {
            handler.call((decision,));
        }
    }
}

impl Drop for MediaRequest {
    fn drop(&mut self) {
        self.decide(WKPermissionDecision::Deny);
    }
}

pub(super) struct UiIvars {
    /// Délégué de wry, qui reçoit tout le reste.
    inner: Retained<ProtocolObject<dyn WKUIDelegate>>,
    shared: Rc<Shared>,
    id: TabId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = UiIvars]
    pub(super) struct Ui;

    unsafe impl NSObjectProtocol for Ui {}

    unsafe impl WKUIDelegate for Ui {
        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(&self, _webview: &WKWebView, message: &NSString, _frame: &WKFrameInfo, handler: &Block<dyn Fn()>) {
            self.open_dialog(DialogKind::Alert, message, None, Answer::Alert(handler.copy()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, _webview: &WKWebView, message: &NSString, _frame: &WKFrameInfo, handler: &Block<dyn Fn(Bool)>) {
            self.open_dialog(DialogKind::Confirm, message, None, Answer::Confirm(handler.copy()));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _webview: &WKWebView,
            prompt: &NSString,
            default: Option<&NSString>,
            _frame: &WKFrameInfo,
            handler: &Block<dyn Fn(*mut NSString)>,
        ) {
            self.open_dialog(DialogKind::Prompt, prompt, default, Answer::Prompt(handler.copy()));
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_capture(
            &self,
            _webview: &WKWebView,
            origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            kind: WKMediaCaptureType,
            handler: &Block<dyn Fn(WKPermissionDecision)>,
        ) {
            let kinds: &[&str] = match kind {
                WKMediaCaptureType::Camera => &["camera"],
                WKMediaCaptureType::Microphone => &["microphone"],
                WKMediaCaptureType::CameraAndMicrophone => &["camera", "microphone"],
                _ => &[],
            };
            if kinds.is_empty() {
                handler.call((WKPermissionDecision::Deny,));
                return;
            }
            let UiIvars { shared, id, .. } = self.ivars();
            let origin = security_origin(origin);
            let pending = Rc::new(MediaRequest {
                tab: *id,
                handler: RefCell::new(Some(handler.copy())),
                remaining: Cell::new(kinds.len() as u8),
            });
            for kind in kinds {
                let request = shared.next_request();
                shared.permissions.borrow_mut().insert(request, pending.clone());
                shared.emit(EngineMsg::PermissionRequest { id: *id, request, origin: origin.clone(), kind: (*kind).into() });
            }
        }
    }

    impl Ui {
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            // SAFETY: méthode de NSObject.
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || responds(self.inner(), selector)
        }

        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().inner).cast::<AnyObject>().cast_mut()
        }
    }
);

impl Ui {
    /// Pose le délégué de TitanFox devant celui de wry (voir [`Navigation::install`]).
    pub(super) fn install(webview: &WKWebView, shared: Rc<Shared>, id: TabId, mtm: MainThreadMarker) -> Option<Retained<Self>> {
        // SAFETY: WKWebView vivante, sur le fil principal.
        let inner = unsafe { webview.UIDelegate() }?;
        let this = mtm.alloc::<Self>().set_ivars(UiIvars { inner, shared, id });
        // SAFETY: `init` de NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: la WKWebView ne retient pas son délégué : la page le garde.
        unsafe { webview.setUIDelegate(Some(ProtocolObject::from_ref(&*this))) };
        Some(this)
    }

    fn inner(&self) -> &AnyObject {
        let inner: &ProtocolObject<dyn WKUIDelegate> = &self.ivars().inner;
        // SAFETY: un objet de protocole est un objet Objective-C.
        unsafe { &*(inner as *const ProtocolObject<dyn WKUIDelegate>).cast::<AnyObject>() }
    }

    fn open_dialog(&self, kind: DialogKind, message: &NSString, default: Option<&NSString>, answer: Answer) {
        let default = default.map(|text| text.to_string()).unwrap_or_default();
        open_dialog(&self.ivars().shared, self.ivars().id, kind, message.to_string(), default, answer);
    }
}

/// Dialogue de la page confié au shell, qui n'en montre qu'un à la fois :
/// le précédent, s'il attend encore, est annulé.
fn open_dialog(shared: &Shared, id: TabId, kind: DialogKind, message: String, default: String, answer: Answer) {
    hold_dialog(shared, id, answer);
    shared.emit(EngineMsg::Dialog { id, kind, message, default });
}

/// Une question à la fois : la précédente, sans réponse, est annulée.
fn hold_dialog(shared: &Shared, id: TabId, answer: Answer) {
    let previous = shared.dialog.replace(Some(PendingDialog { tab: id, answer: Some(answer) }));
    drop(previous);
}

/// Origine d'une demande, écrite comme le shell les retient (« https://site.fr »).
fn security_origin(origin: &WKSecurityOrigin) -> String {
    // SAFETY: objet passé par WebKit, vivant pendant le rappel.
    let (scheme, host, port) = unsafe { (origin.protocol().to_string(), origin.host().to_string(), origin.port()) };
    let raw = if port > 0 { format!("{scheme}://{host}:{port}") } else { format!("{scheme}://{host}") };
    url::Url::parse(&raw).map(|url| url.origin().ascii_serialization()).unwrap_or(raw)
}

// --- Adresse des pages à une seule page --------------------------------------------

pub(super) struct UrlObserverIvars {
    webview: Retained<WKWebView>,
    shared: Rc<Shared>,
    id: TabId,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = UrlObserverIvars]
    pub(super) struct UrlObserver;

    /// NSKeyValueObserving.
    impl UrlObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            let UrlObserverIvars { webview, shared, id } = self.ivars();
            // Pendant un chargement, c'est sa fin qui donne l'adresse (après
            // les redirections) : seules les adresses changées par la page
            // elle-même (`pushState`, ancres) passent ici.
            // SAFETY: WKWebView vivante, sur le fil principal.
            if unsafe { webview.isLoading() } {
                return;
            }
            if key_path.is_some_and(|path| path.to_string() == "URL") {
                let url = page_url(webview);
                if !url.is_empty() {
                    shared.emit(EngineMsg::UrlChanged { id: *id, url });
                    shared.ext_tab_changed(*id, WKWebExtensionTabChangedProperties::URL);
                }
            }
            // SAFETY: idem.
            let (back, forward) = unsafe { (webview.canGoBack(), webview.canGoForward()) };
            shared.emit(EngineMsg::HistoryChanged { id: *id, can_go_back: back, can_go_forward: forward });
        }
    }

    unsafe impl NSObjectProtocol for UrlObserver {}
);

impl UrlObserver {
    pub(super) fn new(webview: &WKWebView, shared: Rc<Shared>, id: TabId, mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(UrlObserverIvars { webview: webview.retain(), shared, id });
        // SAFETY: `init` de NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        // SAFETY: propriétés observables de WKWebView ; retirées dans `drop`.
        unsafe {
            for path in [ns_string!("URL"), ns_string!("canGoBack"), ns_string!("canGoForward")] {
                webview.addObserver_forKeyPath_options_context(&this, path, NSKeyValueObservingOptions::New, std::ptr::null_mut());
            }
        }
        this
    }
}

impl Drop for UrlObserver {
    fn drop(&mut self) {
        let webview = &self.ivars().webview;
        // SAFETY: observations posées dans `new`.
        unsafe {
            for path in [ns_string!("URL"), ns_string!("canGoBack"), ns_string!("canGoForward")] {
                webview.removeObserver_forKeyPath(self, path);
            }
        }
    }
}
