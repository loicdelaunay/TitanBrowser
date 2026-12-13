//! Moteur WebKit (macOS) : les pages s'affichent dans des WKWebView (le moteur
//! de Safari, à jour avec macOS) posées dans la fenêtre de TitanFox, dans le
//! même processus. Il parle la même langue que les autres moteurs
//! (`ShellMsg` reçus, `EngineMsg` envoyés), sans passer par le réseau local.
//!
//! Les pages vivent dans un conteneur posé sur la vue de GPUI : là où un menu,
//! une suggestion ou une bulle de TitanFox recouvre la page (« occlusion »),
//! le conteneur est découpé (masque) et laisse passer les clics vers GPUI,
//! comme les régions de fenêtre du moteur WebView2 sous Windows.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::NSPoint;
use objc2_quartz_core::{CAShapeLayer, kCAFillRuleEvenOdd};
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

// --- Conteneur des pages -------------------------------------------------------

/// Zones recouvertes par l'interface de TitanFox, en points, origine en haut à gauche.
#[derive(Default)]
struct ContainerIvars {
    holes: RefCell<Vec<CGRect>>,
}

define_class!(
    /// Vue qui porte les pages : transparente aux clics dans les zones
    /// recouvertes par l'interface (menus, suggestions, bulles).
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "TitanFoxPageContainer"]
    #[ivars = ContainerIvars]
    struct PageContainer;

    impl PageContainer {
        /// Repère en haut à gauche, comme celui du shell.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            // `point` est dans le repère de la vue parente.
            let superview = unsafe { self.superview() };
            let local = self.convertPoint_fromView(point, superview.as_deref());
            let inside_hole = self.ivars().holes.borrow().iter().any(|r| {
                local.x >= r.origin.x
                    && local.x < r.origin.x + r.size.width
                    && local.y >= r.origin.y
                    && local.y < r.origin.y + r.size.height
            });
            if inside_hole {
                // Le clic va à la vue de GPUI, en dessous.
                return std::ptr::null_mut();
            }
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            // Le conteneur lui-même ne prend aucun clic : seulement ses pages.
            let me: *const NSView = &**self;
            if std::ptr::eq(hit, me) { std::ptr::null_mut() } else { hit }
        }
    }
);

impl PageContainer {
    fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ContainerIvars::default());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// Découpe le conteneur là où l'interface recouvre les pages (`holes` en points).
    fn set_holes(&self, holes: Vec<CGRect>) {
        self.setWantsLayer(true);
        let Some(layer) = self.layer() else { return };
        if holes.is_empty() {
            unsafe { layer.setMask(None) };
        } else {
            let bounds = layer.bounds();
            let flipped = layer.isGeometryFlipped();
            let path = CGMutablePath::new();
            unsafe {
                CGMutablePath::add_rect(Some(&path), std::ptr::null(), bounds);
                for hole in &holes {
                    // Calque non retourné : origine en bas à gauche.
                    let y = if flipped { hole.origin.y } else { bounds.size.height - hole.origin.y - hole.size.height };
                    CGMutablePath::add_rect(Some(&path), std::ptr::null(), CGRect::new(CGPoint::new(hole.origin.x, y), hole.size));
                }
            }
            let mask = CAShapeLayer::new();
            mask.setFrame(bounds);
            mask.setPath(Some(&path));
            mask.setFillRule(unsafe { kCAFillRuleEvenOdd });
            unsafe { layer.setMask(Some(&mask)) };
        }
        *self.ivars().holes.borrow_mut() = holes;
    }
}

/// Le conteneur, vu par wry comme une fenêtre parente.
struct Parent(Retained<PageContainer>);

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
    active: Option<TabId>,
    /// Zone des pages (pixels physiques) et visibilité demandée par le shell.
    bounds: Rect,
    visible: bool,
    scale: f64,
    next_id: TabId,
    private: bool,
    privacy: PrivacyConfig,
    performance: PerformanceConfig,
    dark: DarkModeConfig,
    me: Weak<RefCell<State>>,
}

/// Moteur WebKit d'une fenêtre ; le détruire ferme ses pages.
pub struct WebKitEngine {
    state: Rc<RefCell<State>>,
}

impl WebKitEngine {
    /// `window` : la fenêtre de TitanFox (vue de GPUI) ; `scale` : son facteur d'échelle.
    pub fn new(window: RawWindowHandle, scale: f64, private: bool, emit: Emit) -> anyhow::Result<Self> {
        let RawWindowHandle::AppKit(handle) = window else { anyhow::bail!("fenêtre macOS attendue") };
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("moteur WebKit hors du fil principal"))?;
        // SAFETY: GPUI donne la vue de sa fenêtre, vivante tant que la fenêtre l'est.
        let gpui_view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let container = PageContainer::new(mtm, gpui_view.bounds());
        container.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        gpui_view.addSubview(&container);
        let state = Rc::new_cyclic(|me| {
            RefCell::new(State {
                parent: Parent(container),
                emit: emit.clone(),
                pages: HashMap::new(),
                active: None,
                bounds: Rect { x: 0, y: 0, width: 0, height: 0 },
                visible: false,
                scale: scale.max(1.0),
                next_id: ENGINE_TAB_ID_BASE,
                private,
                privacy: PrivacyConfig::default(),
                performance: PerformanceConfig::default(),
                dark: DarkModeConfig::default(),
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
            ShellMsg::CreateTab { id, url, background } => {
                self.create(id, &url);
                if !background {
                    self.activate(id);
                }
            },
            ShellMsg::CloseTab { id } => {
                self.pages.remove(&id);
                if self.active == Some(id) {
                    self.active = None;
                }
            },
            ShellMsg::ActivateTab { id } => self.activate(id),
            ShellMsg::Navigate { id, url } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.load_url(&url);
                }
            },
            ShellMsg::GoBack { id } => self.native(id, |wk| unsafe { drop(wk.goBack()) }),
            ShellMsg::GoForward { id } => self.native(id, |wk| unsafe { drop(wk.goForward()) }),
            ShellMsg::Reload { id } => self.native(id, |wk| unsafe { drop(wk.reload()) }),
            ShellMsg::SetBounds { rect, visible } => {
                self.bounds = rect;
                self.visible = visible;
                self.layout();
            },
            ShellMsg::SetZoom { id, zoom } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.zoom(f64::from(zoom));
                }
            },
            ShellMsg::FocusContent => {
                if let Some(page) = self.active.and_then(|id| self.pages.get(&id)) {
                    let _ = page.view.focus();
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
            ShellMsg::SetOcclusion { rects } => self.set_occlusion(&rects),
            ShellMsg::SetPrivacy(privacy) => {
                self.privacy = privacy;
                self.update_scripts();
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
            ShellMsg::Shutdown => self.pages.clear(),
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
        let built = WebViewBuilder::new()
            .with_url(url)
            .with_bounds(self.wry_bounds())
            .with_visible(false)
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
                    state.activate(child);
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
            },
            Err(error) => (self.emit)(EngineMsg::Crashed { id, reason: format!("WebKit : {error}") }),
        }
    }

    fn activate(&mut self, id: TabId) {
        self.active = Some(id);
        self.layout();
    }

    /// Place les pages : seule celle de l'onglet affiché est visible.
    fn layout(&self) {
        let bounds = self.wry_bounds();
        for (id, page) in &self.pages {
            let shown = self.visible && Some(*id) == self.active && self.bounds.width > 0 && self.bounds.height > 0;
            let _ = page.view.set_bounds(bounds);
            let _ = page.view.set_visible(shown);
        }
    }

    fn wry_bounds(&self) -> wry::Rect {
        wry::Rect {
            position: PhysicalPosition::new(self.bounds.x, self.bounds.y).into(),
            size: PhysicalSize::new(self.bounds.width.max(1), self.bounds.height.max(1)).into(),
        }
    }

    /// Zones de l'interface posées sur les pages (pixels physiques).
    fn set_occlusion(&self, rects: &[Rect]) {
        let scale = self.scale;
        let holes = rects
            .iter()
            .map(|r| {
                CGRect::new(
                    CGPoint::new(f64::from(r.x) / scale, f64::from(r.y) / scale),
                    CGSize::new(f64::from(r.width) / scale, f64::from(r.height) / scale),
                )
            })
            .collect();
        self.parent.0.set_holes(holes);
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
