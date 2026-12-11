//! État du moteur : la fenêtre de rendu, Servo et les onglets.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use euclid::Scale;
use servo::{
    DevicePoint, EventLoopWaker, InputEvent, LoadStatus, MouseButtonAction, MouseButtonEvent,
    MouseLeftViewportEvent, MouseMoveEvent, NavigationRequest, Opts, PermissionRequest,
    Preferences, RenderingContext, Servo, ServoBuilder, Theme, WebResourceLoad,
    WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WebViewId, WebViewPoint,
    WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};
use titanfox_ipc::{ENGINE_TAB_ID_BASE, EngineMsg, LoadState, Rect, ShellMsg, Shortcut, TabId};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

use crate::blocker::{self, Blocker};
use crate::ipc::Outbox;
use crate::{Config, UserEvent, input, platform};

/// `GL_RENDERER` : nom du GPU utilisé par le contexte OpenGL.
const GL_RENDERER: u32 = 0x1F01;
/// Hauteur d'une « ligne » de molette, en pixels.
const WHEEL_LINE_PIXELS: f64 = 76.0;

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

        let opts = Opts { config_dir: Some(config.profile_dir.join("engine")), ..Opts::default() };
        // Le cache HTTP de Servo est une table SQLite : il vit dans la base
        // de TitanFox, à côté de l'exécutable en mode portable.
        let preferences = Preferences {
            network_http_disk_cache: config
                .database
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            network_http_disk_cache_size: config.cache_size_mb.clamp(10, 4096) * 1024 * 1024,
            ..Preferences::default()
        };
        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(preferences)
            .event_loop_waker(Box::new(Waker(proxy.clone())))
            .build();
        servo.setup_logging();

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
        });
        engine.outbox.send(&EngineMsg::Ready { gpu });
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

    fn handle_shell(self: &Rc<Self>, msg: ShellMsg) {
        match msg {
            ShellMsg::CreateTab { id, url, background } => {
                let Ok(url) = Url::parse(&url) else {
                    eprintln!("titanfox-engine : URL refusée pour l'onglet {id} : {url}");
                    return;
                };
                if self.tabs.borrow().contains_key(&id) {
                    return;
                }
                let webview = WebViewBuilder::new(&self.servo, self.rendering_context.clone())
                    .url(url)
                    .hidpi_scale_factor(self.scale())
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
            ShellMsg::CloseTab { id } => self.remove(id),
            ShellMsg::ActivateTab { id } => self.activate(id),
            ShellMsg::Navigate { id, url } => {
                if let (Some(webview), Ok(url)) = (self.webview(id), Url::parse(&url)) {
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
            ShellMsg::SetAdblock { enabled, lists } => {
                let generation = self.blocker.borrow_mut().configure(enabled);
                if enabled {
                    blocker::spawn_loader(
                        self.database.clone(),
                        lists,
                        generation,
                        self.proxy.clone(),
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

    fn install_filters(&self, filters: adblock::Engine, rules: u32, generation: u64) {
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
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        (x as f64 * WHEEL_LINE_PIXELS, y as f64 * WHEEL_LINE_PIXELS)
                    },
                    MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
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
                    webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                        WheelDelta { x, y, z: 0.0, mode: WheelMode::DeltaPixel },
                        self.cursor_point(),
                        servo_modifiers,
                    )));
                }
            },
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                let modifiers = self.modifiers.get();
                if let Some(shortcut) = input::shortcut(&event, modifiers) {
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
                self.outbox.send(&EngineMsg::BlockedCount { id, count: 0 });
                LoadState::Started
            },
            LoadStatus::HeadParsed => LoadState::HeadParsed,
            LoadStatus::Complete | LoadStatus::Stopped => LoadState::Complete,
        };
        self.outbox.send(&EngineMsg::LoadStateChanged { id, state });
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

    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        request.allow();
    }

    fn request_permission(&self, _webview: WebView, request: PermissionRequest) {
        // Pas encore d'interface pour demander l'accord de l'utilisateur
        // (caméra, position, notifications…) : tout est refusé.
        request.deny();
    }

    fn request_create_new(&self, parent: WebView, request: servo::CreateNewWebViewRequest) {
        let Some(opener) = self.tab_id(&parent) else { return };
        let id = self.next_tab_id.get();
        self.next_tab_id.set(id + 1);
        let webview = request
            .builder(self.rendering_context.clone())
            .hidpi_scale_factor(self.scale())
            .delegate(parent.delegate())
            .build();
        webview.notify_theme_change(self.theme());
        // Le shell décide de l'onglet affiché : il répondra par ActivateTab.
        webview.hide();
        self.insert(id, webview);
        self.outbox.send(&EngineMsg::TabOpened { id, opener });
    }

    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        let request = load.request();
        // La page demandée par l'utilisateur n'est jamais bloquée, seulement
        // ce qu'elle charge ensuite.
        if request.is_for_main_frame || !self.blocker.borrow().enabled() {
            return;
        }
        let source = webview
            .url()
            .map(String::from)
            .or_else(|| request.referrer_url.as_ref().map(|url| url.as_str().to_owned()))
            .unwrap_or_default();
        let kind = blocker::request_type(&format!("{:?}", request.destination));
        let blocked = self.blocker.borrow().should_block(
            request.url.as_str(),
            &source,
            kind,
            request.method.as_str(),
        );
        if !blocked {
            return;
        }
        let url = request.url.clone().into_url();
        load.intercept(WebResourceResponse::new(url)).cancel();

        if let Some(id) = self.tab_id(&webview) {
            let count = self.tabs.borrow_mut().get_mut(&id).map(|tab| {
                tab.blocked += 1;
                tab.blocked
            });
            if let Some(count) = count {
                self.outbox.send(&EngineMsg::BlockedCount { id, count });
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
