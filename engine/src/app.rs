//! État du moteur : la fenêtre de rendu, Servo et les onglets.

mod controls;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use euclid::Scale;
use servo::{
    ConsoleLogLevel, DevicePoint, EmbedderControl, EmbedderControlId, EventLoopWaker, InputEvent,
    LoadStatus, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent,
    NavigationRequest, Opts, PermissionRequest, Preferences, RenderingContext, Servo, ServoBuilder,
    Theme, UserContentManager, UserScript, WebResourceLoad, WebResourceResponse, WebView,
    WebViewBuilder, WebViewDelegate, WebViewId, WebViewPoint, WheelDelta, WheelEvent, WheelMode,
    WindowRenderingContext,
};
use titanfox_ipc::{ENGINE_TAB_ID_BASE, EngineMsg, LoadState, Rect, ShellMsg, Shortcut, TabId};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

use titanfox_host::blocker::{self as host_blocker, Blocker};
use titanfox_host::config::Config;
use titanfox_host::ipc::Outbox;
use titanfox_host::links::{self, LinkKind};
use titanfox_host::platform;

use self::controls::PendingControl;
use crate::blocker::{self, ListCache};
use crate::scroll::SmoothScroll;
use crate::{UserEvent, compat, input};

/// `GL_RENDERER` : nom du GPU utilisé par le contexte OpenGL.
const GL_RENDERER: u32 = 0x1F01;
/// Hauteur d'une « ligne » de molette, en pixels.
const WHEEL_LINE_PIXELS: f64 = 76.0;
/// Intervalle entre deux étapes du défilement fluide.
const SCROLL_FRAME: Duration = Duration::from_millis(8);

pub struct App {
    config: Option<Config>,
    outbox: Option<Outbox>,
    proxy: EventLoopProxy<UserEvent>,
    engine: Option<Rc<Engine>>,
    /// Messages reçus avant que la fenêtre existe.
    pending: Vec<ShellMsg>,
    error: Option<String>,
}

impl App {
    pub fn new(config: Config, proxy: EventLoopProxy<UserEvent>, outbox: Outbox) -> Self {
        Self {
            config: Some(config),
            outbox: Some(outbox),
            proxy,
            engine: None,
            pending: Vec::new(),
            error: None,
        }
    }

    pub fn into_result(self) -> Result<(), String> {
        self.error.map_or(Ok(()), Err)
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(config), Some(outbox)) = (self.config.take(), self.outbox.take()) else {
            return;
        };
        match Engine::new(event_loop, config, self.proxy.clone(), outbox) {
            Ok(engine) => {
                for msg in self.pending.drain(..) {
                    engine.handle_shell(msg);
                }
                self.engine = Some(engine);
            },
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            },
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Wake => {
                if let Some(engine) = &self.engine {
                    engine.servo.spin_event_loop();
                }
            },
            UserEvent::Shell(ShellMsg::Shutdown) | UserEvent::ShellGone => event_loop.exit(),
            UserEvent::Shell(msg) => match &self.engine {
                Some(engine) => engine.handle_shell(msg),
                None => self.pending.push(msg),
            },
            UserEvent::AdblockReady { engine: filters, rules, generation } => {
                if let Some(engine) = &self.engine {
                    engine.install_filters(*filters, rules, generation);
                }
            },
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(engine) = &self.engine {
            engine.handle_window_event(event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Le défilement fluide avance d'une étape à chaque réveil.
        let animating = self.engine.as_ref().is_some_and(|engine| engine.step_scroll());
        event_loop.set_control_flow(if animating {
            ControlFlow::WaitUntil(Instant::now() + SCROLL_FRAME)
        } else {
            ControlFlow::Wait
        });
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(engine) = self.engine.take() {
            // Le cache en mémoire est écrit dans la base pour le prochain lancement.
            engine.servo.network_manager().store_http_cache_to_disk();
            // Les WebView tiennent une référence vers le moteur (leur
            // délégué) : il faut les lâcher pour que Servo s'arrête.
            engine.tabs.borrow_mut().clear();
        }
    }
}

#[derive(Clone)]
struct Waker(EventLoopProxy<UserEvent>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        let _ = self.0.send_event(UserEvent::Wake);
    }
}

struct Tab {
    webview: WebView,
    /// Requêtes bloquées depuis la dernière navigation.
    blocked: u32,
}

/// Réglages venus du shell.
#[derive(Default)]
struct Options {
    smooth_scrolling: bool,
    /// Onglet dont les requêtes sont signalées (inspecteur ouvert).
    network_capture: Option<TabId>,
}

pub struct Engine {
    window: Window,
    servo: Servo,
    rendering_context: Rc<WindowRenderingContext>,
    outbox: Outbox,
    proxy: EventLoopProxy<UserEvent>,
    database: Option<std::path::PathBuf>,
    tabs: RefCell<HashMap<TabId, Tab>>,
    tab_ids: RefCell<HashMap<WebViewId, TabId>>,
    active: Cell<Option<TabId>>,
    next_tab_id: Cell<TabId>,
    blocker: RefCell<Blocker>,
    visible: Cell<bool>,
    focused: Cell<bool>,
    dark: Cell<bool>,
    modifiers: Cell<ModifiersState>,
    cursor: Cell<PhysicalPosition<f64>>,
    options: RefCell<Options>,
    scroll: RefCell<SmoothScroll>,
    scroll_point: Cell<WebViewPoint>,
    /// Scripts injectés dans toutes les pages (correctifs de compatibilité).
    user_content: Rc<UserContentManager>,
    svg_fix: RefCell<Option<Rc<UserScript>>>,
    keymap: RefCell<titanfox_ipc::shortcuts::Keymap>,
    /// Commande de page en attente d'une réponse du shell (menu, liste…).
    pending_control: RefCell<Option<(EmbedderControlId, PendingControl)>>,
    /// Demandes d'autorisation en attente de la réponse de l'utilisateur.
    permissions: RefCell<HashMap<u64, PermissionRequest>>,
    next_request: Cell<u64>,
    /// Onglets dont le son est coupé (Servo n'a pas d'API : script).
    muted: RefCell<std::collections::HashSet<TabId>>,
}

impl Engine {
    fn new(
        event_loop: &ActiveEventLoop,
        config: Config,
        proxy: EventLoopProxy<UserEvent>,
        outbox: Outbox,
    ) -> Result<Rc<Self>, String> {
        let attributes = Window::default_attributes()
            .with_title("TitanFox — contenu")
            .with_decorations(false)
            .with_visible(false)
            .with_active(false)
            .with_inner_size(PhysicalSize::new(800u32, 600u32));
        // L'identifiant vient du shell, qui garde sa fenêtre ouverte tant que
        // le moteur tourne ; si elle disparaît, la connexion se ferme et le
        // moteur s'arrête.
        let attributes = platform::configure(attributes, config.parent_window);
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| format!("création de la fenêtre de rendu : {e}"))?;
        platform::attach(&window, config.parent_window);

        let rendering_context = {
            let display = event_loop.display_handle().map_err(|e| e.to_string())?;
            let handle = window.window_handle().map_err(|e| e.to_string())?;
            WindowRenderingContext::new(display, handle, window.inner_size())
                .map_err(|e| format!("contexte de rendu OpenGL : {e:?}"))?
        };
        let rendering_context = Rc::new(rendering_context);
        rendering_context
            .make_current()
            .map_err(|e| format!("activation du contexte OpenGL : {e:?}"))?;
        let gpu = rendering_context.gleam_gl_api().get_string(GL_RENDERER);

        // Navigation privée : stockage temporaire, rien dans le profil.
        let opts = if config.private {
            Opts { config_dir: None, temporary_storage: true, ..Opts::default() }
        } else {
            Opts { config_dir: Some(config.profile_dir.join("engine")), ..Opts::default() }
        };
        // Le cache HTTP de Servo est une table SQLite : il vit dans la base
        // de TitanFox, à côté de l'exécutable en mode portable.
        let preferences = Preferences {
            network_http_disk_cache: if config.private {
                String::new()
            } else {
                config.database.as_ref().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default()
            },
            network_http_disk_cache_size: config.cache_size_mb.clamp(10, 4096) * 1024 * 1024,
            // Serveur de débogage distant : les outils de développement de
            // Firefox s'y connectent (about:debugging).
            devtools_server_enabled: config.devtools_port.is_some(),
            devtools_server_listen_address: config
                .devtools_port
                .map(|port| format!("127.0.0.1:{port}"))
                .unwrap_or_default(),
            ..Preferences::default()
        };
        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(preferences)
            .event_loop_waker(Box::new(Waker(proxy.clone())))
            .build();
        servo.setup_logging();
        let user_content = Rc::new(UserContentManager::new(&servo));

        let engine = Rc::new(Self {
            window,
            servo,
            rendering_context,
            outbox,
            proxy,
            database: config.database,
            tabs: RefCell::default(),
            tab_ids: RefCell::default(),
            active: Cell::new(None),
            next_tab_id: Cell::new(ENGINE_TAB_ID_BASE),
            blocker: RefCell::default(),
            visible: Cell::new(false),
            focused: Cell::new(false),
            dark: Cell::new(false),
            modifiers: Cell::default(),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
            options: RefCell::new(Options { smooth_scrolling: true, network_capture: None }),
            scroll: RefCell::default(),
            scroll_point: Cell::new(WebViewPoint::Device(DevicePoint::new(0.0, 0.0))),
            user_content,
            svg_fix: RefCell::default(),
            keymap: RefCell::new(titanfox_ipc::shortcuts::keymap(&Default::default(), cfg!(target_os = "macos"))),
            pending_control: RefCell::default(),
            permissions: RefCell::default(),
            next_request: Cell::new(1),
            muted: RefCell::default(),
        });
        engine.set_svg_fix(true);
        // Clic molette et Ctrl+clic sur un lien : nouvel onglet.
        engine.user_content.add_script(Rc::new(UserScript::new(
            r#"(() => {
  if (window.__titanfoxLinks) return;
  window.__titanfoxLinks = true;
  function findLink(event) {
    const path = event.composedPath ? event.composedPath() : [];
    for (const node of path) {
      if (node && node.tagName === 'A' && typeof node.href === 'string' && node.href) return node;
    }
    let el = event.target;
    while (el && el.nodeType === 1) {
      if (el.tagName === 'A' && typeof el.href === 'string' && el.href) return el;
      el = el.parentElement;
    }
    return null;
  }
  function openLink(event) {
    const link = findLink(event);
    if (!link || !/^https?:/i.test(link.href)) return;
    event.preventDefault();
    event.stopPropagation();
    window.open(link.href, '_blank', 'noopener');
  }
  document.addEventListener('auxclick', (e) => {
    if (e.button === 1 && !e.defaultPrevented) openLink(e);
  }, true);
  document.addEventListener('click', (e) => {
    if (e.button === 0 && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && !e.defaultPrevented) openLink(e);
  }, true);
})();"#
                .to_owned(),
            None,
        )));
        engine.outbox.send(&EngineMsg::Ready { gpu, engine: "Servo 0.9.0".into(), native_ui: false });
        Ok(engine)
    }

    // Les WebView sont des poignées : on en sort une copie de la table avant
    // de l'utiliser, parce que leurs méthodes peuvent rappeler le délégué (ce
    // même objet), qui consulte la table à son tour.
    fn webview(&self, id: TabId) -> Option<WebView> {
        self.tabs.borrow().get(&id).map(|tab| tab.webview.clone())
    }

    fn active_webview(&self) -> Option<WebView> {
        self.active.get().and_then(|id| self.webview(id))
    }

    fn all_webviews(&self) -> Vec<WebView> {
        self.tabs.borrow().values().map(|tab| tab.webview.clone()).collect()
    }

    fn tab_id(&self, webview: &WebView) -> Option<TabId> {
        self.tab_ids.borrow().get(&webview.id()).copied()
    }

    fn theme(&self) -> Theme {
        if self.dark.get() { Theme::Dark } else { Theme::Light }
    }

    fn scale(&self) -> Scale<f32, servo::DeviceIndependentPixel, servo::DevicePixel> {
        Scale::new(self.window.scale_factor() as f32)
    }

    fn insert(&self, id: TabId, webview: WebView) {
        self.tab_ids.borrow_mut().insert(webview.id(), id);
        self.tabs.borrow_mut().insert(id, Tab { webview, blocked: 0 });
    }

    fn remove(&self, id: TabId) {
        let removed = self.tabs.borrow_mut().remove(&id);
        if let Some(tab) = &removed {
            self.tab_ids.borrow_mut().remove(&tab.webview.id());
        }
        if self.active.get() == Some(id) {
            self.active.set(None);
        }
        // La WebView est détruite ici, une fois les tables libérées.
        drop(removed);
    }

    fn activate(&self, id: TabId) {
        let Some(webview) = self.webview(id) else { return };
        let previous = self.active.replace(Some(id));
        if previous != Some(id)
            && let Some(old) = previous.and_then(|old| self.webview(old))
        {
            old.hide();
            old.set_focused(false);
        }
        webview.show();
        webview.set_focused(self.focused.get());
        let size = self.window.inner_size();
        if size.width > 0 && size.height > 0 {
            webview.resize(size);
        }
        self.apply_cursor(webview.cursor());
        self.window.request_redraw();
    }

    fn apply_cursor(&self, cursor: servo::Cursor) {
        match input::cursor_icon(cursor) {
            Some(icon) => {
                self.window.set_cursor_visible(true);
                self.window.set_cursor(icon);
            },
            None => self.window.set_cursor_visible(false),
        }
    }

    /// Servo n'affiche pas les PDF et ne sait pas télécharger : si l'adresse est
    /// un PDF, un torrent ou un fichier téléchargeable, on la confie au shell.
    fn intercept_url(&self, id: TabId, url: String, referrer: Option<String>) -> bool {
        let kind = links::classify(&url);
        if kind == LinkKind::Page {
            return false;
        }
        if kind == LinkKind::Pdf {
            self.outbox.send(&EngineMsg::OpenPdf { id, url });
        } else {
            self.outbox.send(&EngineMsg::Download {
                id,
                url,
                referrer,
                cookies: None,
                user_agent: None,
                filename: None,
                size: None,
                ticket: None,
                engine_only: false,
            });
        }
        true
    }

    fn handle_shell(self: &Rc<Self>, msg: ShellMsg) {
        match msg {
            ShellMsg::CreateTab { id, url, background } => {
                if self.tabs.borrow().contains_key(&id) {
                    return;
                }
                let intercepted = self.intercept_url(id, url.clone(), None);
                let parsed = if intercepted {
                    Url::parse("about:blank")
                } else {
                    Url::parse(&url)
                };
                let Ok(url) = parsed else {
                    eprintln!("titanfox-engine : URL refusée pour l'onglet {id} : {url}");
                    return;
                };
                let webview = WebViewBuilder::new(&self.servo, self.rendering_context.clone())
                    .url(url)
                    .hidpi_scale_factor(self.scale())
                    .user_content_manager(self.user_content.clone())
                    .delegate(self.clone())
                    .build();
                webview.notify_theme_change(self.theme());
                self.insert(id, webview.clone());
                if background {
                    webview.hide();
                } else {
                    self.activate(id);
                }
            },
            ShellMsg::CloseTab { id } => {
                self.remove(id);
                let mut options = self.options.borrow_mut();
                if options.network_capture == Some(id) {
                    options.network_capture = None;
                }
            },
            ShellMsg::ActivateTab { id } => self.activate(id),
            ShellMsg::Navigate { id, url } => {
                let Some(webview) = self.webview(id) else { return };
                if self.intercept_url(id, url.clone(), webview.url().map(String::from)) {
                    return;
                }
                if let Ok(url) = Url::parse(&url) {
                    webview.load(url);
                }
            },
            ShellMsg::GoBack { id } => {
                if let Some(webview) = self.webview(id).filter(WebView::can_go_back) {
                    webview.go_back(1);
                }
            },
            ShellMsg::GoForward { id } => {
                if let Some(webview) = self.webview(id).filter(WebView::can_go_forward) {
                    webview.go_forward(1);
                }
            },
            // Servo : données du site non séparables ; le menu ne le propose pas.
            ShellMsg::HardReload { id, .. } => {
                self.servo.network_manager().clear_cache();
                if let Some(webview) = self.webview(id) {
                    webview.reload();
                }
            },
            ShellMsg::Reload { id } => {
                if let Some(webview) = self.webview(id) {
                    webview.reload();
                }
            },
            ShellMsg::SetBounds { rect, visible } => self.set_bounds(rect, visible),
            ShellMsg::SetZoom { id, zoom } => {
                if let Some(webview) = self.webview(id) {
                    webview.set_page_zoom(zoom.clamp(0.25, 5.0));
                }
            },
            ShellMsg::SetColorScheme { dark } => {
                self.dark.set(dark);
                for webview in self.all_webviews() {
                    webview.notify_theme_change(self.theme());
                }
            },
            ShellMsg::SetAdblock { enabled, lists, user_filters } => {
                let generation = self.blocker.borrow_mut().configure(enabled);
                if enabled {
                    let database = self.database.clone();
                    let proxy = self.proxy.clone();
                    host_blocker::spawn_loader(
                        move || {
                            database.and_then(|path| {
                                ListCache::open(&path)
                                    .inspect_err(|e| eprintln!("titanfox-engine : cache des listes indisponible : {e}"))
                                    .ok()
                            })
                        },
                        lists,
                        user_filters,
                        move |engine, rules| {
                            let _ = proxy.send_event(UserEvent::AdblockReady { engine: Box::new(engine), rules, generation });
                        },
                    );
                } else {
                    self.outbox.send(&EngineMsg::AdblockStatus { enabled: false, rules: 0 });
                }
            },
            ShellMsg::FocusContent => platform::focus(&self.window),
            ShellMsg::ClearCache => self.servo.network_manager().clear_cache(),
            ShellMsg::EvalJs { id, request, script } => {
                let Some(webview) = self.webview(id) else {
                    let result = Err(format!("onglet {id} absent du moteur"));
                    self.outbox.send(&EngineMsg::EvalResult { request, result });
                    return;
                };
                let engine = Rc::downgrade(self);
                webview.evaluate_javascript(script, move |result| {
                    let result = result
                        .map(|value| json_from_js(&value).to_string())
                        .map_err(|error| format!("{error:?}"));
                    if let Some(engine) = engine.upgrade() {
                        engine.outbox.send(&EngineMsg::EvalResult { request, result });
                    }
                });
            },
            ShellMsg::Screenshot { id, request } => {
                let Some(webview) = self.webview(id) else {
                    let result = Err(format!("onglet {id} absent du moteur"));
                    self.outbox.send(&EngineMsg::ScreenshotResult { request, result });
                    return;
                };
                let engine = Rc::downgrade(self);
                webview.take_screenshot(None, move |result| {
                    let result = result.map_err(|error| format!("{error:?}")).and_then(|image| encode_png(&image));
                    if let Some(engine) = engine.upgrade() {
                        engine.outbox.send(&EngineMsg::ScreenshotResult { request, result });
                    }
                });
            },
            ShellMsg::SetOcclusion { rects } => platform::set_holes(rects),
            ShellMsg::SetAdblockExceptions { hosts } => {
                self.blocker.borrow_mut().set_exceptions(hosts);
            },
            ShellMsg::SetSmoothScrolling { enabled } => {
                self.options.borrow_mut().smooth_scrolling = enabled;
                if !enabled {
                    self.scroll.borrow_mut().stop();
                }
            },
            ShellMsg::SetCompatFixes { svg_colors } => self.set_svg_fix(svg_colors),
            ShellMsg::SetShortcuts { keys } => *self.keymap.borrow_mut() = keys,
            ShellMsg::SetNetworkCapture { id } => self.options.borrow_mut().network_capture = id,
            // Servo ne connaît pas le protocole DevTools de Chromium : le
            // serveur MCP passe par du JavaScript.
            ShellMsg::Cdp { request, .. } => {
                self.outbox.send(&EngineMsg::CdpResult { request, result: Err("Servo ne connaît pas le protocole DevTools".into()) });
            },
            ShellMsg::CdpWatch { .. } => {},
            ShellMsg::SaveArchive { request, .. } => {
                self.outbox.send(&EngineMsg::EvalResult { request, result: Err("archive propre à WebKit".into()) });
            },
            // Les addons, seuls à en avoir besoin, n'existent pas avec Servo.
            ShellMsg::ReadCookies { request, .. } => {
                self.outbox.send(&EngineMsg::Cookies { request, result: Err("indisponible avec le moteur Servo".into()) });
            },
            // Pas d'outils de développement, d'impression ni d'extensions intégrés : le
            // shell a son inspecteur et imprime avec le WebView du système.
            ShellMsg::OpenDevTools { .. }
            | ShellMsg::Print { .. }
            | ShellMsg::OpenExtensionPopup { .. }
            | ShellMsg::CloseExtensionPopup
            | ShellMsg::OpenSidePanel { .. }
            | ShellMsg::ConfigureSidePanel { .. }
            | ShellMsg::SetSidePanelBounds { .. }
            | ShellMsg::ActivateSidePanel { .. }
            | ShellMsg::SidePanelBack { .. }
            | ShellMsg::SidePanelReload { .. }
            | ShellMsg::CloseSidePanel { .. }
            | ShellMsg::ClearSiteData { .. }
            | ShellMsg::SaveDownload { .. }
            | ShellMsg::CancelDownload { .. }
            | ShellMsg::SetPrivacy(_)
            | ShellMsg::SetUserAgent(_)
            | ShellMsg::PickElement { .. }
            | ShellMsg::SetPopupPolicy { .. }
            | ShellMsg::SetAddons { .. }
            | ShellMsg::SetAddonWorkers { .. }
            | ShellMsg::CaptureTabPreview { .. }
            | ShellMsg::RequestTabStats
            | ShellMsg::SetBeside { .. }
            | ShellMsg::SetPerformance(_)
            // Servo ne laisse pas répondre à la place d'un site.
            | ShellMsg::SetOptimize { .. }
            | ShellMsg::SetDarkMode(_)
            | ShellMsg::SuspendBackgroundTabs
            | ShellMsg::SetKeepAwake { .. }
            | ShellMsg::SetTranslator { .. }
            | ShellMsg::TranslatorJob { .. }
            // Gestionnaire de mots de passe : WebView du système seulement.
            | ShellMsg::SetPasswordManager { .. }
            | ShellMsg::SetFormFiller { .. }
            | ShellMsg::FillForm { .. }
            | ShellMsg::SetNotificationDecisions { .. }
            | ShellMsg::ForgetCertificate { .. }
            | ShellMsg::FillPassword { .. } => {},
            // Pas d'extensions avec Servo : leurs réglages ne peuvent pas être lus.
            ShellMsg::ExtensionSettings { folder, .. } => {
                self.outbox.send(&EngineMsg::ExtensionSettings { folder, json: None });
            },
            ShellMsg::PermissionResult { request, allow } => {
                if let Some(pending) = self.permissions.borrow_mut().remove(&request) {
                    if allow { pending.allow() } else { pending.deny() }
                }
            },
            ShellMsg::ExitPageFullscreen { id } => {
                if let Some(webview) = self.webview(id) {
                    webview.exit_fullscreen();
                }
            },
            ShellMsg::SetMuted { id, muted } => self.set_muted(id, muted),
            ShellMsg::PageMenuResult { action } => self.answer_page_menu(action),
            ShellMsg::SelectResult { selected } => self.answer_select(selected),
            ShellMsg::DialogResult { ok, value } => self.answer_dialog(ok, value),
            ShellMsg::FilesResult { paths } => self.answer_files(paths),
            // Traité par `App::user_event`.
            ShellMsg::Shutdown => {},
        }
        self.servo.spin_event_loop();
    }

    fn set_bounds(&self, rect: Rect, visible: bool) {
        let visible = visible && rect.width > 0 && rect.height > 0;
        if visible {
            platform::place(&self.window, rect);
        }
        if self.visible.replace(visible) != visible {
            platform::show(&self.window, visible);
            if visible {
                self.window.request_redraw();
            }
        }
    }

    /// Coupe ou rétablit le son des médias de la page (et de ceux qu'elle
    /// ajoutera ensuite).
    fn set_muted(&self, id: TabId, muted: bool) {
        let Some(webview) = self.webview(id) else { return };
        if muted {
            self.muted.borrow_mut().insert(id);
        } else {
            self.muted.borrow_mut().remove(&id);
        }
        let script = format!(
            "(() => {{ window.__tfMuted = {muted};
               const apply = (m) => {{ m.muted = window.__tfMuted; }};
               document.querySelectorAll('audio, video').forEach(apply);
               if (!window.__tfMuteHook) {{
                 window.__tfMuteHook = true;
                 document.addEventListener('play', (e) => {{ if (window.__tfMuted) apply(e.target); }}, true);
               }}
             }})()"
        );
        webview.evaluate_javascript(script, |_| {});
    }

    /// Ajoute ou retire le correctif des couleurs d'icônes SVG ; il
    /// s'applique aux pages chargées ensuite.
    fn set_svg_fix(&self, enabled: bool) {
        let mut current = self.svg_fix.borrow_mut();
        match (enabled, current.take()) {
            (true, None) => {
                let script = Rc::new(UserScript::new(compat::SVG_COLOR_FIX.to_owned(), None));
                self.user_content.add_script(script.clone());
                *current = Some(script);
            },
            (false, Some(script)) => self.user_content.remove_script(script),
            (_, existing) => *current = existing,
        }
    }

    /// Avance le défilement fluide d'une étape. Renvoie `true` s'il continue.
    fn step_scroll(&self) -> bool {
        let step = self.scroll.borrow_mut().step(Instant::now());
        if let Some((x, y)) = step
            && let Some(webview) = self.active_webview()
        {
            webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel },
                self.scroll_point.get(),
                servo::Modifiers::empty(),
            )));
            self.servo.spin_event_loop();
        }
        self.scroll.borrow().is_active()
    }

    fn install_filters(&self, filters: titanfox_host::blocker::Engine, rules: u32, generation: u64) {
        if self.blocker.borrow_mut().install(filters, generation) {
            self.outbox.send(&EngineMsg::AdblockStatus { enabled: true, rules });
        }
    }

    fn cursor_point(&self) -> WebViewPoint {
        let position = self.cursor.get();
        WebViewPoint::Device(DevicePoint::new(position.x as f32, position.y as f32))
    }

    fn shortcut(&self, shortcut: Shortcut) {
        // Ces raccourcis mènent à la barre d'adresse : le focus clavier doit
        // quitter la page pour la fenêtre du shell.
        if matches!(shortcut, Shortcut::FocusAddressBar | Shortcut::NewTab) {
            platform::focus_shell();
        }
        self.outbox.send(&EngineMsg::Shortcut { shortcut });
    }

    fn handle_window_event(&self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.outbox.send(&EngineMsg::CloseRequested),
            WindowEvent::RedrawRequested => {
                if self.visible.get()
                    && let Some(webview) = self.active_webview()
                {
                    webview.paint();
                    self.rendering_context.present();
                }
            },
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    match self.active_webview() {
                        Some(webview) => webview.resize(size),
                        None => self.rendering_context.resize(size),
                    }
                    self.window.request_redraw();
                }
            },
            WindowEvent::ScaleFactorChanged { .. } => {
                for webview in self.all_webviews() {
                    webview.set_hidpi_scale_factor(self.scale());
                }
            },
            WindowEvent::Focused(focused) => {
                self.focused.set(focused);
                if let Some(webview) = self.active_webview() {
                    webview.set_focused(focused);
                }
                if focused {
                    self.outbox.send(&EngineMsg::ContentFocused);
                }
            },
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers.set(modifiers.state()),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor.set(position);
                if let Some(webview) = self.active_webview() {
                    webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                        self.cursor_point(),
                    )));
                }
            },
            WindowEvent::CursorLeft { .. } => {
                if let Some(webview) = self.active_webview() {
                    webview.notify_input_event(InputEvent::MouseLeftViewport(
                        MouseLeftViewportEvent::default(),
                    ));
                }
            },
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if pressed {
                    // Les menus ouverts dans le shell se ferment.
                    self.outbox.send(&EngineMsg::ContentPointerDown);
                    self.scroll.borrow_mut().stop();
                }
                match button {
                    winit::event::MouseButton::Back => {
                        if pressed {
                            self.shortcut(Shortcut::Back);
                        }
                    },
                    winit::event::MouseButton::Forward => {
                        if pressed {
                            self.shortcut(Shortcut::Forward);
                        }
                    },
                    _ => {
                        if let Some(webview) = self.active_webview() {
                            let action = if pressed {
                                MouseButtonAction::Down
                            } else {
                                MouseButtonAction::Up
                            };
                            webview.notify_input_event(InputEvent::MouseButton(
                                MouseButtonEvent::new(
                                    action,
                                    input::mouse_button(button),
                                    self.cursor_point(),
                                ),
                            ));
                        }
                    },
                }
            },
            WindowEvent::MouseWheel { delta, .. } => {
                // Molette à crans : défilement fluide si l'option est active.
                // Pavé tactile : déplacements déjà fins, transmis tels quels.
                let (x, y, notched) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        (x as f64 * WHEEL_LINE_PIXELS, y as f64 * WHEEL_LINE_PIXELS, true)
                    },
                    MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y, false),
                };
                let modifiers = self.modifiers.get();
                if modifiers.control_key() {
                    if y > 0.0 {
                        self.shortcut(Shortcut::ZoomIn);
                    } else if y < 0.0 {
                        self.shortcut(Shortcut::ZoomOut);
                    }
                } else if let Some(webview) = self.active_webview() {
                    let mut servo_modifiers = servo::Modifiers::empty();
                    servo_modifiers.set(servo::Modifiers::SHIFT, modifiers.shift_key());
                    // Maj+molette : défilement horizontal (inversion faite ici).
                    let event = WheelEvent::new(
                        WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel },
                        self.cursor_point(),
                        servo_modifiers,
                    );
                    if notched && self.options.borrow().smooth_scrolling {
                        self.scroll_point.set(self.cursor_point());
                        self.scroll.borrow_mut().push(event.delta.x, event.delta.y, Instant::now());
                        // Première étape tout de suite : pas de latence perçue.
                        self.step_scroll();
                    } else {
                        webview.notify_input_event(InputEvent::Wheel(event));
                    }
                }
            },
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let modifiers = self.modifiers.get();
                let shortcut = input::shortcut(&event, modifiers, &self.keymap.borrow());
                if let Some(shortcut) = shortcut {
                    self.shortcut(shortcut);
                } else if let Some(webview) = self.active_webview() {
                    webview.notify_input_event(InputEvent::Keyboard(input::keyboard_event(
                        &event, modifiers,
                    )));
                }
            },
            _ => return,
        }
        self.servo.spin_event_loop();
    }
}

impl WebViewDelegate for Engine {
    fn notify_url_changed(&self, webview: WebView, url: Url) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::UrlChanged { id, url: url.into() });
        }
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::TitleChanged { id, title });
        }
    }

    fn notify_status_text_changed(&self, webview: WebView, text: Option<String>) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::StatusText { id, text });
        }
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        let Some(id) = self.tab_id(&webview) else { return };
        let state = match status {
            LoadStatus::Started => {
                if let Some(tab) = self.tabs.borrow_mut().get_mut(&id) {
                    tab.blocked = 0;
                }
                self.outbox.send(&EngineMsg::BlockedCount { id, count: 0, host: None });
                LoadState::Started
            },
            LoadStatus::HeadParsed => LoadState::HeadParsed,
            LoadStatus::Complete | LoadStatus::Stopped => LoadState::Complete,
        };
        self.outbox.send(&EngineMsg::LoadStateChanged { id, state });
    }

    fn notify_favicon_changed(&self, webview: WebView) {
        let Some(id) = self.tab_id(&webview) else { return };
        let png = webview.favicon().and_then(|image| favicon_png(&image));
        self.outbox.send(&EngineMsg::Favicon { id, png });
    }

    fn show_console_message(&self, webview: WebView, level: ConsoleLogLevel, message: String) {
        if let Some(id) = self.tab_id(&webview) {
            let level = format!("{level:?}").to_lowercase();
            self.outbox.send(&EngineMsg::Console { id, level, message });
        }
    }

    fn show_embedder_control(&self, webview: WebView, control: EmbedderControl) {
        if let Some(id) = self.tab_id(&webview) {
            self.show_control(id, control);
        }
    }

    fn hide_embedder_control(&self, webview: WebView, control_id: EmbedderControlId) {
        if let Some(id) = self.tab_id(&webview) {
            self.hide_control(id, control_id);
        }
    }

    fn notify_cursor_changed(&self, webview: WebView, cursor: servo::Cursor) {
        if self.tab_id(&webview) == self.active.get() {
            self.apply_cursor(cursor);
        }
    }

    fn notify_new_frame_ready(&self, webview: WebView) {
        if self.tab_id(&webview) == self.active.get() {
            self.window.request_redraw();
        }
    }

    fn notify_history_changed(&self, webview: WebView, entries: Vec<Url>, current: usize) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::HistoryChanged {
                id,
                can_go_back: current > 0,
                can_go_forward: current + 1 < entries.len(),
            });
        }
    }

    fn notify_closed(&self, webview: WebView) {
        if let Some(id) = self.tab_id(&webview) {
            self.remove(id);
            self.outbox.send(&EngineMsg::TabClosed { id });
        }
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::Crashed { id, reason });
        }
    }

    fn request_navigation(&self, webview: WebView, request: NavigationRequest) {
        let url = request.url.to_string();
        let Some(id) = self.tab_id(&webview) else {
            request.allow();
            return;
        };
        if self.intercept_url(id, url, webview.url().map(String::from)) {
            request.deny();
        } else {
            request.allow();
        }
    }

    fn request_permission(&self, webview: WebView, request: PermissionRequest) {
        let Some(id) = self.tab_id(&webview) else {
            request.deny();
            return;
        };
        let kind = match request.feature() {
            servo::PermissionFeature::Geolocation => "geolocation",
            servo::PermissionFeature::Notifications | servo::PermissionFeature::Push => "notifications",
            servo::PermissionFeature::Camera => "camera",
            servo::PermissionFeature::Microphone => "microphone",
            servo::PermissionFeature::Midi => "midi",
            servo::PermissionFeature::Bluetooth => "bluetooth",
            servo::PermissionFeature::PersistentStorage => "storage",
            servo::PermissionFeature::Gamepad => "gamepad",
            servo::PermissionFeature::ScreenWakeLock(_) => "wake_lock",
            servo::PermissionFeature::Speaker
            | servo::PermissionFeature::DeviceInfo
            | servo::PermissionFeature::BackgroundSync => "other",
        };
        let origin = webview.url().map(|url| url.origin().ascii_serialization()).unwrap_or_default();
        let request_id = self.next_request.get();
        self.next_request.set(request_id + 1);
        self.permissions.borrow_mut().insert(request_id, request);
        self.outbox.send(&EngineMsg::PermissionRequest { id, request: request_id, origin, kind: kind.into() });
    }

    fn notify_fullscreen_state_changed(&self, webview: WebView, fullscreen: bool) {
        if let Some(id) = self.tab_id(&webview) {
            self.outbox.send(&EngineMsg::PageFullscreen { id, fullscreen });
        }
    }

    fn notify_media_session_event(&self, webview: WebView, event: servo::MediaSessionEvent) {
        let Some(id) = self.tab_id(&webview) else { return };
        if let servo::MediaSessionEvent::PlaybackStateChange(state) = event {
            let playing = matches!(state, servo::MediaSessionPlaybackState::Playing);
            let muted = self.muted.borrow().contains(&id);
            self.outbox.send(&EngineMsg::Audible { id, playing, muted });
        }
    }

    fn request_create_new(&self, parent: WebView, request: servo::CreateNewWebViewRequest) {
        let Some(opener) = self.tab_id(&parent) else { return };
        let id = self.next_tab_id.get();
        self.next_tab_id.set(id + 1);
        let webview = request
            .builder(self.rendering_context.clone())
            .hidpi_scale_factor(self.scale())
            .user_content_manager(self.user_content.clone())
            .delegate(parent.delegate())
            .build();
        webview.notify_theme_change(self.theme());
        // Le shell décide de l'onglet affiché : il répondra par ActivateTab.
        webview.hide();
        self.insert(id, webview);
        self.outbox.send(&EngineMsg::TabOpened { id, opener, background: false });
    }

    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        let request = load.request();
        let id = self.tab_id(&webview);
        let kind = blocker::request_type(&format!("{:?}", request.destination));
        // La page demandée par l'utilisateur n'est jamais bloquée, seulement
        // ce qu'elle charge ensuite ; ni rien sur un site en exception.
        let source = webview
            .url()
            .map(String::from)
            .or_else(|| request.referrer_url.as_ref().map(|url| url.as_str().to_owned()))
            .unwrap_or_default();
        let blocked = !request.is_for_main_frame && {
            let blocker = self.blocker.borrow();
            blocker.enabled()
                && !blocker.is_excepted(&source)
                && blocker.should_block(request.url.as_str(), &source, kind, request.method.as_str())
        };

        if id.is_some() && self.options.borrow().network_capture == id {
            self.outbox.send(&EngineMsg::Request {
                id: id.unwrap_or_default(),
                url: request.url.as_str().to_owned(),
                method: request.method.as_str().to_owned(),
                kind: kind.to_owned(),
                main_frame: request.is_for_main_frame,
                blocked,
            });
        }
        if !blocked {
            return;
        }
        let host = request.url.host_str().map(str::to_owned);
        let url = request.url.clone().into_url();
        load.intercept(WebResourceResponse::new(url)).cancel();

        if let Some(id) = id {
            let count = self.tabs.borrow_mut().get_mut(&id).map(|tab| {
                tab.blocked += 1;
                tab.blocked
            });
            if let Some(count) = count {
                self.outbox.send(&EngineMsg::BlockedCount { id, count, host });
            }
        }
    }
}

/// Valeur JavaScript renvoyée par Servo, en JSON.
fn json_from_js(value: &servo::JSValue) -> serde_json::Value {
    use serde_json::Value;
    use servo::JSValue;
    match value {
        JSValue::Undefined | JSValue::Null => Value::Null,
        JSValue::Boolean(b) => Value::Bool(*b),
        JSValue::Number(n) => serde_json::Number::from_f64(*n).map_or(Value::Null, Value::Number),
        JSValue::String(s) => Value::String(s.clone()),
        JSValue::Element(id) => serde_json::json!({ "element": id }),
        JSValue::ShadowRoot(id) => serde_json::json!({ "shadow_root": id }),
        JSValue::Frame(id) => serde_json::json!({ "frame": id }),
        JSValue::Window(id) => serde_json::json!({ "window": id }),
        JSValue::Array(items) => Value::Array(items.iter().map(json_from_js).collect()),
        JSValue::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), json_from_js(v))).collect())
        },
    }
}

/// Icône du site en PNG 32×32 (au plus), encodée en base64.
fn favicon_png(image: &servo::Image) -> Option<String> {
    use servo::PixelFormat;
    let (width, height) = (image.width, image.height);
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    let data = image.data();
    let pixels = (width * height) as usize;
    let mut rgba = Vec::with_capacity(pixels * 4);
    match image.format {
        PixelFormat::RGBA8 => rgba.extend_from_slice(data.get(..pixels * 4)?),
        PixelFormat::BGRA8 => {
            for px in data.get(..pixels * 4)?.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        },
        PixelFormat::RGB8 => {
            for px in data.get(..pixels * 3)?.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        },
        PixelFormat::K8 => {
            for &k in data.get(..pixels)? {
                rgba.extend_from_slice(&[k, k, k, 255]);
            }
        },
        PixelFormat::KA8 => {
            for px in data.get(..pixels * 2)?.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        },
    }
    let mut buffer = image::RgbaImage::from_raw(width, height, rgba)?;
    if width > 32 || height > 32 {
        buffer = image::imageops::resize(&buffer, 32, 32, image::imageops::FilterType::Triangle);
    }
    encode_png(&buffer).ok()
}

/// Image PNG encodée en base64.
fn encode_png(image: &servo::RgbaImage) -> Result<String, String> {
    use base64::Engine as _;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut bytes,
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|error| error.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes.into_inner()))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use servo::JSValue;

    use super::*;

    #[test]
    fn js_values_become_json() {
        let value = JSValue::Object(HashMap::from([
            ("n".to_owned(), JSValue::Number(2.5)),
            ("list".to_owned(), JSValue::Array(vec![JSValue::Boolean(true), JSValue::Null, JSValue::String("é".into())])),
            ("nan".to_owned(), JSValue::Number(f64::NAN)),
        ]));
        assert_eq!(
            json_from_js(&value),
            serde_json::json!({ "n": 2.5, "list": [true, null, "é"], "nan": null })
        );
    }

    #[test]
    fn screenshots_are_png_in_base64() {
        use base64::Engine as _;
        let image = servo::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]));
        let encoded = encode_png(&image).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
    }
}
