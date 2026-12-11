//! La fenêtre du navigateur : onglets, navigation, liaison avec le moteur.

mod chrome;
mod pages;

use std::cell::Cell;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use gpui::{
    Action, App, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, Task, Window,
    WindowAppearance, actions, prelude::*,
};
use serde_json::{Value, json};
use titanfox_ipc::{EngineMsg, LoadState, Rect, ShellMsg, Shortcut, TabId};

use crate::engine::{Engine, EngineEvent};
use crate::mcp;
use crate::omnibox::{self, Destination, InternalPage};
use crate::platform;
use crate::settings::{Settings, SettingsFile};
use crate::store::{Bookmark, HistoryEntry, Store};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{BASELINE_SEED, ColorSource, Theme, ThemeMode, ThemeSpec};

actions!(
    browser,
    [
        NewTab,
        CloseTab,
        ReopenClosedTab,
        NextTab,
        PreviousTab,
        FocusAddressBar,
        Reload,
        GoBack,
        GoForward,
        ToggleBookmark,
        ShowHistory,
        ShowBookmarks,
        ShowSettings,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectLastTab,
    ]
);

/// Raccourcis du navigateur quand le focus est dans l'interface. Quand il
/// est dans la page, le moteur reconnaît les mêmes et les signale par
/// [`EngineMsg::Shortcut`].
pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    // « secondary » : Commande sur macOS, Ctrl ailleurs.
    let bindings: [(&str, Box<dyn Action>); 32] = [
        ("secondary-t", Box::new(NewTab)),
        ("secondary-w", Box::new(CloseTab)),
        ("secondary-f4", Box::new(CloseTab)),
        ("secondary-shift-t", Box::new(ReopenClosedTab)),
        ("ctrl-tab", Box::new(NextTab)),
        ("ctrl-shift-tab", Box::new(PreviousTab)),
        ("ctrl-pagedown", Box::new(NextTab)),
        ("ctrl-pageup", Box::new(PreviousTab)),
        ("secondary-l", Box::new(FocusAddressBar)),
        ("alt-d", Box::new(FocusAddressBar)),
        ("f6", Box::new(FocusAddressBar)),
        ("secondary-r", Box::new(Reload)),
        ("f5", Box::new(Reload)),
        ("alt-left", Box::new(GoBack)),
        ("alt-right", Box::new(GoForward)),
        ("secondary-d", Box::new(ToggleBookmark)),
        ("secondary-h", Box::new(ShowHistory)),
        ("secondary-shift-o", Box::new(ShowBookmarks)),
        ("secondary-,", Box::new(ShowSettings)),
        ("secondary-=", Box::new(ZoomIn)),
        ("secondary-+", Box::new(ZoomIn)),
        ("secondary--", Box::new(ZoomOut)),
        ("secondary-0", Box::new(ZoomReset)),
        ("secondary-1", Box::new(SelectTab1)),
        ("secondary-2", Box::new(SelectTab2)),
        ("secondary-3", Box::new(SelectTab3)),
        ("secondary-4", Box::new(SelectTab4)),
        ("secondary-5", Box::new(SelectTab5)),
        ("secondary-6", Box::new(SelectTab6)),
        ("secondary-7", Box::new(SelectTab7)),
        ("secondary-8", Box::new(SelectTab8)),
        ("secondary-9", Box::new(SelectLastTab)),
    ];
    bindings
        .into_iter()
        .filter_map(|(keystrokes, action)| crate::keys::binding(cx, keystrokes, action, None))
        .collect()
}

/// Paliers de zoom, comme dans les navigateurs courants.
const ZOOM_LEVELS: [f32; 13] =
    [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
/// Nombre d'onglets fermés qu'on peut rouvrir.
const MAX_CLOSED_TABS: usize = 25;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Palier de zoom suivant ou précédent ; `current` peut ne pas être un palier.
fn step_zoom(current: f32, increase: bool) -> f32 {
    if increase {
        ZOOM_LEVELS.iter().copied().find(|level| *level > current + 0.001).unwrap_or(current)
    } else {
        ZOOM_LEVELS.iter().rev().copied().find(|level| *level < current - 0.001).unwrap_or(current)
    }
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Nom court d'un site pour un onglet sans titre : son hôte.
fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|host| host.trim_start_matches("www.").to_owned())
}

#[derive(Clone, Debug, PartialEq)]
enum TabContent {
    /// Page dessinée par le shell.
    Page(InternalPage),
    /// Page web affichée par le moteur.
    Web,
}

#[derive(Clone, Debug)]
struct Tab {
    id: TabId,
    content: TabContent,
    url: String,
    title: String,
    loading: bool,
    can_go_back: bool,
    can_go_forward: bool,
    /// Requêtes bloquées depuis la dernière navigation.
    blocked: u32,
    zoom: f32,
    /// Le moteur connaît cet onglet.
    in_engine: bool,
    crashed: Option<String>,
}

impl Tab {
    fn page(id: TabId, page: InternalPage) -> Self {
        Self {
            id,
            content: TabContent::Page(page),
            url: page.url().into(),
            title: page.title().into(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            blocked: 0,
            zoom: 1.0,
            in_engine: false,
            crashed: None,
        }
    }

    fn web(id: TabId, url: String) -> Self {
        Self {
            title: String::new(),
            content: TabContent::Web,
            url,
            loading: true,
            ..Self::page(id, InternalPage::NewTab)
        }
    }

    fn is_web(&self) -> bool {
        self.content == TabContent::Web
    }

    fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        if self.url.is_empty() {
            return "Chargement…".into();
        }
        host_of(&self.url).unwrap_or_else(|| self.url.clone())
    }
}

#[derive(Clone, Debug, PartialEq)]
enum EngineState {
    Starting,
    Ready,
    Failed(String),
}

/// Données des pages internes, relues quand elles peuvent avoir changé
/// plutôt qu'à chaque image.
#[derive(Default)]
struct PageData {
    top_sites: Vec<HistoryEntry>,
    history: Vec<HistoryEntry>,
    bookmarks: Vec<Bookmark>,
}

pub struct Browser {
    focus_handle: FocusHandle,
    window_id: Option<isize>,
    profile_dir: PathBuf,
    settings: SettingsFile,
    store: Option<Store>,

    engine: Option<Engine>,
    engine_state: EngineState,
    /// GPU qui dessine les pages, d'après le moteur.
    engine_gpu: Option<String>,
    engine_task: Option<Task<()>>,
    /// Règles chargées par le bloqueur, une fois les listes prêtes.
    adblock_rules: Option<u32>,

    tabs: Vec<Tab>,
    active: usize,
    next_tab_id: TabId,
    closed_tabs: Vec<String>,

    address: Entity<TextInput>,
    page_search: Entity<TextInput>,
    new_tab_search: Entity<TextInput>,
    page_data: PageData,
    confirm_clear_history: bool,

    /// Emplacement de la zone de page, mesuré à chaque dessin.
    content_rect: Rc<Cell<Rect>>,
    /// Dernier emplacement transmis au moteur.
    sent_bounds: Option<(Rect, bool)>,

    gpu_names: Vec<String>,
    /// Message affiché après un changement de GPU.
    gpu_notice: Option<String>,
    /// Adresse du serveur MCP, s'il est démarré.
    mcp_address: Option<SocketAddr>,
    mcp_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    /// `initial` : adresses ou recherches à ouvrir, une par onglet (arguments
    /// de la ligne de commande). Vide : un « Nouvel onglet ».
    pub fn new(initial: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let profile_dir = platform::profile_dir();
        let settings = SettingsFile::load(&profile_dir);
        let store = Store::open(&profile_dir.join("titanfox.db"))
            .inspect_err(|error| log::error!("marque-pages et historique indisponibles : {error:#}"))
            .ok();

        let address = cx.new(|cx| {
            TextInput::new("Rechercher ou saisir une adresse", window, cx).select_all_on_focus()
        });
        let page_search = cx.new(|cx| TextInput::new("Rechercher", window, cx));
        let new_tab_search =
            cx.new(|cx| TextInput::new("Rechercher sur le Web ou saisir une adresse", window, cx));

        let subscriptions = vec![
            cx.subscribe_in(&address, window, Self::on_address_event),
            cx.subscribe_in(&new_tab_search, window, Self::on_new_tab_search_event),
            cx.subscribe_in(&page_search, window, Self::on_page_search_event),
            cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx)),
        ];

        let mut this = Self {
            focus_handle: cx.focus_handle(),
            window_id: platform::window_id(window),
            profile_dir,
            settings,
            store,
            engine: None,
            engine_state: EngineState::Starting,
            engine_gpu: None,
            engine_task: None,
            adblock_rules: None,
            tabs: vec![Tab::page(1, InternalPage::NewTab)],
            active: 0,
            next_tab_id: 2,
            closed_tabs: Vec::new(),
            address,
            page_search,
            new_tab_search,
            page_data: PageData::default(),
            confirm_clear_history: false,
            content_rect: Rc::default(),
            sent_bounds: None,
            gpu_names: platform::gpu_names(),
            gpu_notice: None,
            mcp_address: None,
            mcp_task: None,
            _subscriptions: subscriptions,
        };
        this.apply_theme(window, cx);
        this.open_initial_tabs(initial);
        this.spawn_engine(window, cx);
        this.start_mcp(window, cx);
        this.activate(0, window, cx);
        this
    }

    /// Remplace l'onglet de départ par ceux demandés au lancement.
    fn open_initial_tabs(&mut self, initial: Vec<String>) {
        let engine = self.settings().search_engine;
        let tabs: Vec<Tab> = initial
            .iter()
            .filter_map(|input| omnibox::resolve(input, engine))
            .map(|destination| {
                let id = self.allocate_tab_id();
                match destination {
                    Destination::Url(url) => Tab::web(id, url),
                    Destination::Internal(page) => Tab::page(id, page),
                }
            })
            .collect();
        if !tabs.is_empty() {
            self.tabs = tabs;
        }
    }

    fn settings(&self) -> &Settings {
        &self.settings.settings
    }

    /// Modifie les réglages et les enregistre.
    fn update_settings(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings.settings);
        self.settings.save();
        cx.notify();
    }

    // --- Thème -----------------------------------------------------------

    fn theme_spec(&self, window: &Window) -> ThemeSpec {
        let settings = self.settings();
        let dark = match settings.theme_mode {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let seed = match settings.color {
            ColorSource::Seed(seed) => seed,
            ColorSource::System => platform::accent_color().unwrap_or(BASELINE_SEED),
        };
        ThemeSpec { seed, dark, style: settings.style, contrast: settings.contrast }
    }

    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = Theme::new(self.theme_spec(window));
        cx.set_global(theme);
        self.send(ShellMsg::SetColorScheme { dark: theme.dark });
        cx.refresh_windows();
    }

    // --- Moteur ----------------------------------------------------------

    fn spawn_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.engine = None;
        self.engine_task = None;
        self.sent_bounds = None;
        self.adblock_rules = None;
        for tab in &mut self.tabs {
            tab.in_engine = false;
            tab.crashed = None;
        }
        let Some(window_id) = self.window_id else {
            self.engine_state =
                EngineState::Failed("identifiant de la fenêtre indisponible sur ce système".into());
            return;
        };
        match Engine::spawn(window_id, &self.profile_dir) {
            Ok((engine, mut events)) => {
                self.engine = Some(engine);
                self.engine_state = EngineState::Starting;
                self.engine_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(event) = events.next().await {
                        let alive = this.update_in(cx, |this, window, cx| {
                            this.on_engine_event(event, window, cx)
                        });
                        if alive.is_err() {
                            break;
                        }
                    }
                }));
            },
            Err(error) => self.engine_state = EngineState::Failed(format!("{error:#}")),
        }
        cx.notify();
    }

    fn send(&self, msg: ShellMsg) {
        if let Some(engine) = &self.engine {
            engine.send(msg);
        }
    }

    fn engine_ready(&self) -> bool {
        self.engine_state == EngineState::Ready
    }

    fn send_adblock_settings(&mut self) {
        let settings = self.settings();
        let msg = ShellMsg::SetAdblock {
            enabled: settings.adblock_enabled,
            lists: settings.filter_lists.clone(),
        };
        self.adblock_rules = None;
        self.send(msg);
    }

    /// Crée l'onglet côté moteur s'il ne l'est pas encore.
    fn ensure_in_engine(&mut self, index: usize) {
        if !self.engine_ready() {
            return;
        }
        let background = index != self.active;
        let Some(tab) = self.tabs.get_mut(index) else { return };
        if !tab.is_web() || tab.in_engine {
            return;
        }
        tab.in_engine = true;
        tab.crashed = None;
        let (id, url, zoom) = (tab.id, tab.url.clone(), tab.zoom);
        self.send(ShellMsg::CreateTab { id, url, background });
        if zoom != 1.0 {
            self.send(ShellMsg::SetZoom { id, zoom });
        }
    }

    /// La zone de page du moteur est-elle ce qu'il faut montrer ?
    fn shows_web_content(&self) -> bool {
        self.engine_ready()
            && self.tabs.get(self.active).is_some_and(|tab| tab.is_web() && tab.crashed.is_none())
    }

    /// Transmet au moteur l'emplacement de la zone de page, s'il a changé.
    fn sync_content(&mut self) {
        let desired = (self.content_rect.get(), self.shows_web_content());
        if self.sent_bounds != Some(desired) {
            self.sent_bounds = Some(desired);
            self.send(ShellMsg::SetBounds { rect: desired.0, visible: desired.1 });
        }
    }

    fn on_engine_event(&mut self, event: EngineEvent, window: &mut Window, cx: &mut Context<Self>) {
        let msg = match event {
            EngineEvent::Msg(msg) => msg,
            EngineEvent::Exited(reason) => {
                log::error!("moteur arrêté : {reason}");
                self.engine = None;
                self.engine_task = None;
                self.engine_state = EngineState::Failed(reason);
                self.sent_bounds = None;
                for tab in &mut self.tabs {
                    tab.in_engine = false;
                    tab.loading = false;
                }
                cx.notify();
                return;
            },
        };
        match msg {
            EngineMsg::Hello { .. } => {},
            EngineMsg::Ready { gpu } => {
                self.engine_state = EngineState::Ready;
                self.engine_gpu = Some(gpu);
                self.send(ShellMsg::SetColorScheme { dark: Theme::get(cx).dark });
                self.send_adblock_settings();
                for index in 0..self.tabs.len() {
                    self.ensure_in_engine(index);
                }
                if let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web()) {
                    self.send(ShellMsg::ActivateTab { id: tab.id });
                }
                self.sync_content();
            },
            EngineMsg::UrlChanged { id, url } => {
                let Some(index) = self.index_of(id) else { return };
                if self.tabs[index].url != url {
                    self.tabs[index].title.clear();
                }
                self.tabs[index].url = url.clone();
                if is_web_url(&url) {
                    self.with_store(|store| store.record_visit(&url, "", now()));
                }
                if index == self.active {
                    self.sync_address(window, cx);
                }
            },
            EngineMsg::TitleChanged { id, title } => {
                let Some(index) = self.index_of(id) else { return };
                let title = title.unwrap_or_default();
                let url = self.tabs[index].url.clone();
                if !title.is_empty() && is_web_url(&url) {
                    self.with_store(|store| store.set_history_title(&url, &title));
                }
                self.tabs[index].title = title;
            },
            EngineMsg::LoadStateChanged { id, state } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].loading = state != LoadState::Complete;
                }
            },
            EngineMsg::HistoryChanged { id, can_go_back, can_go_forward } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].can_go_back = can_go_back;
                    self.tabs[index].can_go_forward = can_go_forward;
                }
            },
            // Pas encore d'endroit où l'afficher sans recouvrir la page.
            EngineMsg::StatusText { .. } => return,
            EngineMsg::TabOpened { id, opener } => {
                let position = self.index_of(opener).map_or(self.tabs.len(), |index| index + 1);
                let mut tab = Tab::web(id, String::new());
                tab.in_engine = true;
                self.tabs.insert(position, tab);
                if position <= self.active {
                    self.active += 1;
                }
                self.activate(position, window, cx);
            },
            EngineMsg::TabClosed { id } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].in_engine = false;
                    self.close_tab(index, window, cx);
                }
            },
            EngineMsg::Shortcut { shortcut } => self.on_shortcut(shortcut, window, cx),
            EngineMsg::BlockedCount { id, count } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].blocked = count;
                }
            },
            EngineMsg::AdblockStatus { enabled, rules } => {
                self.adblock_rules = enabled.then_some(rules);
            },
            EngineMsg::ContentFocused => {
                // La page a pris le clavier : la barre d'adresse le perd.
                window.focus(&self.focus_handle, cx);
            },
            EngineMsg::CloseRequested => window.remove_window(),
            EngineMsg::Crashed { id, reason } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].crashed = Some(reason);
                    self.tabs[index].loading = false;
                    self.sync_content();
                }
            },
        }
        self.update_window_title(window);
        cx.notify();
    }

    fn on_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        match shortcut {
            Shortcut::NewTab => self.new_tab(window, cx),
            Shortcut::CloseTab => self.close_tab(self.active, window, cx),
            Shortcut::ReopenClosedTab => self.reopen_closed_tab(window, cx),
            Shortcut::NextTab => self.cycle_tab(true, window, cx),
            Shortcut::PreviousTab => self.cycle_tab(false, window, cx),
            Shortcut::FocusAddressBar => self.focus_address_bar(window, cx),
            Shortcut::ToggleBookmark => self.toggle_bookmark(cx),
            Shortcut::ShowHistory => self.show_page(InternalPage::History, window, cx),
            Shortcut::ShowBookmarks => self.show_page(InternalPage::Bookmarks, window, cx),
            Shortcut::ShowSettings => self.show_page(InternalPage::Settings, window, cx),
            Shortcut::ZoomIn => self.zoom(Some(true), cx),
            Shortcut::ZoomOut => self.zoom(Some(false), cx),
            Shortcut::ZoomReset => self.zoom(None, cx),
            Shortcut::Reload => self.reload(cx),
            Shortcut::Back => self.go_back(cx),
            Shortcut::Forward => self.go_forward(cx),
            Shortcut::SelectTab(index) => self.select_tab(index as usize, window, cx),
        }
    }

    // --- Pilotage par MCP ------------------------------------------------

    /// Démarre le serveur MCP s'il est activé dans les réglages, ou si
    /// `TITANFOX_MCP_PORT` est définie (développement).
    fn start_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let forced = std::env::var("TITANFOX_MCP_PORT").ok().and_then(|port| port.parse::<u16>().ok());
        let Some(port) = forced.or(self.settings().mcp_enabled.then_some(self.settings().mcp_port))
        else {
            return;
        };
        let started = mcp::load_or_create_token(&self.profile_dir)
            .and_then(|token| mcp::start(port, token));
        match started {
            Ok((address, mut calls)) => {
                log::info!("serveur MCP : http://{address}/mcp");
                self.mcp_address = Some(address);
                self.mcp_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(call) = calls.next().await {
                        let result = this.update_in(cx, |this, window, cx| {
                            this.mcp_call(&call.tool, &call.args, window, cx)
                        });
                        match result {
                            Ok(result) => drop(call.reply.send(result)),
                            Err(_) => break,
                        }
                    }
                }));
            },
            Err(error) => log::error!("serveur MCP non démarré sur le port {port} : {error}"),
        }
    }

    fn tab_json(&self, index: usize) -> Value {
        let tab = &self.tabs[index];
        json!({
            "id": tab.id,
            "index": index,
            "active": index == self.active,
            "kind": if tab.is_web() { "web" } else { "internal" },
            "url": tab.url,
            "title": tab.display_title(),
            "loading": tab.loading,
            "can_go_back": tab.can_go_back,
            "can_go_forward": tab.can_go_forward,
            "blocked_requests": tab.blocked,
            "zoom": tab.zoom,
            "crashed": tab.crashed,
        })
    }

    fn mcp_call(
        &mut self,
        tool: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let tab_index = |this: &Self| -> Result<usize, String> {
            let id = args.get("id").and_then(Value::as_u64).ok_or("paramètre « id » manquant")?;
            this.index_of(id).ok_or_else(|| format!("onglet {id} introuvable"))
        };
        match tool {
            "get_state" => {
                return Ok(json!({
                    "engine": match &self.engine_state {
                        EngineState::Starting => "starting".to_owned(),
                        EngineState::Ready => "ready".to_owned(),
                        EngineState::Failed(reason) => format!("failed: {reason}"),
                    },
                    "pages_gpu": self.engine_gpu,
                    "adblock_enabled": self.settings().adblock_enabled,
                    "adblock_rules": self.adblock_rules,
                    "tab_layout": self.settings().tab_layout,
                    "dark": Theme::get(cx).dark,
                    "tab_count": self.tabs.len(),
                    "active_tab": self.tab_json(self.active),
                    "profile_dir": self.profile_dir,
                }));
            },
            "list_tabs" => {
                return Ok(Value::Array((0..self.tabs.len()).map(|i| self.tab_json(i)).collect()));
            },
            "open_tab" => match args.get("url").and_then(Value::as_str) {
                Some(input) => {
                    match omnibox::resolve(input, self.settings().search_engine) {
                        Some(Destination::Url(url)) => self.open_url_in_new_tab(url, window, cx),
                        Some(Destination::Internal(page)) => self.show_page(page, window, cx),
                        None => return Err("url vide".into()),
                    }
                },
                None => self.new_tab(window, cx),
            },
            "close_tab" => {
                let index = tab_index(self)?;
                self.close_tab(index, window, cx);
            },
            "activate_tab" => {
                let index = tab_index(self)?;
                self.activate(index, window, cx);
            },
            "navigate" => {
                let input = args.get("url").and_then(Value::as_str).ok_or("paramètre « url » manquant")?;
                if args.get("id").is_some() {
                    let index = tab_index(self)?;
                    self.activate(index, window, cx);
                }
                let destination = omnibox::resolve(input, self.settings().search_engine).ok_or("url vide")?;
                self.navigate(destination, window, cx);
            },
            "reload" => self.reload(cx),
            "go_back" => self.go_back(cx),
            "go_forward" => self.go_forward(cx),
            _ => return Err(format!("outil inconnu : {tool}")),
        }
        Ok(self.tab_json(self.active))
    }

    // --- Données ---------------------------------------------------------

    /// Exécute une opération sur la base ; une erreur est consignée, pas fatale.
    fn with_store(&self, operation: impl FnOnce(&Store) -> anyhow::Result<()>) {
        if let Some(store) = &self.store {
            if let Err(error) = operation(store) {
                log::error!("base de données : {error:#}");
            }
        }
    }

    fn refresh_page_data(&mut self, cx: &mut Context<Self>) {
        let Some(store) = &self.store else { return };
        let query = self.page_search.read(cx).text().to_owned();
        let page = match self.tabs.get(self.active).map(|tab| &tab.content) {
            Some(TabContent::Page(page)) => *page,
            _ => return,
        };
        let result = match page {
            InternalPage::NewTab => store.top_sites(8).map(|sites| self.page_data.top_sites = sites),
            InternalPage::History => {
                store.history(&query, 300).map(|entries| self.page_data.history = entries)
            },
            InternalPage::Bookmarks => {
                store.bookmarks(&query, 500).map(|entries| self.page_data.bookmarks = entries)
            },
            InternalPage::Settings => Ok(()),
        };
        if let Err(error) = result {
            log::error!("lecture de la base : {error:#}");
        }
    }

    fn is_bookmarked(&self, url: &str) -> bool {
        self.store.as_ref().is_some_and(|store| store.is_bookmarked(url).unwrap_or(false))
    }

    fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web()) else { return };
        if !is_web_url(&tab.url) {
            return;
        }
        let (url, title) = (tab.url.clone(), tab.display_title());
        if self.is_bookmarked(&url) {
            self.with_store(|store| store.remove_bookmark(&url));
        } else {
            self.with_store(|store| store.add_bookmark(&url, &title, now()));
        }
        cx.notify();
    }

    // --- Onglets ---------------------------------------------------------

    fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    fn allocate_tab_id(&mut self) -> TabId {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.allocate_tab_id();
        self.tabs.push(Tab::page(id, InternalPage::NewTab));
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn open_url_in_new_tab(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.allocate_tab_id();
        self.tabs.push(Tab::web(id, url));
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        self.confirm_clear_history = false;
        self.gpu_notice = None;
        self.ensure_in_engine(index);
        let tab = &self.tabs[index];
        if tab.is_web() {
            self.send(ShellMsg::ActivateTab { id: tab.id });
        }
        let is_new_tab = tab.content == TabContent::Page(InternalPage::NewTab);
        self.sync_content();

        self.page_search.update(cx, |input, cx| input.set_text("", cx));
        self.new_tab_search.update(cx, |input, cx| input.set_text("", cx));
        self.refresh_page_data(cx);
        self.address.update(cx, |input, cx| {
            input.set_text(omnibox::display_url(&self.tabs[index].url), cx)
        });
        if is_new_tab {
            self.new_tab_search.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        } else {
            self.focus_content(window, cx);
        }
        self.update_window_title(window);
        cx.notify();
    }

    /// Titre de la fenêtre (barre des tâches, Alt+Tab) : celui de l'onglet actif.
    fn update_window_title(&self, window: &mut Window) {
        let title = match self.tabs.get(self.active) {
            Some(tab) => format!("{} — TitanFox", tab.display_title()),
            None => "TitanFox".into(),
        };
        window.set_window_title(&title);
    }

    fn activate_id(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id) {
            self.activate(index, window, cx);
        }
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        if tab.in_engine {
            self.send(ShellMsg::CloseTab { id: tab.id });
        }
        if tab.is_web() && !tab.url.is_empty() {
            self.closed_tabs.push(tab.url);
            if self.closed_tabs.len() > MAX_CLOSED_TABS {
                self.closed_tabs.remove(0);
            }
        }
        if self.tabs.is_empty() {
            // La fenêtre garde toujours un onglet.
            let id = self.allocate_tab_id();
            self.tabs.push(Tab::page(id, InternalPage::NewTab));
            self.activate(0, window, cx);
        } else if index == self.active {
            self.activate(index.min(self.tabs.len() - 1), window, cx);
        } else {
            if index < self.active {
                self.active -= 1;
            }
            cx.notify();
        }
    }

    fn close_tab_id(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.index_of(id) {
            self.close_tab(index, window, cx);
        }
    }

    fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.closed_tabs.pop() {
            self.open_url_in_new_tab(url, window, cx);
        }
    }

    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        let next = if forward { (self.active + 1) % count } else { (self.active + count - 1) % count };
        self.activate(next, window, cx);
    }

    /// `index` à partir de 0 ; au-delà du nombre d'onglets : le dernier.
    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(index.min(self.tabs.len() - 1), window, cx);
    }

    // --- Navigation ------------------------------------------------------

    /// Charge une destination dans l'onglet actif.
    fn navigate(&mut self, destination: Destination, window: &mut Window, cx: &mut Context<Self>) {
        match destination {
            Destination::Internal(page) => self.show_page(page, window, cx),
            Destination::Url(url) => {
                let index = self.active;
                let tab = &mut self.tabs[index];
                tab.crashed = None;
                tab.loading = true;
                tab.title.clear();
                // Affichée tout de suite ; le moteur confirmera l'adresse
                // réelle (redirections) par UrlChanged.
                tab.url = url.clone();
                if tab.is_web() && tab.in_engine {
                    let id = tab.id;
                    self.send(ShellMsg::Navigate { id, url });
                } else {
                    tab.content = TabContent::Web;
                    self.ensure_in_engine(index);
                }
                self.activate(index, window, cx);
            },
        }
    }

    fn navigate_input(&mut self, input: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(destination) = omnibox::resolve(input, self.settings().search_engine) {
            self.navigate(destination, window, cx);
        }
    }

    /// Affiche une page interne : dans son onglet si elle est déjà ouverte,
    /// à la place d'un « Nouvel onglet » vide, sinon dans un nouvel onglet.
    fn show_page(&mut self, page: InternalPage, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.tabs.iter().position(|tab| tab.content == TabContent::Page(page));
        if let Some(index) = existing {
            self.activate(index, window, cx);
        } else if self.tabs[self.active].content == TabContent::Page(InternalPage::NewTab) {
            let id = self.tabs[self.active].id;
            self.tabs[self.active] = Tab::page(id, page);
            self.activate(self.active, window, cx);
        } else {
            let id = self.allocate_tab_id();
            self.tabs.push(Tab::page(id, page));
            self.activate(self.tabs.len() - 1, window, cx);
        }
    }

    fn active_web_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active).filter(|tab| tab.is_web() && tab.in_engine)
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let index = self.active;
        if self.tabs[index].is_web() && self.tabs[index].crashed.is_some() {
            // L'onglet a planté : on le recrée dans le moteur.
            let id = self.tabs[index].id;
            self.send(ShellMsg::CloseTab { id });
            self.tabs[index].in_engine = false;
            self.tabs[index].loading = true;
            self.ensure_in_engine(index);
            self.send(ShellMsg::ActivateTab { id });
            self.sync_content();
        } else if let Some(tab) = self.active_web_tab() {
            self.send(ShellMsg::Reload { id: tab.id });
        }
        cx.notify();
    }

    fn go_back(&mut self, _cx: &mut Context<Self>) {
        if let Some(tab) = self.active_web_tab().filter(|tab| tab.can_go_back) {
            self.send(ShellMsg::GoBack { id: tab.id });
        }
    }

    fn go_forward(&mut self, _cx: &mut Context<Self>) {
        if let Some(tab) = self.active_web_tab().filter(|tab| tab.can_go_forward) {
            self.send(ShellMsg::GoForward { id: tab.id });
        }
    }

    /// `Some(true)` : agrandir ; `Some(false)` : réduire ; `None` : 100 %.
    fn zoom(&mut self, direction: Option<bool>, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| tab.is_web()) else { return };
        tab.zoom = direction.map_or(1.0, |increase| step_zoom(tab.zoom, increase));
        let (id, zoom) = (tab.id, tab.zoom);
        self.send(ShellMsg::SetZoom { id, zoom });
        cx.notify();
    }

    // --- Focus et barre d'adresse ----------------------------------------

    fn focus_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.window_id {
            platform::focus_window(id);
        }
        self.address.update(cx, |input, cx| input.focus_and_select_all(window, cx));
    }

    /// Donne le clavier à ce que montre l'onglet actif.
    fn focus_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.shows_web_content() {
            self.send(ShellMsg::FocusContent);
        }
    }

    /// Remet l'adresse de l'onglet actif dans la barre, sauf si l'utilisateur
    /// est en train d'y taper.
    fn sync_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = omnibox::display_url(&self.tabs[self.active].url).to_owned();
        self.address.update(cx, |input, cx| {
            if !input.is_focused(window) {
                input.set_text(url, cx);
            }
        });
    }

    fn on_address_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Submit(text) => self.navigate_input(&text.clone(), window, cx),
            TextInputEvent::Cancel => {
                let url = omnibox::display_url(&self.tabs[self.active].url).to_owned();
                self.address.update(cx, |input, cx| input.set_text(url, cx));
                self.focus_content(window, cx);
            },
            TextInputEvent::Blurred => {
                let url = omnibox::display_url(&self.tabs[self.active].url).to_owned();
                self.address.update(cx, |input, cx| input.set_text(url, cx));
            },
            TextInputEvent::Changed(_) => {},
        }
    }

    fn on_new_tab_search_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Submit(text) = event {
            self.navigate_input(&text.clone(), window, cx);
        }
    }

    fn on_page_search_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Changed(_) = event {
            self.confirm_clear_history = false;
            self.refresh_page_data(cx);
            cx.notify();
        }
    }
}

impl Focusable for Browser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_window(window, cx)
            .key_context("Browser")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_tab(this.active, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ReopenClosedTab, window, cx| {
                this.reopen_closed_tab(window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(true, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                this.cycle_tab(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusAddressBar, window, cx| {
                this.focus_address_bar(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.reload(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &ToggleBookmark, _, cx| this.toggle_bookmark(cx)))
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| {
                this.show_page(InternalPage::History, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowBookmarks, window, cx| {
                this.show_page(InternalPage::Bookmarks, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| {
                this.show_page(InternalPage::Settings, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(Some(true), cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(Some(false), cx)))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.zoom(None, cx)))
            .on_action(cx.listener(|this, _: &SelectTab1, window, cx| this.select_tab(0, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, window, cx| this.select_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, window, cx| this.select_tab(2, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, window, cx| this.select_tab(3, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, window, cx| this.select_tab(4, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, window, cx| this.select_tab(5, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, window, cx| this.select_tab(6, window, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, window, cx| this.select_tab(7, window, cx)))
            .on_action(cx.listener(|this, _: &SelectLastTab, window, cx| {
                this.select_tab(usize::MAX, window, cx)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_through_levels_and_saturates() {
        assert_eq!(step_zoom(1.0, true), 1.1);
        assert_eq!(step_zoom(1.0, false), 0.9);
        assert_eq!(step_zoom(3.0, true), 3.0);
        assert_eq!(step_zoom(0.5, false), 0.5);
        // Une valeur hors palier rejoint le palier voisin.
        assert_eq!(step_zoom(1.2, true), 1.25);
        assert_eq!(step_zoom(1.2, false), 1.1);
    }

    #[test]
    fn tab_titles_fall_back_to_the_host() {
        let mut tab = Tab::web(1, "https://www.example.org/page".into());
        assert_eq!(tab.display_title(), "example.org");
        tab.title = "Exemple".into();
        assert_eq!(tab.display_title(), "Exemple");
        assert_eq!(Tab::page(2, InternalPage::Settings).display_title(), "Réglages");
        assert_eq!(Tab::web(3, "about:blank".into()).display_title(), "about:blank");
    }

    #[test]
    fn only_web_urls_are_recorded() {
        assert!(is_web_url("https://example.org/"));
        assert!(is_web_url("http://localhost:3000/"));
        assert!(!is_web_url("about:blank"));
        assert!(!is_web_url("titanfox://settings"));
        assert!(!is_web_url("file:///C:/x.html"));
    }
}
