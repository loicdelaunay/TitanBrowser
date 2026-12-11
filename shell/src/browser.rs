//! Une fenêtre de TitanFox : le navigateur, ou une application web
//! installée. Onglets, navigation, liaison avec le moteur.

mod bookmarks_bar;
mod chrome;
mod dialogs;
mod extensions_page;
mod downloads;
mod find;
mod inspector;
mod inspector_js;
mod install;
mod menus;
mod omnibox_ui;
mod overlay;
mod pages;
mod permissions;
mod session;
mod settings_page;
mod tools;
mod updates_page;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use futures::StreamExt;
use gpui::{
    Action, App, Bounds, Context, Entity, FocusHandle, Focusable, Image, ImageFormat, KeyBinding,
    Pixels, Subscription, Task, Window, WindowAppearance, actions, prelude::*,
};
use titanfox_ipc::{EngineMsg, LoadState, Rect, ShellMsg, Shortcut, TabId};

use crate::engine::{Engine, EngineEvent, engine_executable, webview_executable};
use crate::import;
use crate::omnibox::{self, Destination, InternalPage};
use crate::platform::{self, GpuPreference};
use crate::profile::Profile;
use crate::settings::{EngineKind, Settings, SettingsFile};
use crate::store::{Bookmark, CacheUsage, HistoryEntry, InstalledApp, SessionTab, Store};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{BASELINE_SEED, ColorSource, Theme, ThemeMode, ThemeSpec};

pub use self::updates_page::UpdateStatus;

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
        Quit,
        ToggleBookmarksBar,
        ToggleInspector,
        DismissOverlay,
        ToggleFullscreen,
        Find,
        FindNext,
        FindPrevious,
        Print,
        NewPrivateWindow,
        ShowDownloads,
    ]
);

/// Raccourcis du navigateur quand le focus est dans l'interface. Quand il
/// est dans la page, le moteur reconnaît les mêmes et les signale par
/// [`EngineMsg::Shortcut`].
pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    // « secondary » : Commande sur macOS, Ctrl ailleurs.
    let bindings: [(&str, Box<dyn Action>); 44] = [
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
        ("secondary-shift-q", Box::new(Quit)),
        ("secondary-shift-b", Box::new(ToggleBookmarksBar)),
        ("f12", Box::new(ToggleInspector)),
        ("secondary-shift-i", Box::new(ToggleInspector)),
        ("escape", Box::new(DismissOverlay)),
        ("f11", Box::new(ToggleFullscreen)),
        ("secondary-f", Box::new(Find)),
        ("f3", Box::new(FindNext)),
        ("shift-f3", Box::new(FindPrevious)),
        ("secondary-p", Box::new(Print)),
        ("secondary-shift-n", Box::new(NewPrivateWindow)),
        ("secondary-j", Box::new(ShowDownloads)),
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

/// Nouvelle place de l'onglet qui était à `index` quand l'onglet `from` est
/// déplacé en `to`.
fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

/// Nom du GPU dans les variables d'environnement des moteurs.
fn gpu_name(gpu: GpuPreference) -> &'static str {
    match gpu {
        GpuPreference::Auto => "auto",
        GpuPreference::PowerSaving => "power_saving",
        GpuPreference::HighPerformance => "high_performance",
    }
}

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

/// Plein écran en cours.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fullscreen {
    /// F11 : barres masquées, révélées en approchant le haut de l'écran.
    Browser,
    /// Demandé par la page (vidéo) : rien d'autre que la page.
    Page,
}

/// Ce que montre la fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// Le navigateur, avec ses onglets.
    Main,
    /// Fenêtre supplémentaire ouverte en détachant un onglet.
    Window,
    /// Une application web installée, dans sa propre fenêtre.
    App(InstalledApp),
    /// Navigation privée : ni historique, ni session, ni cookies conservés.
    Private,
    /// Fenêtre ouverte avec le WebView du système quand Servo ne sait pas
    /// faire : lecteur PDF, impression. `print` : imprimer une fois chargée.
    Viewer { print: bool },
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
    /// En veille : la page a été retirée du moteur pour libérer la mémoire,
    /// elle sera rechargée à l'affichage.
    hibernated: bool,
    /// Dernière fois que l'onglet était affiché.
    last_active: Instant,
    crashed: Option<String>,
    /// Icône du site.
    favicon: Option<Arc<Image>>,
    /// Domaines bloqués sur la page, avec leur nombre de requêtes.
    blocked_hosts: Vec<(String, u32)>,
    /// Jamais mis en veille (menu de l'onglet).
    keep_awake: bool,
    /// La page joue du son.
    audible: bool,
    /// Son coupé par l'utilisateur.
    muted: bool,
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
            hibernated: false,
            last_active: Instant::now(),
            crashed: None,
            favicon: None,
            blocked_hosts: Vec::new(),
            keep_awake: false,
            audible: false,
            muted: false,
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

    /// Onglet restauré d'une session.
    fn restored(id: TabId, saved: &SessionTab) -> Self {
        match InternalPage::from_url(&saved.url) {
            Some(page) => Self::page(id, page),
            None => Self {
                title: saved.title.clone(),
                zoom: saved.zoom,
                keep_awake: saved.keep_awake,
                // Rechargé seulement quand on l'affiche, sauf s'il ne doit
                // jamais être en veille.
                hibernated: !saved.keep_awake,
                loading: false,
                ..Self::web(id, saved.url.clone())
            },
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
    apps: Vec<InstalledApp>,
    cache: CacheUsage,
}

/// Import de marque-pages en cours ou terminé.
#[derive(Default)]
struct ImportState {
    sources: Vec<import::Source>,
    detected: bool,
    message: Option<(bool, String)>,
}

pub struct Browser {
    mode: Mode,
    focus_handle: FocusHandle,
    window_id: Option<isize>,
    /// La fenêtre est affichée (elle est masquée en arrière-plan).
    visible: bool,
    profile: Profile,
    settings: SettingsFile,
    store: Option<Store>,

    engine: Option<Engine>,
    engine_state: EngineState,
    /// GPU qui dessine les pages, d'après le moteur.
    engine_gpu: Option<String>,
    /// Nom et version du moteur démarré (« Servo 0.9.0 », « WebView2 … »).
    engine_name: Option<String>,
    /// Servo n'a pas démarré sur le GPU demandé : il est relancé sur le GPU
    /// par défaut (voir `on_engine_event`).
    servo_gpu_fallback: bool,
    /// Le moteur affiche lui-même menus, dialogues et outils de développement.
    native_ui: bool,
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
    settings_search: Entity<TextInput>,
    /// Adresse d'une liste de filtres à ajouter (réglages du bloqueur).
    filter_list_input: Entity<TextInput>,
    page_data: PageData,
    confirm_clear_history: bool,
    settings_category: usize,
    /// Sections « Avancé » dépliées dans les réglages.
    expanded: HashSet<&'static str>,
    import: ImportState,

    /// Emplacement de la zone de page, mesuré à chaque dessin.
    content_rect: Rc<Cell<Rect>>,
    /// Dernier emplacement transmis au moteur.
    sent_bounds: Option<(Rect, bool)>,

    gpu_names: Vec<String>,
    /// Message affiché après un changement de réglage qui demande un redémarrage.
    notice: Option<String>,

    /// Session telle qu'enregistrée la dernière fois.
    saved_session: Vec<SessionTab>,
    /// Tâche périodique : enregistrement de la session, mise en veille.
    _tick: Option<Task<()>>,

    /// Requêtes envoyées au moteur dont on attend la réponse.
    pending: HashMap<u64, tools::Pending>,
    next_request: u64,
    mcp_address: Option<SocketAddr>,
    mcp_task: Option<Task<()>>,

    update: UpdateStatus,
    update_task: Option<Task<()>>,
    install: Option<install::InstallDialog>,

    /// Menu ou panneau flottant ouvert.
    overlay: Option<overlay::Overlay>,
    overlay_rect: Rc<Cell<Option<Rect>>>,
    last_overlay_close: Option<(overlay::Tag, Instant)>,
    /// Liste de suggestions sous la barre d'adresse.
    suggest: omnibox_ui::SuggestState,
    suggest_rect: Rc<Cell<Option<Rect>>>,
    /// Zones de page découpées pour laisser voir les panneaux du shell.
    sent_occlusion: Vec<Rect>,
    /// Icônes de sites déjà chargées, par nom d'hôte.
    favicons: HashMap<String, Option<Arc<Image>>>,
    bar: bookmarks_bar::BarState,
    page_dialog: Option<dialogs::PageDialog>,
    rename_bookmark: Option<dialogs::RenameBookmark>,
    inspector: Option<inspector::Inspector>,
    inspector_drag: bool,
    /// Zone de page et inspecteur, mesurée à chaque image.
    content_area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Messages de console, par onglet.
    console: HashMap<TabId, Vec<inspector::ConsoleLine>>,
    /// Requêtes de l'onglet inspecté.
    network: Vec<inspector::NetRow>,
    fullscreen: Option<Fullscreen>,
    /// Plein écran F11 : barres affichées tant que la souris est dessus.
    chrome_revealed: bool,
    /// Barre de recherche dans la page.
    find: Option<find::FindBar>,
    find_subscription: Option<Subscription>,
    /// Demandes d'autorisation des pages, en attente de réponse.
    permission_prompts: Vec<permissions::PermissionPrompt>,
    permission_rect: Rc<Cell<Option<Rect>>>,
    /// Glisser-déposer d'un onglet : place d'insertion (0 … nombre d'onglets).
    tab_drop: Option<usize>,
    /// Onglet actuellement saisi en glisser-déposer (détaché si lâché hors de la barre).
    dragging_tab: Rc<Cell<Option<TabId>>>,
    /// Glisser-déposer d'un favori dans la barre.
    bar_drop: Option<bookmarks_bar::BarDrop>,
    /// Navigation privée : autorisations accordées « toujours », le temps de la fenêtre.
    private_permissions: HashMap<(String, String), bool>,
    /// Un téléchargement a été lancé : le bouton reste dans la barre d'outils.
    downloads_seen: bool,
    /// Il y avait un téléchargement en cours au dernier passage.
    downloads_active_before: bool,
    /// Adresse à télécharger (page des téléchargements).
    download_input: Entity<TextInput>,
    /// Point d'ancrage du panneau des téléchargements.
    download_button_at: Option<gpui::Point<Pixels>>,
    _download_refresh: Option<Task<()>>,
    /// Page des extensions.
    extensions: extensions_page::ExtensionsState,
    extension_input: Entity<TextInput>,
    /// Une extension vient d'être installée : le moteur doit redémarrer.
    pending_extensions_restart: bool,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    /// `initial` : adresses ou recherches à ouvrir, une par onglet. Vide :
    /// la session précédente (si l'option est active) ou un « Nouvel onglet ».
    pub fn new(
        mode: Mode,
        initial: Vec<String>,
        visible: bool,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = SettingsFile::load(&profile.data_dir);
        let store = Store::open(&profile.database)
            .inspect_err(|error| log::error!("base de données indisponible : {error:#}"))
            .ok();

        let address = cx.new(|cx| {
            TextInput::new("Rechercher ou saisir une adresse", window, cx).select_all_on_focus()
        });
        let page_search = cx.new(|cx| TextInput::new("Rechercher", window, cx));
        let new_tab_search =
            cx.new(|cx| TextInput::new("Rechercher sur le Web ou saisir une adresse", window, cx));
        let settings_search = cx.new(|cx| TextInput::new("Rechercher un réglage", window, cx));
        let filter_list_input = cx.new(|cx| TextInput::new("https://… adresse d'une liste de filtres", window, cx));
        let download_input = cx.new(|cx| TextInput::new("Adresse d'un fichier ou lien magnet", window, cx));
        let extension_input =
            cx.new(|cx| TextInput::new("Adresse d'une extension du Chrome Web Store (chromewebstore.google.com/detail/…)", window, cx));

        let subscriptions = vec![
            cx.subscribe_in(&address, window, Self::on_address_event),
            cx.subscribe_in(&new_tab_search, window, Self::on_new_tab_search_event),
            cx.subscribe_in(&page_search, window, Self::on_page_search_event),
            cx.subscribe_in(&settings_search, window, |_, _, event, _, cx| {
                if let TextInputEvent::Changed(_) = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&extension_input, window, |this, _, event, _, cx| {
                if let TextInputEvent::Submit(text) = event {
                    this.install_extension_from_store(text.trim().to_owned(), cx);
                }
            }),
            cx.subscribe_in(&download_input, window, |this, _, event, window, cx| {
                if let TextInputEvent::Submit(_) = event {
                    this.add_download_from_input(window, cx);
                }
            }),
            cx.subscribe_in(&filter_list_input, window, |this, _, event, _, cx| {
                if let TextInputEvent::Submit(_) = event {
                    this.add_filter_list(cx);
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx)),
            cx.on_app_quit(|this, _| {
                this.save_session(true);
                async {}
            }),
        ];

        // Fermer la fenêtre du navigateur en mode arrière-plan la masque.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.should_close(window, cx)).unwrap_or(true)
        });

        let mut this = Self {
            mode,
            focus_handle: cx.focus_handle(),
            window_id: platform::window_id(window),
            visible,
            profile,
            settings,
            store,
            engine: None,
            engine_state: EngineState::Starting,
            engine_gpu: None,
            engine_name: None,
            servo_gpu_fallback: false,
            native_ui: false,
            engine_task: None,
            adblock_rules: None,
            tabs: vec![Tab::page(1, InternalPage::NewTab)],
            active: 0,
            next_tab_id: 2,
            closed_tabs: Vec::new(),
            address,
            page_search,
            new_tab_search,
            settings_search,
            filter_list_input,
            page_data: PageData::default(),
            confirm_clear_history: false,
            settings_category: 0,
            expanded: HashSet::new(),
            import: ImportState::default(),
            content_rect: Rc::default(),
            sent_bounds: None,
            gpu_names: platform::gpu_names(),
            notice: None,
            saved_session: Vec::new(),
            _tick: None,
            pending: HashMap::new(),
            next_request: 1,
            mcp_address: None,
            mcp_task: None,
            update: UpdateStatus::Idle,
            update_task: None,
            install: None,
            overlay: None,
            overlay_rect: Rc::default(),
            last_overlay_close: None,
            suggest: omnibox_ui::SuggestState::default(),
            suggest_rect: Rc::default(),
            sent_occlusion: Vec::new(),
            favicons: HashMap::new(),
            bar: bookmarks_bar::BarState::default(),
            page_dialog: None,
            rename_bookmark: None,
            inspector: None,
            inspector_drag: false,
            content_area: Rc::default(),
            console: HashMap::new(),
            network: Vec::new(),
            fullscreen: None,
            chrome_revealed: false,
            find: None,
            find_subscription: None,
            permission_prompts: Vec::new(),
            permission_rect: Rc::default(),
            tab_drop: None,
            dragging_tab: Rc::default(),
            bar_drop: None,
            private_permissions: HashMap::new(),
            downloads_seen: false,
            downloads_active_before: false,
            download_input,
            download_button_at: None,
            _download_refresh: None,
            extensions: extensions_page::ExtensionsState::default(),
            extension_input,
            pending_extensions_restart: false,
            _subscriptions: subscriptions,
        };
        this.refresh_bar(cx);
        this.apply_theme(window, cx);
        match &this.mode {
            Mode::App(app) => {
                let url = app.start_url.clone();
                this.tabs = vec![Tab::web(1, url)];
            },
            Mode::Main => {
                this.open_initial_tabs(initial);
                this.start_mcp(window, cx);
                this.show_whats_new();
                if this.settings().check_updates {
                    this.check_for_updates(false, window, cx);
                }
                this.refresh_launch_at_login();
            },
            Mode::Window | Mode::Private | Mode::Viewer { .. } => this.open_initial_tabs(initial),
        }
        this.saved_session = this.session_snapshot();
        this.refresh_extensions();
        this.spawn_engine(window, cx);
        this.start_tick(window, cx);
        this.start_download_refresh(window, cx);
        this.activate(this.active, window, cx);
        this
    }

    /// Redessine la fenêtre pendant les téléchargements (progression, vitesse).
    fn start_download_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._download_refresh = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(downloads::REFRESH).await;
                let alive = this.update(cx, |this, cx| {
                    let showing = this.tabs.get(this.active).is_some_and(|tab| tab.content == TabContent::Page(InternalPage::Downloads))
                        || matches!(this.overlay.as_ref().map(|o| &o.kind), Some(overlay::OverlayKind::Downloads));
                    let active = cx.global::<crate::Downloads>().0.active_count() > 0;
                    if active {
                        this.downloads_seen = true;
                    }
                    if showing || active || this.downloads_active_before {
                        cx.notify();
                    }
                    this.downloads_active_before = active;
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Onglets de départ : ceux demandés, sinon la session précédente.
    fn open_initial_tabs(&mut self, initial: Vec<String>) {
        let engine = self.settings().search_engine;
        let mut tabs: Vec<Tab> = Vec::new();
        let mut active = 0;
        if self.mode == Mode::Main
            && self.settings().restore_session
            && let Some(saved) = self.store.as_ref().and_then(|s| s.load_session().ok())
        {
            for (index, entry) in saved.iter().enumerate() {
                let id = self.allocate_tab_id();
                tabs.push(Tab::restored(id, entry));
                if entry.active {
                    active = index;
                }
            }
        }
        for input in &initial {
            if let Some(destination) = omnibox::resolve(input, engine) {
                let id = self.allocate_tab_id();
                tabs.push(match destination {
                    Destination::Url(url) => Tab::web(id, url),
                    Destination::Internal(page) => Tab::page(id, page),
                });
                active = tabs.len() - 1;
            }
        }
        if !tabs.is_empty() {
            self.tabs = tabs;
            self.active = active;
        }
    }

    fn is_app(&self) -> bool {
        matches!(self.mode, Mode::App(_))
    }

    /// Fenêtre de navigation privée.
    pub fn is_private(&self) -> bool {
        self.mode == Mode::Private
    }

    /// Fenêtre principale du navigateur (ni application, ni navigation privée).
    pub fn is_main(&self) -> bool {
        self.mode == Mode::Main
    }

    /// Identifiant de l'application web montrée par cette fenêtre.
    pub fn app_id(&self) -> Option<i64> {
        match &self.mode {
            Mode::App(app) => Some(app.id),
            Mode::Main | Mode::Window | Mode::Private | Mode::Viewer { .. } => None,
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

    // --- Fenêtre ---------------------------------------------------------

    /// Appelé quand l'utilisateur ferme la fenêtre. `false` : elle reste
    /// ouverte (masquée, en mode arrière-plan).
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mode != Mode::Main {
            return true;
        }
        self.save_session(true);
        if !self.settings().background_mode {
            return true;
        }
        // On garde le processus et le moteur prêts, sans pages chargées.
        for index in 0..self.tabs.len() {
            self.hibernate(index, true);
        }
        self.visible = false;
        self.sync_content();
        if let Some(id) = self.window_id {
            platform::show_window(id, false);
        }
        let _ = window;
        cx.notify();
        false
    }

    /// Affiche la fenêtre (lancement suivant, ou clic sur l'icône quand
    /// TitanFox tourne en arrière-plan) et ouvre les adresses demandées.
    pub fn reveal(&mut self, urls: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.settings().search_engine;
        for input in urls {
            match omnibox::resolve(&input, engine) {
                Some(Destination::Url(url)) => self.open_url_in_new_tab(url, window, cx),
                Some(Destination::Internal(page)) => self.show_page(page, window, cx),
                None => {},
            }
        }
        self.visible = true;
        if let Some(id) = self.window_id {
            platform::show_window(id, true);
        }
        window.activate_window();
        self.activate(self.active, window, cx);
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        self.save_session(true);
        cx.quit();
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
        crate::theme::set_density(self.settings().density);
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
        // Les demandes en attente partent avec l'ancien moteur.
        self.permission_prompts.clear();
        self.permission_rect.set(None);
        self.extensions.runtime_ids.clear();
        self.extensions.open_popup = None;
        for tab in &mut self.tabs {
            tab.in_engine = false;
            tab.crashed = None;
        }
        let Some(window_id) = self.window_id else {
            self.engine_state =
                EngineState::Failed("identifiant de la fenêtre indisponible sur ce système".into());
            return;
        };
        let (gpu, suffix) = match &self.mode {
            Mode::Main => (GpuPreference::Auto, String::new()),
            Mode::Window => (GpuPreference::Auto, format!("-win-{window_id}")),
            Mode::App(app) => (app.gpu, format!("-app-{}", app.id)),
            Mode::Private => (GpuPreference::Auto, format!("-private-{window_id}")),
            Mode::Viewer { .. } => (GpuPreference::Auto, format!("-viewer-{window_id}")),
        };
        let cache_size = self.settings().cache_size_mb;
        // Lecteur et impression : toujours le WebView du système.
        let kind = if matches!(self.mode, Mode::Viewer { .. }) { EngineKind::System } else { self.settings().engine };
        let private_env: Vec<(&'static str, String)> =
            if self.is_private() { vec![(titanfox_ipc::ENV_PRIVATE, "1".to_owned())] } else { Vec::new() };
        self.engine_name = None;
        self.native_ui = false;
        let spawned = match kind {
            EngineKind::Servo => engine_executable().and_then(|executable| {
                // Débogage distant : seulement pour la fenêtre principale (un port par moteur).
                let devtools = (self.mode == Mode::Main && self.settings().remote_devtools)
                    .then_some(self.settings().remote_devtools_port);
                // Une application web peut demander son propre GPU (sauf après
                // un échec de démarrage sur ce GPU).
                let gpu = if self.servo_gpu_fallback { GpuPreference::Auto } else { gpu };
                let executable = platform::engine_for_gpu(&executable, &self.profile.data_dir, gpu);
                let log_name = format!("engine{suffix}.log");
                Engine::spawn(window_id, &executable, &self.profile, cache_size, &log_name, devtools, private_env.clone())
            }),
            EngineKind::System => webview_executable().and_then(|executable| {
                // WebView2 choisit son GPU d'après une option de Chromium.
                let gpu = if gpu == GpuPreference::Auto { self.settings().gpu } else { gpu };
                let mut env = vec![(titanfox_ipc::ENV_GPU, gpu_name(gpu).to_owned())];
                env.extend(private_env.clone());
                if self.settings().webview_extensions {
                    env.push((titanfox_ipc::ENV_EXTENSIONS, "1".to_owned()));
                }
                let log_name = format!("webview{suffix}.log");
                Engine::spawn(window_id, &executable, &self.profile, cache_size, &log_name, None, env)
            }),
        };
        match spawned {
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

    /// Crée l'onglet côté moteur s'il ne l'est pas encore. Un onglet en
    /// veille n'y est recréé que lorsqu'il est affiché.
    fn ensure_in_engine(&mut self, index: usize) {
        if !self.engine_ready() {
            return;
        }
        let active = index == self.active;
        let Some(tab) = self.tabs.get_mut(index) else { return };
        if !tab.is_web() || tab.in_engine || (tab.hibernated && !active) {
            return;
        }
        tab.in_engine = true;
        tab.hibernated = false;
        tab.crashed = None;
        tab.loading = true;
        tab.audible = false;
        let url = tab.url.clone();
        let zoom = self.zoom_for_url(&url);
        let tab = &mut self.tabs[index];
        tab.zoom = zoom;
        let (id, muted) = (tab.id, tab.muted);
        self.send(ShellMsg::CreateTab { id, url, background: !active });
        if (zoom - 1.0).abs() > 0.001 {
            self.send(ShellMsg::SetZoom { id, zoom });
        }
        if muted {
            self.send(ShellMsg::SetMuted { id, muted });
        }
    }

    /// Servo s'est arrêté avant d'être prêt alors qu'un GPU particulier
    /// était demandé : une seule relance sur le GPU par défaut est tentée.
    fn should_retry_servo_on_default_gpu(&self) -> bool {
        // Le choix enregistré dans Windows compte, pas seulement le réglage
        // de ce profil : il vaut pour l'exécutable du moteur.
        let requested = match &self.mode {
            Mode::Main | Mode::Window | Mode::Private | Mode::Viewer { .. } => {
                engine_executable().map_or(GpuPreference::Auto, |exe| platform::gpu_preference_of(&exe))
            },
            Mode::App(app) => app.gpu,
        };
        self.engine_state == EngineState::Starting
            && self.settings().engine == EngineKind::Servo
            && requested != GpuPreference::Auto
            && !self.servo_gpu_fallback
    }

    /// Change de moteur de rendu : le moteur est relancé et les onglets
    /// ouverts se rechargent dedans.
    fn switch_engine(&mut self, kind: EngineKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings().engine == kind && self.engine.is_some() {
            return;
        }
        self.update_settings(cx, |settings| settings.engine = kind);
        self.restart_engine(window, cx);
        self.notice = Some(
            "Moteur changé : les pages ouvertes se rechargent. Cookies et connexions sont propres à chaque moteur."
                .into(),
        );
    }

    /// Relance le moteur (changement de moteur ou d'option de lancement).
    fn restart_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        self.close_inspector(cx);
        self.fail_pending("le moteur a été relancé", cx);
        self.network.clear();
        for tab in &mut self.tabs {
            tab.loading = false;
            tab.blocked = 0;
            tab.blocked_hosts.clear();
            tab.can_go_back = false;
            tab.can_go_forward = false;
        }
        self.spawn_engine(window, cx);
    }

    /// Réglages du moteur qui ne dépendent pas d'un onglet.
    fn send_engine_options(&mut self) {
        let settings = self.settings();
        let msgs = [
            ShellMsg::SetAdblockExceptions { hosts: settings.adblock_exceptions.clone() },
            ShellMsg::SetSmoothScrolling { enabled: settings.smooth_scrolling },
            ShellMsg::SetCompatFixes { svg_colors: settings.svg_color_fix },
        ];
        for msg in msgs {
            self.send(msg);
        }
        if let Some(tab) = self.inspector.as_ref().map(|i| i.tab) {
            self.send(ShellMsg::SetNetworkCapture { id: Some(tab) });
        }
    }

    /// La zone de page du moteur est-elle ce qu'il faut montrer ?
    fn shows_web_content(&self) -> bool {
        self.visible
            && self.install.is_none()
            && self.page_dialog.is_none()
            && self.rename_bookmark.is_none()
            && self.engine_ready()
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
            EngineEvent::Exited(reason) if self.should_retry_servo_on_default_gpu() => {
                // Servo partage ses images entre OpenGL et Direct3D : si
                // Windows place les deux sur des cartes différentes (écran
                // branché sur une carte, GPU demandé sur l'autre), il
                // s'arrête au démarrage. On le relance sur le GPU par défaut.
                log::warn!("Servo n'a pas démarré sur le GPU demandé ({reason}) : relance sur le GPU par défaut");
                self.servo_gpu_fallback = true;
                if self.mode == Mode::Main
                    && let Ok(engine) = engine_executable()
                {
                    let _ = platform::apply_gpu_preference(GpuPreference::Auto, &[engine]);
                }
                self.notice = Some(
                    "Servo n'a pas pu démarrer sur le GPU choisi (l'écran est sans doute branché sur l'autre carte \
                     graphique) : il utilise le GPU par défaut. Le WebView du système, lui, suit votre choix."
                        .into(),
                );
                self.spawn_engine(window, cx);
                return;
            },
            EngineEvent::Exited(reason) => {
                log::error!("moteur arrêté : {reason}");
                self.engine = None;
                self.engine_task = None;
                // Un échec annoncé par le moteur est plus parlant que la fermeture qui suit.
                if !matches!(self.engine_state, EngineState::Failed(_)) {
                    self.engine_state = EngineState::Failed(reason);
                }
                self.sent_bounds = None;
                for tab in &mut self.tabs {
                    tab.in_engine = false;
                    tab.loading = false;
                }
                self.fail_pending("le moteur s'est arrêté", cx);
                cx.notify();
                return;
            },
        };
        match msg {
            EngineMsg::Hello { .. } => {},
            EngineMsg::Failed { reason } => {
                log::error!("le moteur n'a pas démarré : {reason}");
                self.engine_state = EngineState::Failed(reason);
            },
            EngineMsg::Ready { gpu, engine, native_ui } => {
                self.engine_state = EngineState::Ready;
                self.engine_gpu = (!gpu.is_empty()).then_some(gpu);
                self.engine_name = (!engine.is_empty()).then_some(engine);
                self.native_ui = native_ui;
                if native_ui {
                    // Les outils intégrés au moteur remplacent l'inspecteur.
                    self.close_inspector(cx);
                }
                self.send(ShellMsg::SetColorScheme { dark: Theme::get(cx).dark });
                self.send_engine_options();
                self.send_adblock_settings();
                self.sent_occlusion.clear();
                self.sync_occlusion();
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
                let host_changed = host_of(&self.tabs[index].url) != host_of(&url);
                self.tabs[index].url = url.clone();
                if host_changed {
                    // Les demandes de l'ancien site n'ont plus lieu d'être.
                    self.drop_permission_prompts(id);
                    // Chaque site retrouve son zoom.
                    let zoom = self.zoom_for_url(&url);
                    self.apply_zoom(index, zoom, false);
                }
                if is_web_url(&url) && !self.is_private() {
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
                if !title.is_empty() && is_web_url(&url) && !self.is_private() {
                    self.with_store(|store| store.set_history_title(&url, &title));
                }
                self.tabs[index].title = title;
            },
            EngineMsg::LoadStateChanged { id, state } if state == LoadState::Complete
                && self.mode == (Mode::Viewer { print: true })
                && self.tabs.get(self.active).is_some_and(|tab| tab.id == id) =>
            {
                // Fenêtre ouverte pour imprimer : une seule fois.
                self.mode = Mode::Viewer { print: false };
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].loading = false;
                }
                self.send(ShellMsg::Print { id });
            },
            EngineMsg::LoadStateChanged { id, state } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].loading = state != LoadState::Complete;
                    if state == LoadState::Started {
                        self.tabs[index].blocked_hosts.clear();
                    }
                }
                // Page chargée ou rechargée : les surlignages sont à refaire.
                if state == LoadState::Complete && self.find.as_ref().is_some_and(|find| find.tab == id) {
                    self.refresh_find(cx);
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
            EngineMsg::TabOpened { id, opener, background } => {
                let position = self.index_of(opener).map_or(self.tabs.len(), |index| index + 1);
                let mut tab = Tab::web(id, String::new());
                tab.in_engine = true;
                self.tabs.insert(position, tab);
                if position <= self.active {
                    self.active += 1;
                }
                if background {
                    self.save_session(false);
                } else {
                    self.activate(position, window, cx);
                }
            },
            EngineMsg::TabClosed { id } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].in_engine = false;
                    self.close_tab(index, window, cx);
                }
            },
            EngineMsg::Shortcut { shortcut } => self.on_shortcut(shortcut, window, cx),
            EngineMsg::BlockedCount { id, count, host } => {
                if let Some(index) = self.index_of(id) {
                    let tab = &mut self.tabs[index];
                    tab.blocked = count;
                    match host {
                        None => tab.blocked_hosts.clear(),
                        Some(host) => match tab.blocked_hosts.iter_mut().find(|(h, _)| *h == host) {
                            Some((_, n)) => *n += 1,
                            None => tab.blocked_hosts.push((host, 1)),
                        },
                    }
                }
            },
            EngineMsg::AdblockStatus { enabled, rules } => {
                self.adblock_rules = enabled.then_some(rules);
            },
            EngineMsg::ContentFocused => {
                // La page a pris le clavier : la barre d'adresse le perd.
                window.focus(&self.focus_handle, cx);
                self.close_suggestions(cx);
                self.close_extension_popup(cx);
            },
            EngineMsg::ContentPointerDown => {
                // Plein écran F11 : un clic dans la page range les barres.
                self.chrome_revealed = false;
                self.close_overlay(cx);
                self.close_suggestions(cx);
                self.close_extension_popup(cx);
            },
            EngineMsg::Favicon { id, png } => self.on_favicon(id, png),
            EngineMsg::PageMenu { id, x, y, items, link_url, image_url, .. } => {
                if self.index_of(id) != Some(self.active) {
                    self.send(ShellMsg::PageMenuResult { action: None });
                    return;
                }
                let position = self.content_point(x, y, window);
                let menu = overlay::PageMenu { tab: id, items, link_url, image_url, x, y };
                self.open_overlay(overlay::OverlayKind::Page(menu), position, gpui::Anchor::TopLeft, cx);
            },
            EngineMsg::SelectPopup { id, rect, options, selected, multiple } => {
                if self.index_of(id) != Some(self.active) {
                    self.send(ShellMsg::SelectResult { selected: None });
                    return;
                }
                let scale = window.scale_factor();
                let position = self.content_point(rect.x, rect.y + rect.height as i32, window);
                let width = gpui::px(rect.width as f32 / scale).max(gpui::px(160.));
                let popup = overlay::SelectPopup { options, selected, multiple, width };
                self.open_overlay(overlay::OverlayKind::Select(popup), position, gpui::Anchor::TopLeft, cx);
            },
            EngineMsg::Dialog { id, kind, message, default } => {
                self.show_page_dialog(id, kind, message, default, window, cx);
            },
            EngineMsg::FilePicker { multiple, directory, .. } => self.pick_files(multiple, directory, cx),
            EngineMsg::HideControl { .. } => {
                // La page a retiré sa commande : on ferme sans répondre.
                if matches!(
                    self.overlay.as_ref().map(|o| &o.kind),
                    Some(overlay::OverlayKind::Page(_) | overlay::OverlayKind::Select(_))
                ) {
                    self.overlay = None;
                    self.overlay_rect.set(None);
                    self.sync_occlusion();
                }
                if self.page_dialog.take().is_some() {
                    self.sync_content();
                }
            },
            EngineMsg::Console { id, level, message } => {
                self.on_console_message(id, &level, message, cx);
                return;
            },
            EngineMsg::Request { id, url, method, kind, main_frame, blocked } => {
                self.on_network_request(id, inspector::NetRow { method, kind, url, blocked }, main_frame, cx);
                return;
            },
            EngineMsg::CloseRequested => {
                if self.should_close(window, cx) {
                    window.remove_window();
                }
            },
            EngineMsg::Crashed { id, reason } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].crashed = Some(reason);
                    self.tabs[index].loading = false;
                    self.sync_content();
                }
            },
            EngineMsg::EvalResult { request, result } => {
                self.on_engine_result(request, result, window, cx)
            },
            EngineMsg::ScreenshotResult { request, result } => {
                self.on_engine_result(request, result, window, cx)
            },
            EngineMsg::PermissionRequest { id, request, origin, kind } => {
                self.on_permission_request(id, request, origin, kind, cx);
            },
            EngineMsg::Audible { id, playing, muted } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].audible = playing;
                    self.tabs[index].muted = muted;
                }
            },
            EngineMsg::ZoomChanged { id, zoom } => {
                // Ctrl+molette dans la page (WebView du système).
                if let Some(index) = self.index_of(id)
                    && (self.tabs[index].zoom - zoom).abs() > 0.001
                {
                    self.tabs[index].zoom = zoom;
                    self.remember_zoom(index);
                }
            },
            EngineMsg::PageFullscreen { id, fullscreen } => {
                if self.index_of(id) == Some(self.active) {
                    self.set_page_fullscreen(fullscreen, window, cx);
                } else if fullscreen {
                    // Seule la page affichée peut passer en plein écran.
                    self.send(ShellMsg::ExitPageFullscreen { id });
                }
            },
            EngineMsg::OpenPdf { url, .. } => {
                // Servo n'affiche pas les PDF : lecteur du WebView du système.
                crate::open_viewer_window(url, false, cx);
            },
            EngineMsg::ExtensionLoaded { folder, runtime_id } => {
                self.extensions.runtime_ids.insert(folder, runtime_id);
            },
            EngineMsg::Download { url, referrer, cookies, user_agent, filename, .. } => {
                // Bouton « Ajouter à Chrome » du Chrome Web Store : WebView2 redirige
                // le CRX vers `permanently-removed.invalid` ; on l'installe nous-mêmes.
                if let Some(id) = crate::extensions::store_id_from_crx_download_url(&url) {
                    self.install_extension_from_store(id, cx);
                    self.show_page(InternalPage::Extensions, window, cx);
                } else {
                    self.start_download(
                        titanfox_downloads::HttpRequest { url, referrer, cookies, user_agent, filename, dir: None },
                        window,
                        cx,
                    );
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
            Shortcut::Escape => {
                self.close_extension_popup(cx);
                self.close_find(cx);
            },
            Shortcut::Find => self.open_find(window, cx),
            Shortcut::FindNext => self.find_step(1, window, cx),
            Shortcut::FindPrevious => self.find_step(-1, window, cx),
            Shortcut::Fullscreen => self.toggle_fullscreen(window, cx),
            Shortcut::DevTools => self.toggle_inspector(window, cx),
            Shortcut::ToggleBookmarksBar => self.toggle_bookmarks_bar(cx),
            Shortcut::NewPrivateWindow => crate::open_private_window(Vec::new(), cx),
            Shortcut::Print => self.print(cx),
            Shortcut::ShowDownloads => self.show_downloads(window, cx),

        }
    }

    // --- Impression ---------------------------------------------------------

    /// Ctrl+P : boîte d'impression du WebView du système. Avec Servo, la page
    /// s'ouvre dans une fenêtre du WebView du système, qui imprime.
    fn print(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_web_tab() else { return };
        let (id, url) = (tab.id, tab.url.clone());
        let system = matches!(self.mode, Mode::Viewer { .. }) || self.settings().engine == EngineKind::System;
        if system {
            self.send(ShellMsg::Print { id });
        } else if is_web_url(&url) || url.starts_with("file:") {
            self.notice = Some("Servo ne sait pas encore imprimer : la page s'ouvre avec le WebView du système.".into());
            crate::open_viewer_window(url, true, cx);
            cx.notify();
        }
    }

    // --- Plein écran ------------------------------------------------------

    /// F11 : plein écran du navigateur, ou sortie de tout plein écran.
    fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.fullscreen {
            None => {
                self.fullscreen = Some(Fullscreen::Browser);
                self.chrome_revealed = false;
                if !window.is_fullscreen() {
                    window.toggle_fullscreen();
                }
            },
            Some(Fullscreen::Page) => {
                if let Some(tab) = self.tabs.get(self.active) {
                    self.send(ShellMsg::ExitPageFullscreen { id: tab.id });
                }
                self.exit_fullscreen(window);
            },
            Some(Fullscreen::Browser) => self.exit_fullscreen(window),
        }
        self.close_overlay(cx);
        cx.notify();
    }

    fn exit_fullscreen(&mut self, window: &mut Window) {
        self.fullscreen = None;
        self.chrome_revealed = false;
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    /// La page affichée entre dans son plein écran (vidéo) ou en sort.
    fn set_page_fullscreen(&mut self, fullscreen: bool, window: &mut Window, cx: &mut Context<Self>) {
        if fullscreen {
            self.fullscreen = Some(Fullscreen::Page);
            self.close_overlay(cx);
            if !window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        } else if self.fullscreen == Some(Fullscreen::Page) {
            self.exit_fullscreen(window);
        }
        cx.notify();
    }

    // --- Données ---------------------------------------------------------

    /// Exécute une opération sur la base ; une erreur est consignée, pas fatale.
    fn with_store(&self, operation: impl FnOnce(&Store) -> anyhow::Result<()>) {
        if let Some(store) = &self.store
            && let Err(error) = operation(store)
        {
            log::error!("base de données : {error:#}");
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
                store.bookmarks(&query, 2000).map(|entries| self.page_data.bookmarks = entries)
            },
            InternalPage::Settings => {
                self.page_data.cache = store.cache_usage();
                store.apps().map(|apps| self.page_data.apps = apps)
            },
            InternalPage::Updates | InternalPage::Downloads => Ok(()),
            InternalPage::Extensions => {
                self.refresh_extensions();
                Ok(())
            },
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
            // Rangé dans le dossier de la barre : il y apparaît aussitôt.
            let folder = self.bar_folder();
            self.with_store(|store| store.add_bookmark(&url, &title, &folder, now()));
        }
        self.refresh_bar(cx);
    }

    // --- Icônes des sites --------------------------------------------------

    fn on_favicon(&mut self, id: TabId, png: Option<String>) {
        let Some(index) = self.index_of(id) else { return };
        let bytes = png.and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok());
        let image = bytes.as_ref().map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone())));
        self.tabs[index].favicon = image.clone();
        // L'icône d'un document (PDF…) n'est pas celle du site.
        let document = url::Url::parse(&self.tabs[index].url)
            .is_ok_and(|url| url.path().to_ascii_lowercase().ends_with(".pdf"));
        if let (Some(host), Some(bytes)) = (host_of(&self.tabs[index].url), bytes)
            && !document
        {
            if !self.is_private() {
                self.with_store(|store| store.set_favicon(&host, &bytes, now()));
            }
            self.favicons.insert(host, image);
        }
    }

    /// Icône connue pour une adresse (base, puis cache en mémoire).
    fn favicon_for(&mut self, url: &str) -> Option<Arc<Image>> {
        let host = host_of(url)?;
        if let Some(cached) = self.favicons.get(&host) {
            return cached.clone();
        }
        let image = self
            .store
            .as_ref()
            .and_then(|store| store.favicon(&host).ok().flatten())
            .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        self.favicons.insert(host, image.clone());
        image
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

    /// Ouvre une adresse dans un onglet placé après l'onglet actif, sans l'afficher.
    fn open_url_in_background_tab(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(Destination::Url(url)) = omnibox::resolve(&url, self.settings().search_engine) else { return };
        let id = self.allocate_tab_id();
        let at = (self.active + 1).min(self.tabs.len());
        let mut tab = Tab::web(id, url);
        tab.loading = false;
        self.tabs.insert(at, tab);
        self.ensure_in_engine(at);
        cx.notify();
    }

    /// Déplace l'onglet `from` à la place `to` ; l'onglet affiché ne change pas.
    fn move_tab(&mut self, from: usize, to: usize, _window: &mut Window, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_index(self.active, from, to);
        cx.notify();
    }

    /// Onglet lâché dans la barre : il va à la place marquée par le trait d'insertion.
    fn drop_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.dragging_tab.set(None);
        let Some(at) = self.tab_drop.take() else { return };
        let Some(from) = self.index_of(id) else { return };
        let to = if at > from { at - 1 } else { at };
        self.move_tab(from, to.min(self.tabs.len().saturating_sub(1)), window, cx);
        cx.notify();
    }

    /// Détache un onglet dans une nouvelle fenêtre du navigateur (glisser-déposer
    /// hors de la barre d'onglets ou menu d'onglet).
    fn detach_tab(&mut self, id: TabId, origin_px: Option<(i32, i32)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_app() || self.tabs.len() <= 1 {
            return;
        }
        let Some(index) = self.index_of(id) else { return };
        let target_url = match &self.tabs[index].content {
            TabContent::Web => self.tabs[index].url.clone(),
            TabContent::Page(page) => page.url().to_owned(),
        };
        let urls = if target_url.is_empty() { Vec::new() } else { vec![target_url] };
        let scale = window.scale_factor();
        self.close_tab(index, window, cx);
        if self.is_private() {
            crate::open_private_window(urls, cx);
        } else {
            crate::open_detached_window(urls, origin_px, scale, cx);
        }
    }

    fn duplicate_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let (content, url, zoom) = {
            let source = &self.tabs[index];
            (source.content.clone(), source.url.clone(), source.zoom)
        };
        let new_id = self.allocate_tab_id();
        let mut copy = match content {
            TabContent::Web => Tab::web(new_id, url),
            TabContent::Page(page) => Tab::page(new_id, page),
        };
        copy.zoom = zoom;
        self.tabs.insert(index + 1, copy);
        if index < self.active {
            self.active += 1;
        }
        self.activate(index + 1, window, cx);
    }

    /// Coupe ou rétablit le son d'un onglet.
    fn toggle_mute(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let tab = &mut self.tabs[index];
        tab.muted = !tab.muted;
        let muted = tab.muted;
        log::info!("onglet {id} : son {}", if muted { "coupé" } else { "rétabli" });
        if tab.in_engine {
            self.send(ShellMsg::SetMuted { id, muted });
        }
        cx.notify();
    }

    fn reload_tab(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        if index == self.active {
            self.reload(cx);
        } else if self.tabs[index].in_engine {
            self.send(ShellMsg::Reload { id });
        }
    }

    fn close_other_tabs(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let others: Vec<TabId> = self.tabs.iter().map(|t| t.id).filter(|t| *t != id).collect();
        for other in others {
            self.close_tab_id(other, window, cx);
        }
    }

    fn close_tabs_right(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let right: Vec<TabId> = self.tabs[index + 1..].iter().map(|t| t.id).collect();
        for other in right {
            self.close_tab_id(other, window, cx);
        }
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if let Some(previous) = self.tabs.get_mut(self.active) {
            previous.last_active = Instant::now();
        }
        if self.find.as_ref().is_some_and(|find| Some(find.tab) != self.tabs.get(index).map(|tab| tab.id)) {
            self.close_find(cx);
        }
        if index != self.active {
            self.close_extension_popup(cx);
        }
        if self.fullscreen == Some(Fullscreen::Page) && index != self.active {
            let id = self.tabs[self.active].id;
            self.send(ShellMsg::ExitPageFullscreen { id });
            self.exit_fullscreen(window);
        }
        self.active = index;
        self.tabs[index].last_active = Instant::now();
        self.confirm_clear_history = false;
        self.notice = None;
        self.close_overlay(cx);
        self.close_suggestions(cx);
        self.retarget_inspector(window, cx);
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
        if is_new_tab && self.visible {
            // Focus immédiat sur la barre de recherche / d'adresse (avec autocomplétion).
            self.focus_address_bar(window, cx);
        } else {
            self.focus_content(window, cx);
        }
        self.update_window_title(window);
        cx.notify();
    }

    /// Titre de la fenêtre (barre des tâches, Alt+Tab) : celui de l'onglet actif.
    fn update_window_title(&self, window: &mut Window) {
        let title = match (&self.mode, self.tabs.get(self.active)) {
            (Mode::App(app), _) => app.name.clone(),
            (Mode::Main | Mode::Window, Some(tab)) => format!("{} — TitanFox", tab.display_title()),
            (Mode::Private, Some(tab)) => format!("{} — Navigation privée — TitanFox", tab.display_title()),
            (Mode::Viewer { .. }, Some(tab)) => format!("{} — TitanFox", tab.display_title()),
            (_, None) => "TitanFox".into(),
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
        if matches!(self.mode, Mode::App(_) | Mode::Window) && self.tabs.len() == 1 {
            // Fermer le dernier onglet d'une application ou d'une fenêtre détachée ferme sa fenêtre.
            window.remove_window();
            return;
        }
        let tab = self.tabs.remove(index);
        self.drop_permission_prompts(tab.id);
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
            self.active = 0;
            self.activate(0, window, cx);
        } else if index == self.active {
            self.active = index.min(self.tabs.len() - 1);
            self.activate(self.active, window, cx);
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
                    // L'adresse est déjà à jour : UrlChanged ne verra pas le
                    // changement de site, le zoom du site est appliqué ici.
                    let zoom = self.zoom_for_url(&url);
                    self.apply_zoom(index, zoom, false);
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

    /// `Some(true)` : agrandir ; `Some(false)` : réduire ; `None` : zoom par défaut.
    fn zoom(&mut self, direction: Option<bool>, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(tab) = self.tabs.get(index).filter(|tab| tab.is_web()) else { return };
        let zoom = direction.map_or(self.settings().default_zoom, |increase| step_zoom(tab.zoom, increase));
        self.apply_zoom(index, zoom, true);
        cx.notify();
    }

    /// Zoom d'une adresse : celui retenu pour son site, sinon le zoom par défaut.
    fn zoom_for_url(&self, url: &str) -> f32 {
        let settings = self.settings();
        let remembered = settings
            .zoom_per_site
            .then(|| host_of(url))
            .flatten()
            .and_then(|host| self.store.as_ref()?.site_zoom(&host).ok().flatten());
        remembered.unwrap_or(settings.default_zoom)
    }

    /// Change le zoom d'un onglet ; `remember` : il devient celui du site.
    fn apply_zoom(&mut self, index: usize, zoom: f32, remember: bool) {
        let Some(tab) = self.tabs.get_mut(index) else { return };
        let changed = (tab.zoom - zoom).abs() > 0.001;
        tab.zoom = zoom;
        let (id, in_engine) = (tab.id, tab.in_engine);
        if changed && in_engine {
            self.send(ShellMsg::SetZoom { id, zoom });
        }
        if remember {
            self.remember_zoom(index);
        }
    }

    /// Enregistre le zoom de l'onglet pour son site (rien s'il vaut le zoom par défaut).
    fn remember_zoom(&self, index: usize) {
        let settings = self.settings();
        let Some(tab) = self.tabs.get(index) else { return };
        if self.is_private() {
            return;
        }
        let Some(host) = host_of(&tab.url).filter(|_| settings.zoom_per_site && is_web_url(&tab.url)) else { return };
        let zoom = ((tab.zoom - settings.default_zoom).abs() > 0.001).then_some(tab.zoom);
        self.with_store(|store| store.set_site_zoom(&host, zoom));
    }

    /// Le zoom par défaut ou la mémorisation ont changé : les onglets suivent.
    fn refresh_zooms(&mut self) {
        for index in 0..self.tabs.len() {
            if self.tabs[index].is_web() {
                let zoom = self.zoom_for_url(&self.tabs[index].url.clone());
                self.apply_zoom(index, zoom, false);
            }
        }
    }

    // --- Focus et barre d'adresse ----------------------------------------

    fn focus_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_app() {
            return;
        }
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
            TextInputEvent::Submit(text) => self.submit_address(text.clone(), window, cx),
            TextInputEvent::Cancel => {
                if self.suggest.open {
                    // Premier Échap : la liste se ferme et la saisie revient.
                    let typed = self.suggest.typed.clone();
                    self.close_suggestions(cx);
                    self.address.update(cx, |input, cx| input.set_text(typed, cx));
                    return;
                }
                let url = omnibox::display_url(&self.tabs[self.active].url).to_owned();
                self.address.update(cx, |input, cx| input.set_text(url, cx));
                self.focus_content(window, cx);
            },
            TextInputEvent::Blurred => {
                self.close_suggestions(cx);
                let url = omnibox::display_url(&self.tabs[self.active].url).to_owned();
                self.address.update(cx, |input, cx| input.set_text(url, cx));
            },
            TextInputEvent::Changed(text) => self.on_address_typed(text.clone(), window, cx),
            TextInputEvent::Up => self.move_suggestion(false, cx),
            TextInputEvent::Down => self.move_suggestion(true, cx),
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
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                if !this.is_app() {
                    this.new_tab(window, cx)
                }
            }))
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
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .on_action(cx.listener(|this, _: &ToggleBookmarksBar, _, cx| this.toggle_bookmarks_bar(cx)))
            .on_action(cx.listener(|this, _: &ToggleInspector, window, cx| this.toggle_inspector(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, window, cx| this.toggle_fullscreen(window, cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.on_shortcut(Shortcut::Find, window, cx)))
            .on_action(cx.listener(|this, _: &FindNext, window, cx| this.on_shortcut(Shortcut::FindNext, window, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| {
                this.on_shortcut(Shortcut::FindPrevious, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Print, window, cx| this.on_shortcut(Shortcut::Print, window, cx)))
            .on_action(cx.listener(|this, _: &NewPrivateWindow, window, cx| {
                this.on_shortcut(Shortcut::NewPrivateWindow, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowDownloads, window, cx| {
                this.on_shortcut(Shortcut::ShowDownloads, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, _, cx| {
                this.close_overlay(cx);
                if let Some(inspector) = this.inspector.as_mut() {
                    inspector.picking = false;
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| this.drag_inspector(event, cx)))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.inspector_drag {
                        this.inspector_drag = false;
                        this.settings.save();
                        cx.notify();
                    }
                }),
            )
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
    fn restored_tabs_start_hibernated() {
        let saved = SessionTab {
            url: "https://a.test/".into(),
            title: "A".into(),
            active: false,
            hibernated: false,
            zoom: 1.5,
            keep_awake: false,
        };
        let tab = Tab::restored(7, &saved);
        assert!(tab.is_web() && tab.hibernated && !tab.loading);
        assert_eq!((tab.title.as_str(), tab.zoom), ("A", 1.5));
        // Un onglet à garder éveillé se recharge dès le démarrage.
        let awake = Tab::restored(9, &SessionTab { keep_awake: true, ..saved.clone() });
        assert!(awake.keep_awake && !awake.hibernated);
        let page = Tab::restored(8, &SessionTab { url: "titanfox://history".into(), ..saved });
        assert_eq!(page.content, TabContent::Page(InternalPage::History));
    }

    #[test]
    fn moving_a_tab_keeps_the_others_in_order() {
        // Simulation sur une liste : chaque index suit son onglet.
        for (from, to) in [(0, 3), (3, 0), (1, 2), (2, 1), (4, 4)] {
            let mut tabs: Vec<usize> = (0..5).collect();
            let moved = tabs.remove(from);
            tabs.insert(to, moved);
            for original in 0..5 {
                assert_eq!(tabs[moved_index(original, from, to)], original, "{from}->{to}, onglet {original}");
            }
        }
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
