//! Moteur WebKit (macOS) : les pages s'affichent dans des WKWebView (le moteur
//! de Safari, à jour avec macOS) posées dans la fenêtre de TitanFox, dans le
//! même processus. Il parle la même langue que les autres moteurs
//! (`ShellMsg` reçus, `EngineMsg` envoyés), sans passer par le réseau local.
//!
//! Chaque page est confiée à GPUI (`gpui::NativeView`) : le shell la place
//! dans la zone de contenu comme n'importe quel élément. GPUI la dessine sous
//! son interface (les menus et bulles de TitanFox la recouvrent d'eux-mêmes),
//! lui donne les clics qui lui reviennent et le clavier quand elle a le focus.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSView;
use raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use titanfox_ipc::{
    DarkModeConfig, ENGINE_TAB_ID_BASE, EngineMsg, LoadState, PerformanceConfig, PrivacyConfig, Rect, ShellMsg,
    Shortcut, TabId,
};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder, WebViewExtMacOS, WryWebView};

/// Ce que le moteur rapporte au shell (aussi depuis les rappels de WebKit).
pub type Emit = Arc<dyn Fn(EngineMsg) + Send + Sync>;

/// Raccourcis de TitanFox saisis pendant que la page a le clavier : WebKit
/// les garde, ce script les renvoie au shell (comme le moteur WebView2).
/// Aussi : un clic dans la page ferme les menus de TitanFox.
const PAGE_BRIDGE_JS: &str = r#"(() => {
  if (window.__titanfoxBridge) return;
  window.__titanfoxBridge = true;
  const post = (m) => { try { window.ipc.postMessage(m); } catch (_) {} };
  const plain = { t: 'new_tab', w: 'close_tab', l: 'focus_address_bar', r: 'reload', d: 'toggle_bookmark',
    y: 'show_history', f: 'find', g: 'find_next', p: 'print', '=': 'zoom_in', '+': 'zoom_in', '-': 'zoom_out',
    '0': 'zoom_reset', '[': 'back', ']': 'forward', ',': 'show_settings' };
  const shifted = { t: 'reopen_closed_tab', n: 'new_private_window', b: 'toggle_bookmarks_bar', g: 'find_previous',
    j: 'show_downloads', ']': 'next_tab', '[': 'previous_tab', '}': 'next_tab', '{': 'previous_tab' };
  addEventListener('keydown', (e) => {
    const key = (e.key || '').toLowerCase();
    let name = null;
    if (e.metaKey && e.altKey && key === 'i') name = 'dev_tools';
    else if (e.metaKey && e.shiftKey) name = shifted[key] || null;
    else if (e.metaKey && /^[1-9]$/.test(key)) name = 'select_tab:' + key;
    else if (e.metaKey) name = plain[key] || null;
    else if (e.ctrlKey && key === 'tab') name = e.shiftKey ? 'previous_tab' : 'next_tab';
    if (!name) return;
    e.preventDefault();
    e.stopPropagation();
    post('__tf_shortcut:' + name);
  }, true);
  addEventListener('pointerdown', () => post('__tf_pointerdown'), true);
})();"#;

/// Raccourci renvoyé par la page (voir [`PAGE_BRIDGE_JS`]).
fn shortcut(name: &str) -> Option<Shortcut> {
    if let Some(digit) = name.strip_prefix("select_tab:") {
        return digit.parse().ok().map(Shortcut::SelectTab);
    }
    Some(match name {
        "new_tab" => Shortcut::NewTab,
        "close_tab" => Shortcut::CloseTab,
        "reopen_closed_tab" => Shortcut::ReopenClosedTab,
        "next_tab" => Shortcut::NextTab,
        "previous_tab" => Shortcut::PreviousTab,
        "focus_address_bar" => Shortcut::FocusAddressBar,
        "toggle_bookmark" => Shortcut::ToggleBookmark,
        "show_history" => Shortcut::ShowHistory,
        "show_settings" => Shortcut::ShowSettings,
        "zoom_in" => Shortcut::ZoomIn,
        "zoom_out" => Shortcut::ZoomOut,
        "zoom_reset" => Shortcut::ZoomReset,
        "reload" => Shortcut::Reload,
        "back" => Shortcut::Back,
        "forward" => Shortcut::Forward,
        "find" => Shortcut::Find,
        "find_next" => Shortcut::FindNext,
        "find_previous" => Shortcut::FindPrevious,
        "print" => Shortcut::Print,
        "new_private_window" => Shortcut::NewPrivateWindow,
        "show_downloads" => Shortcut::ShowDownloads,
        "toggle_bookmarks_bar" => Shortcut::ToggleBookmarksBar,
        "dev_tools" => Shortcut::DevTools,
        _ => return None,
    })
}

// --- Conteneur d'attente ------------------------------------------------------

/// Vue masquée où wry crée les pages, avant que le shell ne les confie à GPUI.
struct Parent(Retained<NSView>);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = NonNull::from(&*self.0).cast();
        // SAFETY: la vue vit aussi longtemps que `self`.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(view))) })
    }
}

// --- Moteur ----------------------------------------------------------------------------

struct Page {
    view: WebView,
}

struct State {
    parent: Parent,
    emit: Emit,
    pages: HashMap<TabId, Page>,
    /// Pages créées que le shell n'a pas encore confiées à GPUI.
    new_pages: Vec<TabId>,
    /// Zone des pages (pixels physiques), pour leur taille à la création.
    bounds: Rect,
    next_id: TabId,
    private: bool,
    privacy: PrivacyConfig,
    performance: PerformanceConfig,
    dark: DarkModeConfig,
    /// Agent utilisateur choisi (Chrome par défaut).
    user_agent: titanfox_ipc::UserAgentConfig,
    me: Weak<RefCell<State>>,
}

/// Moteur WebKit d'une fenêtre ; le détruire ferme ses pages.
pub struct WebKitEngine {
    state: Rc<RefCell<State>>,
}

impl WebKitEngine {
    /// `window` : la fenêtre de TitanFox (vue de GPUI).
    pub fn new(window: RawWindowHandle, private: bool, emit: Emit) -> anyhow::Result<Self> {
        let RawWindowHandle::AppKit(handle) = window else { anyhow::bail!("fenêtre macOS attendue") };
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("moteur WebKit hors du fil principal"))?;
        // SAFETY: GPUI donne la vue de sa fenêtre, vivante tant que la fenêtre l'est.
        let gpui_view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        // wry veut une vue parente dans la fenêtre ; les pages n'y restent
        // que le temps que le shell les confie à GPUI.
        let container = NSView::initWithFrame(NSView::alloc(mtm), gpui_view.bounds());
        container.setHidden(true);
        gpui_view.addSubview(&container);
        let state = Rc::new_cyclic(|me| {
            RefCell::new(State {
                parent: Parent(container),
                emit: emit.clone(),
                pages: HashMap::new(),
                new_pages: Vec::new(),
                bounds: Rect { x: 0, y: 0, width: 0, height: 0 },
                next_id: ENGINE_TAB_ID_BASE,
                private,
                privacy: PrivacyConfig::default(),
                performance: PerformanceConfig::default(),
                dark: DarkModeConfig::default(),
                user_agent: titanfox_ipc::UserAgentConfig::default(),
                me: me.clone(),
            })
        });
        let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string();
        emit(EngineMsg::Ready { gpu: format!("WebKit ({version})"), engine: "WebKit (Safari)".into(), native_ui: false });
        Ok(Self { state })
    }

    /// Message du shell.
    pub fn handle(&self, msg: ShellMsg) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            log::warn!("moteur WebKit occupé : message ignoré");
            return;
        };
        state.handle(msg);
    }

    /// Confie à GPUI les pages créées depuis le dernier appel : le shell les
    /// affiche ensuite comme des éléments (`gpui::NativeView`).
    pub fn adopt_pages(&self, window: &mut gpui::Window, cx: &mut gpui::App) -> Vec<(TabId, gpui::NativeView)> {
        let Ok(mut state) = self.state.try_borrow_mut() else { return Vec::new() };
        let ids = std::mem::take(&mut state.new_pages);
        let mut adopted = Vec::new();
        for id in ids {
            let Some(page) = state.pages.get(&id) else { continue };
            let webview = page.view.webview();
            let view: &NSView = &webview;
            // GPUI veut une vue hors de toute hiérarchie.
            view.removeFromSuperview();
            let pointer: NonNull<c_void> = NonNull::from(view).cast();
            // SAFETY: vue AppKit vivante (gardée par wry et retenue par GPUI),
            // sortie de sa vue parente juste au-dessus ; GPUI décide ensuite
            // seul de son cadre, de son affichage et de son ordre.
            match unsafe { gpui::NativeView::new(pointer, window, cx) } {
                Ok(native) => adopted.push((id, native)),
                Err(error) => log::warn!("page WebKit {id} non affichable : {error:#}"),
            }
        }
        adopted
    }
}

impl Drop for WebKitEngine {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.pages.clear();
            state.parent.0.removeFromSuperview();
        }
    }
}

impl State {
    fn handle(&mut self, msg: ShellMsg) {
        match msg {
            ShellMsg::CreateTab { id, url, .. } => self.create(id, &url),
            ShellMsg::CloseTab { id } => {
                self.pages.remove(&id);
                self.new_pages.retain(|page| *page != id);
            },
            // Le shell n'affiche que la page de l'onglet actif : GPUI cache les autres.
            ShellMsg::ActivateTab { .. } => {},
            ShellMsg::Navigate { id, url } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.load_url(&url);
                }
            },
            ShellMsg::GoBack { id } => self.native(id, |wk| unsafe { drop(wk.goBack()) }),
            ShellMsg::GoForward { id } => self.native(id, |wk| unsafe { drop(wk.goForward()) }),
            ShellMsg::Reload { id } => self.native(id, |wk| unsafe { drop(wk.reload()) }),
            // GPUI place et montre les pages (élément de la zone de contenu) ;
            // la taille ne sert qu'à créer les suivantes aux bonnes dimensions.
            ShellMsg::SetBounds { rect, .. } => self.bounds = rect,
            ShellMsg::SetZoom { id, zoom } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.zoom(f64::from(zoom));
                }
            },
            // Le clavier suit le focus de GPUI, que le shell donne à la page
            // (`Browser::focus_content`) : la page ne le prend pas d'elle-même.
            ShellMsg::FocusContent => {},
            ShellMsg::PickElement { id } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.evaluate_script("window.__tfPickElement && window.__tfPickElement()");
                }
            },
            ShellMsg::EvalJs { id, request, script } => {
                let emit = self.emit.clone();
                let started = self.pages.get(&id).map(|page| {
                    page.view.evaluate_script_with_callback(&script, move |result| {
                        emit(EngineMsg::EvalResult { request, result: Ok(result) });
                    })
                });
                if !matches!(started, Some(Ok(()))) {
                    (self.emit)(EngineMsg::EvalResult { request, result: Err(format!("onglet {id} absent du moteur")) });
                }
            },
            // GPUI dessine son interface par-dessus les pages : rien à découper.
            ShellMsg::SetOcclusion { .. } => {},
            ShellMsg::SetPrivacy(privacy) => {
                self.privacy = privacy;
                self.update_scripts();
            },
            ShellMsg::SetUserAgent(config) => {
                self.user_agent = config;
                let agent = self.user_agent_string().map(|agent| objc2_foundation::NSString::from_str(&agent));
                for page in self.pages.values() {
                    let webview = page.view.webview();
                    // SAFETY: WKWebView vivante, sur le fil principal ; pris en
                    // compte à la prochaine navigation.
                    unsafe { webview.setCustomUserAgent(agent.as_deref()) };
                }
            },
            ShellMsg::SetPerformance(performance) => {
                self.performance = performance;
                self.update_scripts();
            },
            ShellMsg::SetDarkMode(dark) => {
                self.dark = dark;
                self.update_scripts();
            },
            ShellMsg::Print { id } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.print();
                }
            },
            ShellMsg::Shutdown => {
                self.pages.clear();
                self.new_pages.clear();
            },
            // Pas encore pris en charge par WebKit (bloqueur, extensions, panneaux…).
            _ => {},
        }
    }

    /// Appel sur la WKWebView d'un onglet.
    fn native(&self, id: TabId, call: impl FnOnce(&WryWebView)) {
        if let Some(page) = self.pages.get(&id) {
            call(&page.view.webview());
        }
    }

    /// Agent utilisateur à annoncer ; `None` : celui de WebKit (Safari).
    fn user_agent_string(&self) -> Option<String> {
        use titanfox_pages::user_agent::{self, UaPlatform};
        user_agent::compose(&self.user_agent, "", UaPlatform::Mac, user_agent::today()).map(|agent| agent.string)
    }

    fn page_script(&self) -> String {
        format!(
            "{}\n{PAGE_BRIDGE_JS}",
            titanfox_pages::scripts::build_document_script(&self.privacy, &self.performance, &self.dark)
        )
    }

    /// Réglages des pages changés : appliqués tout de suite aux pages ouvertes.
    fn update_scripts(&self) {
        let script = titanfox_pages::scripts::build_live_update_script(&self.privacy, &self.performance, &self.dark);
        for page in self.pages.values() {
            let _ = page.view.evaluate_script(&script);
        }
    }

    fn create(&mut self, id: TabId, url: &str) {
        if self.pages.contains_key(&id) {
            return;
        }
        let emit = self.emit.clone();
        let native: Rc<OnceCell<Retained<WryWebView>>> = Rc::new(OnceCell::new());
        let (load_emit, load_native) = (emit.clone(), native.clone());
        let title_emit = emit.clone();
        let ipc_emit = emit.clone();
        let download_emit = emit.clone();
        let me = self.me.clone();
        let user_agent = self.user_agent_string();
        let mut builder = WebViewBuilder::new();
        if let Some(agent) = &user_agent {
            builder = builder.with_user_agent(agent);
        }
        let built = builder
            .with_url(url)
            .with_bounds(self.wry_bounds())
            // Visible dans son conteneur ; c'est GPUI qui la montre ou la cache.
            .with_visible(true)
            // Le clavier suit le focus de GPUI : la page ne le prend pas seule.
            .with_focused(false)
            .with_incognito(self.private)
            .with_back_forward_navigation_gestures(true)
            .with_initialization_script(self.page_script())
            .with_on_page_load_handler(move |event, url| {
                let state = match event {
                    PageLoadEvent::Started => LoadState::Started,
                    PageLoadEvent::Finished => LoadState::Complete,
                };
                load_emit(EngineMsg::UrlChanged { id, url });
                load_emit(EngineMsg::LoadStateChanged { id, state });
                if let Some(wk) = load_native.get() {
                    let (back, forward) = unsafe { (wk.canGoBack(), wk.canGoForward()) };
                    load_emit(EngineMsg::HistoryChanged { id, can_go_back: back, can_go_forward: forward });
                    if let Some(title) = unsafe { wk.title() } {
                        let title = title.to_string();
                        load_emit(EngineMsg::TitleChanged { id, title: (!title.is_empty()).then_some(title) });
                    }
                }
            })
            .with_document_title_changed_handler(move |title| {
                title_emit(EngineMsg::TitleChanged { id, title: (!title.is_empty()).then_some(title) });
            })
            .with_ipc_handler(move |request| on_page_message(&ipc_emit, id, request.body()))
            .with_new_window_req_handler(move |url, _features| {
                // Nouvelle fenêtre demandée par la page : un onglet, comme ailleurs dans TitanFox.
                if let Some(state) = me.upgrade()
                    && let Ok(mut state) = state.try_borrow_mut()
                {
                    let child = state.next_id;
                    state.next_id += 1;
                    state.create(child, &url);
                    (state.emit)(EngineMsg::TabOpened { id: child, opener: id, background: false });
                    (state.emit)(EngineMsg::UrlChanged { id: child, url });
                }
                NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, _path| {
                // Le gestionnaire de téléchargements de TitanFox s'en charge.
                download_emit(EngineMsg::Download {
                    id,
                    url,
                    referrer: None,
                    cookies: None,
                    user_agent: None,
                    filename: None,
                    size: None,
                });
                false
            })
            .build_as_child(&self.parent);
        match built {
            Ok(view) => {
                let _ = native.set(view.webview());
                self.pages.insert(id, Page { view });
                self.new_pages.push(id);
            },
            Err(error) => (self.emit)(EngineMsg::Crashed { id, reason: format!("WebKit : {error}") }),
        }
    }

    fn wry_bounds(&self) -> wry::Rect {
        wry::Rect {
            position: PhysicalPosition::new(self.bounds.x, self.bounds.y).into(),
            size: PhysicalSize::new(self.bounds.width.max(1), self.bounds.height.max(1)).into(),
        }
    }
}

/// Message du script de la page (`window.ipc.postMessage`).
fn on_page_message(emit: &Emit, id: TabId, body: &str) {
    if let Some(name) = body.strip_prefix("__tf_shortcut:") {
        if let Some(shortcut) = shortcut(name) {
            emit(EngineMsg::Shortcut { shortcut });
        }
    } else if body == "__tf_pointerdown" {
        emit(EngineMsg::ContentPointerDown);
    } else if let Some(selector) = body.strip_prefix("__tf_pick:") {
        emit(EngineMsg::ElementPicked { id, selector: selector.to_owned() });
    } else if let Some(hex) = body.strip_prefix("__tf_theme_color:") {
        let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()).flatten();
        emit(EngineMsg::ThemeColor { id, color });
    } else if let Some(hex) = body.strip_prefix("__tf_pwa_color:") {
        let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()).flatten();
        emit(EngineMsg::PwaThemeColor { id, color });
    } else if let Some(rest) = body.strip_prefix("__tf_dark_report:") {
        let mut parts = rest.split('|');
        if let (Some(host), Some(dark), Some(applied), Some(anti_flash)) = (parts.next(), parts.next(), parts.next(), parts.next()) {
            emit(EngineMsg::DarkModeReport {
                id,
                host: host.to_owned(),
                page_is_dark: dark == "1",
                applied: applied == "1",
                anti_flash_triggered: anti_flash == "1",
            });
        }
    }
}
