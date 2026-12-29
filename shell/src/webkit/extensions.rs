//! Extensions avec WebKit (macOS 15.4 et suivants) : les extensions Chrome
//! installées dans `<profil>/extensions/<dossier>/` (les mêmes que pour
//! WebView2) sont chargées par un `WKWebExtensionController` commun à toutes
//! les fenêtres du processus.
//!
//! - Chaque page est créée avec ce contrôleur (scripts de contenu injectés
//!   par WebKit) ; les pages d'une extension (options, popup détaché) avec la
//!   configuration de son contexte, seule autorisée à les charger.
//! - Chaque extension reçoit un contexte d'identifiant stable
//!   (`crate::extensions::runtime_id`) : ses données survivent aux
//!   redémarrages, et ses pages sont à `chrome-extension://<id>/…`, comme dans
//!   Chrome : des extensions vérifient ce schéma (les suggestions de Bitwarden
//!   refusent en silence le `webkit-extension` proposé par WebKit).
//! - Les permissions et sites du manifeste sont accordés à l'installation,
//!   comme Chrome ; les demandes ultérieures sont accordées.
//! - Onglets et fenêtres de TitanFox sont présentés aux extensions
//!   ([`ExtTab`], [`ExtWindow`]) et le contrôleur est prévenu de leurs
//!   changements (ouverture, fermeture, activation, adresse, titre).
//! - Le popup de la barre d'outils est celui de WebKit (`NSPopover`), placé
//!   sous le bouton de l'extension.
//! - Ce qui manque à WebKit (`Symbol.dispose`, un `WebSocket` sûr dans le fond)
//!   est ajouté avant le code de l'extension (`crate::extensions::prepare_for_webkit`).
//! - Messages « natifs » de Bitwarden (presse-papiers, export) : traités ici,
//!   comme le fait son application pour Safari.
//!
//! Sur un macOS plus ancien (classes absentes), rien n'est chargé.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Weak;
use std::time::Duration;

use block2::{Block, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{NSEventModifierFlags, NSModalResponseOK, NSPasteboard, NSPasteboardTypeString, NSSavePanel, NSView};
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSet, NSSize, NSString, NSURL,
    NSUUID,
};
use objc2_web_kit::{
    WKWebExtension, WKWebExtensionAction, WKWebExtensionContext, WKWebExtensionContextPermissionStatus,
    WKWebExtensionController, WKWebExtensionControllerConfiguration, WKWebExtensionControllerDelegate,
    WKWebExtensionMatchPattern, WKWebExtensionTab, WKWebExtensionTabChangedProperties, WKWebExtensionTabConfiguration,
    WKWebExtensionWindow, WKWebExtensionWindowConfiguration, WKWebExtensionWindowState, WKWebExtensionWindowType,
    WKWebView, WKWebViewConfiguration,
};
use sha2::{Digest, Sha256};
use titanfox_ipc::{EngineMsg, Rect, TabId};

use super::{Emit, Shared, later, now};

/// Fin de l'agent utilisateur des pages des extensions : celui de Safari.
/// Les extensions qui savent fonctionner dans Safari (Bitwarden…) prennent
/// alors le chemin prévu pour WebKit (presse-papiers par message natif, pas
/// d'API `offscreen`).
const EXTENSION_USER_AGENT: &str = "Version/18.4 Safari/605.1.15";

/// Schéma des adresses des extensions.
const SCHEME: &str = "chrome-extension";

/// Les classes de WebKit pour les extensions existent-elles (macOS 15.4) ?
pub(super) fn available() -> bool {
    [c"WKWebExtensionController", c"WKWebExtensionContext", c"WKWebExtension", c"WKWebExtensionMatchPattern"]
        .into_iter()
        .all(|name| AnyClass::get(name).is_some())
}

// --- Onglets et fenêtre d'un moteur, vus des extensions -----------------------------

/// Onglets et fenêtre d'un moteur pour les extensions (dans [`Shared`]).
#[derive(Default)]
pub(super) struct Tabs {
    window: Option<Retained<ExtWindow>>,
    /// Onglets dans l'ordre d'ouverture (le shell ne dit pas l'ordre de sa barre).
    order: Vec<TabId>,
    tabs: HashMap<TabId, Retained<ExtTab>>,
    active: Option<TabId>,
    /// Zone des pages (pixels physiques) : place du popup.
    bounds: Rect,
}

impl Tabs {
    pub(super) fn set_bounds(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    pub(super) fn tab(&self, id: TabId) -> Option<Retained<ExtTab>> {
        self.tabs.get(&id).cloned()
    }

    pub(super) fn active_id(&self) -> Option<TabId> {
        self.active
    }

    fn active_tab(&self) -> Option<Retained<ExtTab>> {
        self.active.and_then(|id| self.tab(id))
    }
}

pub(super) struct TabIvars {
    shared: Weak<Shared>,
    id: TabId,
    webview: Retained<WKWebView>,
}

define_class!(
    /// Onglet de TitanFox présenté aux extensions.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TabIvars]
    pub(super) struct ExtTab;

    unsafe impl NSObjectProtocol for ExtTab {}

    unsafe impl WKWebExtensionTab for ExtTab {
        #[unsafe(method_id(windowForWebExtensionContext:))]
        fn window_for_context(
            &self,
            _context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            self.window().map(|window| ExtWindow::protocol(&window))
        }

        #[unsafe(method(indexInWindowForWebExtensionContext:))]
        fn index_for_context(&self, _context: &WKWebExtensionContext) -> usize {
            let id = self.ivars().id;
            self.ivars()
                .shared
                .upgrade()
                .and_then(|shared| shared.ext.try_borrow().ok()?.order.iter().position(|tab| *tab == id))
                // NSNotFound
                .unwrap_or(isize::MAX as usize)
        }

        #[unsafe(method_id(webViewForWebExtensionContext:))]
        fn web_view_for_context(&self, _context: &WKWebExtensionContext) -> Option<Retained<WKWebView>> {
            Some(self.ivars().webview.clone())
        }

        #[unsafe(method(closeForWebExtensionContext:completionHandler:))]
        fn close_for_context(&self, _context: &WKWebExtensionContext, handler: &Block<dyn Fn(*mut NSError)>) {
            if let Some(shared) = self.ivars().shared.upgrade() {
                let id = self.ivars().id;
                later(shared.key, move |state| state.close_page(id));
            }
            handler.call((std::ptr::null_mut(),));
        }
    }
);

impl ExtTab {
    fn window(&self) -> Option<Retained<ExtWindow>> {
        let shared = self.ivars().shared.upgrade()?;
        shared.ext.try_borrow().ok()?.window.clone()
    }

    pub(super) fn new(shared: Weak<Shared>, id: TabId, webview: Retained<WKWebView>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(TabIvars { shared, id, webview });
        // SAFETY: `init` de NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn protocol(this: &Retained<Self>) -> Retained<ProtocolObject<dyn WKWebExtensionTab>> {
        ProtocolObject::from_retained(this.clone())
    }
}

pub(super) struct WindowIvars {
    shared: Weak<Shared>,
    /// Vue de GPUI (fenêtre de TitanFox).
    view: Retained<NSView>,
}

define_class!(
    /// Fenêtre de TitanFox présentée aux extensions.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = WindowIvars]
    pub(super) struct ExtWindow;

    unsafe impl NSObjectProtocol for ExtWindow {}

    unsafe impl WKWebExtensionWindow for ExtWindow {
        #[unsafe(method_id(tabsForWebExtensionContext:))]
        fn tabs_for_context(&self, _context: &WKWebExtensionContext) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionTab>>> {
            let tabs: Vec<Retained<ProtocolObject<dyn WKWebExtensionTab>>> = self
                .ivars()
                .shared
                .upgrade()
                .and_then(|shared| {
                    let ext = shared.ext.try_borrow().ok()?;
                    Some(ext.order.iter().filter_map(|id| ext.tab(*id)).map(|tab| ExtTab::protocol(&tab)).collect())
                })
                .unwrap_or_default();
            NSArray::from_retained_slice(&tabs)
        }

        #[unsafe(method_id(activeTabForWebExtensionContext:))]
        fn active_tab_for_context(
            &self,
            _context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionTab>>> {
            self.active_tab().map(|tab| ExtTab::protocol(&tab))
        }

        #[unsafe(method(windowTypeForWebExtensionContext:))]
        fn window_type_for_context(&self, _context: &WKWebExtensionContext) -> WKWebExtensionWindowType {
            WKWebExtensionWindowType::Normal
        }

        #[unsafe(method(windowStateForWebExtensionContext:))]
        fn window_state_for_context(&self, _context: &WKWebExtensionContext) -> WKWebExtensionWindowState {
            WKWebExtensionWindowState::Normal
        }

        #[unsafe(method(isPrivateForWebExtensionContext:))]
        fn is_private_for_context(&self, _context: &WKWebExtensionContext) -> bool {
            // Pas d'extensions dans les fenêtres privées.
            false
        }

        #[unsafe(method(frameForWebExtensionContext:))]
        fn frame_for_context(&self, _context: &WKWebExtensionContext) -> NSRect {
            self.ivars().view.window().map_or(NSRect::ZERO, |window| window.frame())
        }

        #[unsafe(method(screenFrameForWebExtensionContext:))]
        fn screen_frame_for_context(&self, _context: &WKWebExtensionContext) -> NSRect {
            self.ivars().view.window().and_then(|window| window.screen()).map_or(NSRect::ZERO, |screen| screen.frame())
        }

        #[unsafe(method(focusForWebExtensionContext:completionHandler:))]
        fn focus_for_context(&self, _context: &WKWebExtensionContext, handler: &Block<dyn Fn(*mut NSError)>) {
            if let Some(window) = self.ivars().view.window() {
                window.makeKeyAndOrderFront(None);
            }
            handler.call((std::ptr::null_mut(),));
        }
    }
);

impl ExtWindow {
    fn active_tab(&self) -> Option<Retained<ExtTab>> {
        let shared = self.ivars().shared.upgrade()?;
        shared.ext.try_borrow().ok()?.active_tab()
    }

    pub(super) fn new(shared: Weak<Shared>, view: Retained<NSView>, mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(WindowIvars { shared, view });
        // SAFETY: `init` de NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn protocol(this: &Retained<Self>) -> Retained<ProtocolObject<dyn WKWebExtensionWindow>> {
        ProtocolObject::from_retained(this.clone())
    }
}

// --- Contrôleur commun ---------------------------------------------------------------

/// Extension chargée.
struct Loaded {
    context: Retained<WKWebExtensionContext>,
    /// Identifiant d'exécution (hôte de ses pages).
    id: String,
    version: String,
}

/// Moteur (fenêtre) qui utilise les extensions.
struct Engine {
    key: u64,
    emit: Emit,
    window: Retained<ExtWindow>,
}

struct Host {
    controller: Retained<WKWebExtensionController>,
    _delegate: Retained<Delegate>,
    /// Extensions chargées, par dossier.
    loaded: HashMap<String, Loaded>,
    /// Dossiers en cours de lecture.
    pending: HashSet<String>,
    engines: Vec<Engine>,
    /// Moteur dont la fenêtre a le focus (dernier onglet activé).
    focused: Option<u64>,
    /// Popup demandé par le shell : moteur et position du bouton.
    popup_request: Option<(u64, i32)>,
    /// Action dont le popup est affiché.
    shown: Option<Retained<WKWebExtensionAction>>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

/// Contrôleur commun (sans emprunter l'hôte pendant l'appel à WebKit, qui
/// peut rappeler le délégué tout de suite).
fn controller() -> Option<Retained<WKWebExtensionController>> {
    HOST.with(|host| host.try_borrow().ok()?.as_ref().map(|host| host.controller.clone()))
}

/// Crée le contrôleur au premier moteur qui en a besoin.
fn ensure_host(profile_dir: &Path, mtm: MainThreadMarker) -> bool {
    if HOST.with(|host| host.borrow().is_some()) {
        return true;
    }
    // Données des extensions propres au profil (identifiant tiré de son dossier).
    let hash = Sha256::digest(profile_dir.to_string_lossy().as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    // UUID version 4, variante RFC 4122.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    // SAFETY: objets WebKit sur le fil principal (classes vérifiées par `available`).
    let (controller, delegate) = unsafe {
        // Avant toute extension : WebKit sert alors ce schéma lui-même.
        WKWebExtensionMatchPattern::registerCustomURLScheme(&NSString::from_str(SCHEME), mtm);
        let configuration = WKWebExtensionControllerConfiguration::configurationWithIdentifier(&NSUUID::from_bytes(bytes), mtm);
        let web = configuration.webViewConfiguration();
        web.setApplicationNameForUserAgent(Some(&NSString::from_str(EXTENSION_USER_AGENT)));
        configuration.setWebViewConfiguration(Some(&web));
        configuration.setDefaultWebsiteDataStore(Some(&super::profile_store(mtm)));
        let controller =
            WKWebExtensionController::initWithConfiguration(WKWebExtensionController::alloc(mtm), &configuration);
        let delegate = Delegate::new(mtm);
        controller.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        (controller, delegate)
    };
    HOST.with(|host| {
        *host.borrow_mut() = Some(Host {
            controller,
            _delegate: delegate,
            loaded: HashMap::new(),
            pending: HashSet::new(),
            engines: Vec::new(),
            focused: None,
            popup_request: None,
            shown: None,
        })
    });
    true
}

/// Un moteur (fenêtre) utilise les extensions : il reçoit celles déjà
/// chargées, les autres sont lues, et le contrôleur apprend sa fenêtre.
pub(super) fn register(key: u64, emit: Emit, window: Retained<ExtWindow>, profile_dir: &Path) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if !ensure_host(profile_dir, mtm) {
        return;
    }
    let loaded: Vec<(String, String)> = HOST.with(|host| {
        let mut host = host.borrow_mut();
        let Some(host) = host.as_mut() else { return Vec::new() };
        host.engines.push(Engine { key, emit: emit.clone(), window: window.clone() });
        host.focused = Some(key);
        host.loaded.iter().map(|(folder, loaded)| (folder.clone(), loaded.id.clone())).collect()
    });
    for (folder, runtime_id) in loaded {
        emit(EngineMsg::ExtensionLoaded { folder, runtime_id });
    }
    if let Some(controller) = controller() {
        let window = ExtWindow::protocol(&window);
        // SAFETY: contrôleur et fenêtre vivants, sur le fil principal.
        unsafe {
            controller.didOpenWindow(&window);
            controller.didFocusWindow(Some(&window));
        }
    }
    sync(profile_dir, mtm);
}

/// Le moteur s'arrête : ses onglets puis sa fenêtre disparaissent pour les extensions.
pub(super) fn unregister(key: u64, tabs: &[Retained<ExtTab>]) {
    let window = HOST.with(|host| {
        let mut host = host.try_borrow_mut().ok()?;
        let host = host.as_mut()?;
        let position = host.engines.iter().position(|engine| engine.key == key)?;
        if host.focused == Some(key) {
            host.focused = host.engines.iter().rev().find(|engine| engine.key != key).map(|engine| engine.key);
        }
        if host.popup_request.is_some_and(|(engine, _)| engine == key) {
            host.popup_request = None;
        }
        Some(host.engines.remove(position).window)
    });
    let (Some(window), Some(controller)) = (window, controller()) else { return };
    // SAFETY: contrôleur et objets vivants, sur le fil principal.
    unsafe {
        for tab in tabs {
            controller.didCloseTab_windowIsClosing(&ExtTab::protocol(tab), true);
        }
        controller.didCloseWindow(&ExtWindow::protocol(&window));
    }
}

/// Charge les extensions activées du profil qui ne le sont pas encore (et
/// recharge celles dont la version a changé) ; retire les autres.
fn sync(profile_dir: &Path, mtm: MainThreadMarker) {
    let installed: Vec<(String, PathBuf, String)> = crate::extensions::list(profile_dir)
        .into_iter()
        .filter(|info| info.enabled)
        .map(|info| (info.id, info.path, info.version))
        .collect();
    let mut stale = Vec::new();
    let mut to_load = Vec::new();
    HOST.with(|host| {
        let mut host = host.borrow_mut();
        let Some(host) = host.as_mut() else { return };
        let keep: HashSet<&str> = installed.iter().map(|(folder, ..)| folder.as_str()).collect();
        let removed: Vec<String> = host
            .loaded
            .iter()
            .filter(|(folder, loaded)| {
                !keep.contains(folder.as_str())
                    || installed.iter().any(|(f, _, version)| f == *folder && *version != loaded.version)
            })
            .map(|(folder, _)| folder.clone())
            .collect();
        for folder in removed {
            if let Some(loaded) = host.loaded.remove(&folder) {
                stale.push(loaded.context);
            }
        }
        for (folder, path, version) in &installed {
            if !host.loaded.contains_key(folder) && host.pending.insert(folder.clone()) {
                to_load.push((folder.clone(), path.clone(), version.clone()));
            }
        }
    });
    if let Some(controller) = controller() {
        for context in stale {
            // SAFETY: contexte chargé par ce contrôleur, sur le fil principal.
            if let Err(error) = unsafe { controller.unloadExtensionContext_error(&context) } {
                log::warn!("extension non déchargée : {}", error.localizedDescription());
            }
        }
    }
    for (folder, path, version) in to_load {
        read(folder, path, version, mtm);
    }
}

/// Lit le dossier d'une extension (WebKit lit son manifeste hors du fil principal).
fn read(folder: String, path: PathBuf, version: String, mtm: MainThreadMarker) {
    if let Err(error) = crate::extensions::prepare_for_webkit(&path) {
        log::warn!("extension {folder} : complément pour WebKit non ajouté : {error:#}");
    }
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&path.to_string_lossy()), true);
    let pending = std::cell::Cell::new(Some((folder, version)));
    let done = RcBlock::new(move |extension: *mut WKWebExtension, error: *mut NSError| {
        let Some((folder, version)) = pending.take() else { return };
        // SAFETY: objets passés par WebKit (ou nuls), retenus ici.
        let extension = unsafe { Retained::retain(extension) };
        let reason = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
        let job = move || match extension {
            Some(extension) => load(folder, version, extension),
            None => {
                log::warn!("extension {folder} illisible par WebKit : {}", reason.unwrap_or_default());
                HOST.with(|host| {
                    if let Some(host) = host.borrow_mut().as_mut() {
                        host.pending.remove(&folder);
                    }
                });
            },
        };
        if MainThreadMarker::new().is_some() {
            job();
        } else {
            // Rappel hors du fil principal (non documenté) : l'objet y est renvoyé.
            let job = AssertSend(job);
            DispatchQueue::main().exec_async(move || job.run());
        }
    });
    // SAFETY: adresse de fichier valide ; classes vérifiées par `available`.
    unsafe { WKWebExtension::extensionWithResourceBaseURL_completionHandler(&url, &done, mtm) };
}

/// Travail renvoyé sur le fil principal avec des objets qui n'y sont utilisés que là.
struct AssertSend<T>(T);
// SAFETY: le contenu n'est utilisé que sur le fil principal, où il est envoyé.
unsafe impl<T> Send for AssertSend<T> {}

impl<T: FnOnce()> AssertSend<T> {
    fn run(self) {
        (self.0)()
    }
}

impl<T> AssertSend<T> {
    fn with(self, job: impl FnOnce(T)) {
        job(self.0)
    }
}

/// Extension lue : contexte d'identifiant stable, permissions du manifeste
/// accordées, chargement, puis annonce aux fenêtres.
fn load(folder: String, version: String, extension: Retained<WKWebExtension>) {
    let id = crate::extensions::runtime_id(&folder);
    // SAFETY: objets WebKit vivants, sur le fil principal.
    let context = unsafe {
        for error in extension.errors().iter() {
            log::info!("extension {folder} : {}", error.localizedDescription());
        }
        let context = WKWebExtensionContext::contextForExtension(&extension);
        context.setUniqueIdentifier(&NSString::from_str(&id));
        if let Some(base) = NSURL::URLWithString(&NSString::from_str(&format!("{SCHEME}://{id}/"))) {
            context.setBaseURL(&base);
        }
        context.setInspectable(true);
        let name = extension.displayName().map(|name| name.to_string()).unwrap_or_else(|| folder.clone());
        context.setInspectionName(Some(&NSString::from_str(&name)));
        // Installée par l'utilisateur : ce que le manifeste demande est accordé,
        // comme Chrome à l'installation (permissions facultatives comprises :
        // elles le seraient sur demande).
        for permission in extension.requestedPermissions().iter().chain(extension.optionalPermissions().iter()) {
            context.setPermissionStatus_forPermission(WKWebExtensionContextPermissionStatus::GrantedExplicitly, &permission);
        }
        let patterns: Vec<Retained<WKWebExtensionMatchPattern>> = extension
            .allRequestedMatchPatterns()
            .iter()
            .chain(extension.optionalPermissionMatchPatterns().iter())
            .collect();
        for pattern in &patterns {
            context.setPermissionStatus_forMatchPattern(WKWebExtensionContextPermissionStatus::GrantedExplicitly, pattern);
        }
        context
    };
    let Some(controller) = controller() else { return };
    // SAFETY: contexte neuf, sur le fil principal.
    let loaded = unsafe { controller.loadExtensionContext_error(&context) };
    let engines: Vec<Emit> = HOST.with(|host| {
        let mut host = host.borrow_mut();
        let Some(host) = host.as_mut() else { return Vec::new() };
        host.pending.remove(&folder);
        match &loaded {
            Ok(()) => {
                host.loaded.insert(folder.clone(), Loaded { context, id: id.clone(), version });
                host.engines.iter().map(|engine| engine.emit.clone()).collect()
            },
            Err(_) => Vec::new(),
        }
    });
    match loaded {
        Ok(()) => {
            log::info!("extension {folder} chargée par WebKit ({id})");
            for emit in engines {
                emit(EngineMsg::ExtensionLoaded { folder: folder.clone(), runtime_id: id.clone() });
            }
        },
        Err(error) => log::warn!("extension {folder} non chargée : {}", error.localizedDescription()),
    }
}

/// Contexte d'une extension chargée, d'après son identifiant d'exécution.
fn context_for_id(id: &str) -> Option<Retained<WKWebExtensionContext>> {
    HOST.with(|host| {
        let host = host.try_borrow().ok()?;
        host.as_ref()?.loaded.values().find(|loaded| loaded.id == id).map(|loaded| loaded.context.clone())
    })
}

/// Configuration d'une nouvelle page quand les extensions sont actives :
/// celle du contexte pour une page d'extension (avec son identifiant), sinon
/// une configuration neuve reliée au contrôleur. `url` : adresse à charger,
/// déjà passée par [`translate`].
pub(super) fn page_configuration(url: &str) -> Option<(Retained<WKWebViewConfiguration>, Option<String>)> {
    let mtm = MainThreadMarker::new()?;
    let controller = controller()?;
    if let Some(id) = crate::extensions::extension_url_id(url)
        && let Some(context) = context_for_id(id)
    {
        // SAFETY: contexte chargé, sur le fil principal.
        let configuration = unsafe { context.webViewConfiguration() }?;
        return Some((configuration, Some(id.to_owned())));
    }
    // SAFETY: objets WebKit neufs, sur le fil principal.
    unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&super::profile_store(mtm));
        configuration.setWebExtensionController(Some(&controller));
        Some((configuration, None))
    }
}

/// Adresse donnée par le shell ; celle d'une page d'extension peut dater
/// d'avant le schéma de Chrome.
pub(super) fn translate(url: &str) -> String {
    crate::extensions::renamed_extension_url(url).unwrap_or_else(|| url.to_owned())
}

/// Identifiant de l'extension dont `url` est une page (chargée), sinon `None`.
pub(super) fn extension_of(url: &str) -> Option<String> {
    let id = crate::extensions::extension_url_id(url)?;
    context_for_id(id).map(|_| id.to_owned())
}

// --- Événements des onglets ------------------------------------------------------------

impl Shared {
    /// Nouvelle page (`webview`) dans l'onglet `id`, présentée aux extensions.
    pub(super) fn ext_open_tab(self: &std::rc::Rc<Self>, id: TabId, webview: Retained<WKWebView>, replaces: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let tab = ExtTab::new(std::rc::Rc::downgrade(self), id, webview, mtm);
        let old = {
            let mut ext = self.ext.borrow_mut();
            if ext.window.is_none() {
                return;
            }
            if !ext.order.contains(&id) {
                ext.order.push(id);
            }
            ext.tabs.insert(id, tab.clone())
        };
        let Some(controller) = controller() else { return };
        // SAFETY: contrôleur et onglets vivants, sur le fil principal.
        unsafe {
            match old.filter(|_| replaces) {
                Some(old) => controller.didReplaceTab_withTab(&ExtTab::protocol(&old), &ExtTab::protocol(&tab)),
                None => controller.didOpenTab(&ExtTab::protocol(&tab)),
            }
        }
    }

    /// Onglet fermé (ou dont la page va être remplacée : `replacing`).
    pub(super) fn ext_close_tab(&self, id: TabId, replacing: bool) {
        if replacing {
            return;
        }
        let tab = {
            let mut ext = self.ext.borrow_mut();
            ext.order.retain(|tab| *tab != id);
            if ext.active == Some(id) {
                ext.active = None;
            }
            ext.tabs.remove(&id)
        };
        if let (Some(tab), Some(controller)) = (tab, controller()) {
            // SAFETY: contrôleur et onglet vivants, sur le fil principal.
            unsafe { controller.didCloseTab_windowIsClosing(&ExtTab::protocol(&tab), false) };
        }
    }

    /// Onglet affiché par le shell : actif pour les extensions, et sa fenêtre a le focus.
    pub(super) fn ext_activate_tab(&self, id: TabId) {
        let (tab, previous, window) = {
            let mut ext = self.ext.borrow_mut();
            let previous = ext.active.replace(id).filter(|previous| *previous != id).and_then(|previous| ext.tab(previous));
            (ext.tab(id), previous, ext.window.clone())
        };
        let Some(window) = window else { return };
        let refocus = HOST.with(|host| {
            let mut host = host.try_borrow_mut().ok()?;
            let host = host.as_mut()?;
            (host.focused != Some(self.key)).then(|| host.focused = Some(self.key))
        });
        let Some(controller) = controller() else { return };
        // SAFETY: contrôleur et objets vivants, sur le fil principal.
        unsafe {
            if refocus.is_some() {
                controller.didFocusWindow(Some(&ExtWindow::protocol(&window)));
            }
            if let Some(tab) = tab {
                let previous = previous.map(|previous| ExtTab::protocol(&previous));
                controller.didActivateTab_previousActiveTab(&ExtTab::protocol(&tab), previous.as_deref());
            }
        }
    }

    /// Adresse, titre ou chargement de l'onglet changés.
    pub(super) fn ext_tab_changed(&self, id: TabId, properties: WKWebExtensionTabChangedProperties) {
        let tab = self.ext.try_borrow().ok().and_then(|ext| ext.tab(id));
        if let (Some(tab), Some(controller)) = (tab, controller()) {
            // SAFETY: contrôleur et onglet vivants, sur le fil principal.
            unsafe { controller.didChangeTabProperties_forTab(properties, &ExtTab::protocol(&tab)) };
        }
    }

    /// Onglets présentés aux extensions (fermeture du moteur).
    pub(super) fn ext_tabs(&self) -> Vec<Retained<ExtTab>> {
        let ext = self.ext.borrow();
        ext.order.iter().filter_map(|id| ext.tab(*id)).collect()
    }

    pub(super) fn ext_set_window(&self, window: Retained<ExtWindow>) {
        self.ext.borrow_mut().window = Some(window);
    }
}

// --- Popup de la barre d'outils -------------------------------------------------------

/// Bouton d'une extension cliqué dans la barre d'outils : son action (popup,
/// ou événement `action.onClicked`) pour l'onglet actif du moteur `key`.
/// `url` : adresse du popup construite par le shell ; `right_x` : bord droit
/// du bouton, en pixels physiques depuis le bord gauche de la zone des pages.
pub(super) fn open_popup(shared: &Shared, url: &str, right_x: i32) {
    let Some(id) = crate::extensions::extension_url_id(url) else { return };
    let Some(context) = context_for_id(id) else {
        log::warn!("popup de l'extension {id} : extension non chargée");
        return;
    };
    // Un seul popup à la fois.
    close_popup();
    HOST.with(|host| {
        if let Some(host) = host.borrow_mut().as_mut() {
            host.popup_request = Some((shared.key, right_x));
        }
    });
    let tab = shared.ext.try_borrow().ok().and_then(|ext| ext.active_tab()).map(|tab| ExtTab::protocol(&tab));
    // SAFETY: contexte chargé, sur le fil principal ; WebKit rappelle le
    // délégué quand le popup est prêt.
    unsafe { context.performActionForTab(tab.as_deref()) };
}

/// Ferme le popup d'extension affiché.
pub(super) fn close_popup() {
    let shown = HOST.with(|host| host.try_borrow_mut().ok()?.as_mut()?.shown.take());
    if let Some(action) = shown {
        // SAFETY: action vivante, sur le fil principal.
        unsafe { action.closePopup() };
    }
}

/// Place du popup sous le bouton (`right_x`, pixels physiques depuis le bord
/// gauche de la zone des pages) : rectangle dans la vue de la fenêtre et
/// bord vers lequel il s'ouvre (vers le bas).
fn anchor(view: &NSView, bounds: Rect, right_x: i32) -> (NSRect, NSRectEdge) {
    let scale = view.window().map_or(2.0, |window| window.backingScaleFactor()).max(1.0);
    // Centre du bouton : 17 points avant le bord droit donné par le shell.
    let x = f64::from(bounds.x + right_x) / scale - 17.0;
    let top = f64::from(bounds.y) / scale;
    if view.isFlipped() {
        (NSRect::new(NSPoint::new(x - 1.0, top - 1.0), NSSize::new(2.0, 1.0)), NSRectEdge::MaxY)
    } else {
        (NSRect::new(NSPoint::new(x - 1.0, view.bounds().size.height - top), NSSize::new(2.0, 1.0)), NSRectEdge::MinY)
    }
}

/// WebKit a préparé le popup d'une action : affiché sous le bouton demandé
/// par le shell, ou, demandé par l'extension elle-même, en haut à droite de
/// la fenêtre active (et le shell en est prévenu).
fn present_popup(action: &WKWebExtensionAction) -> bool {
    let (request, engines) = HOST.with(|host| {
        let Ok(mut host) = host.try_borrow_mut() else { return (None, None) };
        let Some(host) = host.as_mut() else { return (None, None) };
        let request = host.popup_request.take();
        let target = request.map(|(key, _)| key).or(host.focused);
        let engine = target.and_then(|key| host.engines.iter().find(|engine| engine.key == key));
        (request, engine.map(|engine| (engine.key, engine.window.clone(), engine.emit.clone())))
    });
    let Some((_, window, emit)) = engines else { return false };
    let Some(shared) = window.ivars().shared.upgrade() else { return false };
    let bounds = shared.ext.borrow().bounds;
    let right_x = match request {
        Some((_, right_x)) => right_x,
        None => {
            emit(EngineMsg::ExtensionPopupOpened);
            bounds.width as i32 - (8.0 * window.ivars().view.window().map_or(2.0, |w| w.backingScaleFactor())) as i32
        },
    };
    // SAFETY: action et vue vivantes, sur le fil principal.
    let Some(popover) = (unsafe { action.popupPopover() }) else { return false };
    let view = &window.ivars().view;
    let (rect, edge) = anchor(view, bounds, right_x);
    popover.showRelativeToRect_ofView_preferredEdge(rect, view, edge);
    HOST.with(|host| {
        if let Ok(mut host) = host.try_borrow_mut()
            && let Some(host) = host.as_mut()
        {
            host.shown = Some(action.retain());
        }
    });
    true
}

// --- Raccourcis clavier des extensions ------------------------------------------------

/// Touche saisie dans une page avec ⌘ (et éventuellement Maj, Option, Ctrl) :
/// commande d'extension correspondante (`commands` du manifeste), exécutée.
pub(super) fn perform_key_command(key: &str, flags: NSEventModifierFlags) {
    let contexts: Vec<Retained<WKWebExtensionContext>> = HOST.with(|host| {
        host.try_borrow()
            .ok()
            .and_then(|host| host.as_ref().map(|host| host.loaded.values().map(|loaded| loaded.context.clone()).collect()))
            .unwrap_or_default()
    });
    let wanted = NSEventModifierFlags::Command | NSEventModifierFlags::Shift | NSEventModifierFlags::Option | NSEventModifierFlags::Control;
    for context in contexts {
        // SAFETY: contexte chargé, sur le fil principal.
        unsafe {
            for command in context.commands().iter() {
                let matches = command.activationKey().is_some_and(|activation| activation.to_string().eq_ignore_ascii_case(key))
                    && (command.modifierFlags() & wanted) == (flags & wanted);
                if matches {
                    context.performCommand(&command);
                    return;
                }
            }
        }
    }
}

// --- Délégué du contrôleur ----------------------------------------------------------------

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKWebExtensionControllerDelegate for Delegate {
        #[unsafe(method_id(webExtensionController:openWindowsForExtensionContext:))]
        fn open_windows(
            &self,
            _controller: &WKWebExtensionController,
            _context: &WKWebExtensionContext,
        ) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionWindow>>> {
            // Fenêtre active en premier.
            let windows: Vec<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> = HOST.with(|host| {
                let Ok(host) = host.try_borrow() else { return Vec::new() };
                let Some(host) = host.as_ref() else { return Vec::new() };
                let mut engines: Vec<&Engine> = host.engines.iter().collect();
                engines.sort_by_key(|engine| Some(engine.key) != host.focused);
                engines.iter().map(|engine| ExtWindow::protocol(&engine.window)).collect()
            });
            NSArray::from_retained_slice(&windows)
        }

        #[unsafe(method_id(webExtensionController:focusedWindowForExtensionContext:))]
        fn focused_window(
            &self,
            _controller: &WKWebExtensionController,
            _context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            focused_engine().map(|(_, window)| ExtWindow::protocol(&window))
        }

        #[unsafe(method(webExtensionController:openNewTabUsingConfiguration:forExtensionContext:completionHandler:))]
        fn open_new_tab(
            &self,
            _controller: &WKWebExtensionController,
            configuration: &WKWebExtensionTabConfiguration,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(*mut ProtocolObject<dyn WKWebExtensionTab>, *mut NSError)>,
        ) {
            // SAFETY: configuration passée par WebKit, vivante pendant le rappel.
            let (url, active, window) = unsafe {
                (
                    configuration.url().and_then(|url| url.absoluteString()).map(|url| url.to_string()),
                    configuration.shouldBeActive(),
                    configuration.window(),
                )
            };
            let key = window.and_then(|window| engine_of_window(&window)).or_else(|| focused_engine().map(|(key, _)| key));
            let tab = key.and_then(|key| now(key, |state| state.open_extension_tab(url.unwrap_or_default(), !active)).flatten());
            match tab {
                Some(tab) => {
                    let tab = ExtTab::protocol(&tab);
                    handler.call((Retained::as_ptr(&tab).cast_mut(), std::ptr::null_mut()));
                },
                None => handler.call((std::ptr::null_mut(), std::ptr::null_mut())),
            }
        }

        #[unsafe(method(webExtensionController:openNewWindowUsingConfiguration:forExtensionContext:completionHandler:))]
        fn open_new_window(
            &self,
            _controller: &WKWebExtensionController,
            configuration: &WKWebExtensionWindowConfiguration,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(*mut ProtocolObject<dyn WKWebExtensionWindow>, *mut NSError)>,
        ) {
            // TitanFox n'ouvre pas de fenêtre pour une extension : ses pages
            // (fenêtre détachée de Bitwarden…) s'ouvrent en onglets de la
            // fenêtre active, qui est rendue comme « la nouvelle fenêtre ».
            // SAFETY: configuration passée par WebKit, vivante pendant le rappel.
            let urls: Vec<String> = unsafe { configuration.tabURLs() }
                .iter()
                .filter_map(|url| url.absoluteString())
                .map(|url| url.to_string())
                .collect();
            let Some((key, window)) = focused_engine() else {
                handler.call((std::ptr::null_mut(), std::ptr::null_mut()));
                return;
            };
            for url in urls {
                let _ = now(key, |state| state.open_extension_tab(url, false));
            }
            let window = ExtWindow::protocol(&window);
            handler.call((Retained::as_ptr(&window).cast_mut(), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:openOptionsPageForExtensionContext:completionHandler:))]
        fn open_options_page(
            &self,
            _controller: &WKWebExtensionController,
            context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(*mut NSError)>,
        ) {
            // SAFETY: contexte passé par WebKit, vivant pendant le rappel.
            let url = unsafe { context.optionsPageURL() }.and_then(|url| url.absoluteString()).map(|url| url.to_string());
            if let (Some(url), Some((key, _))) = (url, focused_engine()) {
                let _ = now(key, |state| state.open_extension_tab(url, false));
            }
            handler.call((std::ptr::null_mut(),));
        }

        #[unsafe(method(webExtensionController:promptForPermissions:inTab:forExtensionContext:completionHandler:))]
        fn prompt_for_permissions(
            &self,
            _controller: &WKWebExtensionController,
            permissions: &NSSet<NSString>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(NonNull<NSSet<NSString>>, *mut NSDate)>,
        ) {
            // Extension installée par l'utilisateur : tout est accordé, sans échéance.
            handler.call((NonNull::from(permissions), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionToAccessURLs:inTab:forExtensionContext:completionHandler:))]
        fn prompt_for_urls(
            &self,
            _controller: &WKWebExtensionController,
            urls: &NSSet<NSURL>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(NonNull<NSSet<NSURL>>, *mut NSDate)>,
        ) {
            handler.call((NonNull::from(urls), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionMatchPatterns:inTab:forExtensionContext:completionHandler:))]
        fn prompt_for_patterns(
            &self,
            _controller: &WKWebExtensionController,
            patterns: &NSSet<WKWebExtensionMatchPattern>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(NonNull<NSSet<WKWebExtensionMatchPattern>>, *mut NSDate)>,
        ) {
            handler.call((NonNull::from(patterns), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:presentPopupForAction:forExtensionContext:completionHandler:))]
        fn present_popup_for_action(
            &self,
            _controller: &WKWebExtensionController,
            action: &WKWebExtensionAction,
            _context: &WKWebExtensionContext,
            handler: &Block<dyn Fn(*mut NSError)>,
        ) {
            if !present_popup(action) {
                log::warn!("popup d'extension non affiché : pas de fenêtre");
            }
            handler.call((std::ptr::null_mut(),));
        }

        #[unsafe(method(webExtensionController:sendMessage:toApplicationWithIdentifier:forExtensionContext:replyHandler:))]
        fn send_message(
            &self,
            _controller: &WKWebExtensionController,
            message: &AnyObject,
            _application: Option<&NSString>,
            context: &WKWebExtensionContext,
            reply: &Block<dyn Fn(*mut AnyObject, *mut NSError)>,
        ) {
            if is_sleep(message) {
                // Réponse dans dix secondes, pas avant : voir `SLEEP`.
                let reply = AssertSend(reply.copy());
                super::after(SLEEP, move || reply.with(|reply| reply.call((std::ptr::null_mut(), std::ptr::null_mut()))));
                return;
            }
            let answer = native_message(message, context);
            match answer {
                Some(answer) => reply.call((Retained::as_ptr(&answer).cast_mut(), std::ptr::null_mut())),
                None => reply.call((std::ptr::null_mut(), std::ptr::null_mut())),
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: `init` de NSObject.
        unsafe { msg_send![super(this), init] }
    }
}

/// Moteur dont la fenêtre a le focus, et sa fenêtre pour les extensions.
fn focused_engine() -> Option<(u64, Retained<ExtWindow>)> {
    HOST.with(|host| {
        let host = host.try_borrow().ok()?;
        let host = host.as_ref()?;
        let engine = host
            .focused
            .and_then(|key| host.engines.iter().find(|engine| engine.key == key))
            .or_else(|| host.engines.last())?;
        Some((engine.key, engine.window.clone()))
    })
}

/// Moteur d'une fenêtre présentée aux extensions.
fn engine_of_window(window: &ProtocolObject<dyn WKWebExtensionWindow>) -> Option<u64> {
    let pointer = (window as *const ProtocolObject<dyn WKWebExtensionWindow>).cast::<AnyObject>();
    HOST.with(|host| {
        let host = host.try_borrow().ok()?;
        host.as_ref()?
            .engines
            .iter()
            .find(|engine| std::ptr::eq(Retained::as_ptr(&engine.window).cast::<AnyObject>(), pointer))
            .map(|engine| engine.key)
    })
}

/// Durée du message « sleep » de Bitwarden. Dans Safari, il vérifie son délai
/// de verrouillage en boucle, et c'est son application qui donne le rythme :
/// elle attend dix secondes avant de répondre. Une réponse immédiate ferait
/// tourner la boucle sans pause ; l'extension, saturée, ne répond plus à ses
/// propres pages (coffre qui charge sans fin).
const SLEEP: Duration = Duration::from_secs(10);

/// Message « sleep » de Bitwarden ([`SLEEP`]) ?
fn is_sleep(message: &AnyObject) -> bool {
    message
        .downcast_ref::<NSDictionary>()
        .and_then(|message| message.objectForKey(&NSString::from_str("command")))
        .and_then(|command| command.downcast_ref::<NSString>().map(|command| command.to_string() == "sleep"))
        .unwrap_or(false)
}

/// Message « natif » d'une extension (`runtime.sendNativeMessage`). Ceux de
/// Bitwarden pour Safari (son application les traite d'habitude) :
/// presse-papiers, enregistrement d'un fichier (export du coffre), popup.
/// Les autres (biométrie, application de bureau) restent sans réponse.
fn native_message(message: &AnyObject, context: &WKWebExtensionContext) -> Option<Retained<AnyObject>> {
    let dictionary = message.downcast_ref::<NSDictionary>()?;
    let text = |key: &str| -> Option<String> {
        let key = NSString::from_str(key);
        let value = dictionary.objectForKey(&key)?;
        value.downcast_ref::<NSString>().map(|value| value.to_string())
    };
    let command = text("command")?;
    let pasteboard = NSPasteboard::generalPasteboard();
    // SAFETY: constante d'AppKit.
    let string_type = unsafe { NSPasteboardTypeString };
    match command.as_str() {
        "readFromClipboard" => pasteboard.stringForType(string_type).map(Retained::into_super).map(Retained::into_super),
        "copyToClipboard" => {
            let data = text("data").unwrap_or_default();
            pasteboard.clearContents();
            pasteboard.setString_forType(&NSString::from_str(&data), string_type);
            None
        },
        "downloadFile" => {
            if let Some(data) = text("data") {
                save_file(&data);
            }
            None
        },
        "showPopover" => {
            // Popup de l'extension, comme un clic sur son bouton (fenêtre active).
            let tab = focused_engine()
                .and_then(|(_, window)| window.ivars().shared.upgrade())
                .and_then(|shared| shared.ext.try_borrow().ok()?.active_tab())
                .map(|tab| ExtTab::protocol(&tab));
            // SAFETY: contexte chargé, sur le fil principal.
            unsafe { context.performActionForTab(tab.as_deref()) };
            None
        },
        _ => None,
    }
}

/// Fichier envoyé par Bitwarden (`downloadFile` : nom, contenu en texte ou en
/// base64) : enregistré où l'utilisateur le choisit.
fn save_file(json: &str) {
    use base64::Engine as _;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Ok(message) = serde_json::from_str::<serde_json::Value>(json) else { return };
    let name = message.get("fileName").and_then(|v| v.as_str()).unwrap_or("export").to_owned();
    let Some(blob) = message.get("blobData").and_then(|v| v.as_str()) else { return };
    let text = message.get("blobOptions").and_then(|o| o.get("type")).and_then(|v| v.as_str()) == Some("text/plain");
    let bytes = if text {
        blob.as_bytes().to_vec()
    } else {
        match base64::engine::general_purpose::STANDARD.decode(blob) {
            Ok(bytes) => bytes,
            Err(_) => return,
        }
    };
    let panel = NSSavePanel::savePanel(mtm);
    panel.setCanCreateDirectories(true);
    panel.setNameFieldStringValue(&NSString::from_str(&name));
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URL().and_then(|url| url.path()) else { return };
    if let Err(error) = std::fs::write(path.to_string(), bytes) {
        log::warn!("fichier de l'extension non enregistré : {error}");
    }
}
