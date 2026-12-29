//! Une fenêtre de TitanFox : le navigateur, ou une application web
//! installée. Onglets, navigation, liaison avec le moteur.

mod bookmark_editor;
mod bookmarks_bar;
pub(crate) mod chrome;
mod dark_mode;
mod db;
mod dev_log;
mod dialogs;
mod extensions_page;
mod downloads;
mod edge;
mod media_session;
mod find;
mod groups;
mod home_page;
mod inspector;
mod inspector_js;
mod install;
mod menus;
mod omnibox_ui;
mod overlay;
mod page_capture;
mod pages;
mod network_page;
mod permissions;
mod profiles_ui;
mod search_settings;
mod session;
mod settings_page;
mod side_panel;
mod sleep;
mod sync_ui;
mod tools;
mod updates_page;
mod hover_card;
mod optimize;
mod split;
mod user_filters;
mod windows_menu;
mod addons;
mod blocked_windows;
mod web_apps;
mod reader;
mod translate;
mod mcp_settings;
mod forms_page;
mod forms_ui;
mod passwords_page;
mod passwords_ui;

pub(crate) use session::windows_to_restore;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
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
use crate::store::{Bookmark, CacheUsage, HistoryEntry, InstalledApp, SessionGroup, SessionTab, Store};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{BASELINE_SEED, ColorSource, Theme, ThemeMode, ThemeSpec};

pub use self::groups::TabTransfer;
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
        HardReload,
        ToggleEdge,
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
        OpenFile,
        NewPrivateWindow,
        ShowDownloads,
        ToggleReader,
    ]
);

/// Raccourcis du navigateur quand le focus est dans l'interface. Quand il
/// est dans la page, le moteur reconnaît les mêmes et les signale par
/// [`EngineMsg::Shortcut`].
pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    // « secondary » : Commande sur macOS, Ctrl ailleurs.
    let bindings: [(&str, Box<dyn Action>); 50] = [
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
        ("secondary-shift-r", Box::new(HardReload)),
        ("secondary-f5", Box::new(HardReload)),
        ("shift-f5", Box::new(HardReload)),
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
        ("secondary-o", Box::new(OpenFile)),
        ("secondary-shift-n", Box::new(NewPrivateWindow)),
        ("secondary-j", Box::new(ShowDownloads)),
        ("f9", Box::new(ToggleReader)),
        // Macs seulement (sans effet ailleurs).
        ("ctrl-cmd-e", Box::new(ToggleEdge)),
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

/// Clé (valeurs de la base) : dernière sortie de TitanFox, en secondes Unix.
const SESSION_EXIT_AT: &str = "session.exit_at";

/// Secondes Unix.
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Clé unique de la session d'une fenêtre.
fn new_session_key() -> String {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("w{nanos:x}{:x}", COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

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
/// Place de la fenêtre à l'écran (taille de restauration si elle est agrandie).
fn window_geometry(window: &Window) -> crate::store::WindowGeometry {
    let (bounds, maximized) = match window.window_bounds() {
        gpui::WindowBounds::Windowed(bounds) => (bounds, false),
        gpui::WindowBounds::Maximized(bounds) | gpui::WindowBounds::Fullscreen(bounds) => (bounds, true),
    };
    crate::store::WindowGeometry {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
        maximized,
    }
}

pub(crate) fn gpu_name(gpu: GpuPreference) -> &'static str {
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

/// Extrait la couleur dominante vive d'une icône PNG (favicon) pour colorer l'onglet.
/// Renvoie `None` si l'icône est purement monochrome (noir/blanc/gris) afin de laisser
/// la main à la couleur du site en secours.
fn dominant_favicon_color(bytes: &[u8]) -> Option<u32> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    // 4 bits par canal (4096 paniers max), conserve les sommes exactes (r, g, b, count).
    let mut buckets: HashMap<u16, (u64, u64, u64, u32)> = HashMap::new();
    for px in img.pixels() {
        let [r, g, b, a] = px.0;
        if a < 160 {
            continue;
        }
        let max = r.max(g).max(b) as f32;
        let min = r.min(g).min(b) as f32;
        let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
        let lum = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
        // Ignore le blanc/noir/gris neutre pour privilégier la vraie couleur de marque du logo.
        if sat < 0.22 || !(0.08..=0.94).contains(&lum) {
            continue;
        }
        let key = (((r as u16) >> 4) << 8) | (((g as u16) >> 4) << 4) | ((b as u16) >> 4);
        let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += u64::from(r);
        entry.1 += u64::from(g);
        entry.2 += u64::from(b);
        entry.3 += 1;
    }
    let best = buckets.into_values().max_by(|a, b| {
        let score = |&(sr, sg, sb, n): &(u64, u64, u64, u32)| -> f64 {
            let nf = f64::from(n);
            let r = sr as f64 / nf;
            let g = sg as f64 / nf;
            let bl = sb as f64 / nf;
            let max = r.max(g).max(bl);
            let min = r.min(g).min(bl);
            let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
            nf * (0.5 + 3.5 * sat * sat)
        };
        score(a).total_cmp(&score(b))
    })?;
    let n = u64::from(best.3.max(1));
    let r = (best.0 / n).min(255) as u32;
    let g = (best.1 / n).min(255) as u32;
    let b = (best.2 / n).min(255) as u32;
    Some((r << 16) | (g << 8) | b)
}

/// Cible d'un glisser-déposer d'onglet(s) ou de groupe dans la barre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TabDrop {
    /// Insertion à l'indice `0..=tabs.len()`.
    At(usize),
    /// Dépôt direct sur la pastille d'un groupe existant.
    IntoGroup(groups::GroupId),
}

/// Ce qui est en cours de glisser-déposer depuis la barre d'onglets.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum DragPayload {
    /// Un ou plusieurs onglets sélectionnés.
    Tabs(Vec<TabId>),
    /// Un groupe entier (et tous ses onglets).
    Group(groups::GroupId),
}

/// Emplacement mesuré d'un onglet ou d'une pastille de groupe dans la barre.
#[derive(Clone, Copy, Debug)]
pub(super) struct TabSlotRect {
    /// Indice de l'onglet (ou du premier onglet du groupe).
    pub index: usize,
    /// Si `Some`, cet élément est l'en-tête du groupe indiqué.
    pub group_header: Option<groups::GroupId>,
    pub bounds: Bounds<Pixels>,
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

/// Page qui ne répond plus : ce qu'en sait l'utilisateur.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Frozen {
    #[default]
    No,
    /// TitanFox le dit à la place de la page.
    Shown,
    /// L'utilisateur a choisi d'attendre, depuis ce moment.
    Waiting(Instant),
}

/// Après « Attendre », la question revient au bout de ce temps.
const FROZEN_REMINDER: std::time::Duration = std::time::Duration::from_secs(30);

impl Frozen {
    /// Nouvelle du moteur : la page est-elle figée ?
    fn update(self, frozen: bool) -> Self {
        match self {
            _ if !frozen => Self::No,
            Self::Waiting(since) if since.elapsed() < FROZEN_REMINDER => self,
            _ => Self::Shown,
        }
    }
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
    /// Certificat refusé, accepté par l'utilisateur : page non sécurisée.
    certificate_accepted: bool,
    /// La page ne répond plus.
    frozen: Frozen,
    /// Icône du site.
    favicon: Option<Arc<Image>>,
    /// Domaines bloqués sur la page, avec leur nombre de requêtes.
    blocked_hosts: Vec<(String, u32)>,
    /// Fenêtres et onglets que la page a voulu ouvrir et qui ont été refusés.
    blocked_windows: Vec<String>,
    /// Jamais mis en veille (menu de l'onglet).
    keep_awake: bool,
    /// La page joue du son.
    audible: bool,
    /// Son coupé par l'utilisateur.
    muted: bool,
    /// Groupe d'onglets auquel appartient cet onglet.
    group: Option<groups::GroupId>,
    /// Couleur déclarée par le manifeste PWA (`<link rel="manifest">`).
    pwa_theme_color: Option<u32>,
    /// Couleur dominante extraite du favicon de l'onglet.
    favicon_color: Option<u32>,
    /// Couleur extraite de la page (`theme-color` ou en-tête) en secours.
    theme_color: Option<u32>,
    /// Dernier statut rapporté par le module Mode sombre sur cet onglet.
    dark_report: Option<dark_mode::TabDarkReport>,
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
            certificate_accepted: false,
            frozen: Frozen::No,
            favicon: None,
            blocked_hosts: Vec::new(),
            blocked_windows: Vec::new(),
            keep_awake: false,
            audible: false,
            muted: false,
            group: None,
            pwa_theme_color: None,
            favicon_color: None,
            theme_color: None,
            dark_report: None,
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
        let mut tab = match InternalPage::from_url(&saved.url) {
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
        };
        tab.group = saved.group_id;
        tab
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
    /// Réglages en vigueur quand des addons en imposent certains.
    effective_settings: Option<Settings>,
    addons: addons::AddonsState,
    store: Option<Store>,
    /// Fils de fond de la base : écritures fréquentes en file, recherches de
    /// la barre d'adresse (voir `db`).
    db: db::Db,
    /// Veille des onglets : état des pages, défilement à rétablir (voir `sleep`).
    sleep: sleep::SleepState,

    engine: Option<Engine>,
    engine_state: EngineState,
    /// Pages du moteur WebKit (macOS), confiées à GPUI et affichées comme
    /// éléments dans la zone de contenu.
    #[cfg(target_os = "macos")]
    native_pages: HashMap<TabId, gpui::NativeView>,
    /// macOS : hauteur donnée aux boutons de la fenêtre, pour ne la changer
    /// qu'avec la disposition des barres.
    #[cfg(target_os = "macos")]
    mac_window_buttons_top: std::cell::Cell<Option<Pixels>>,
    /// macOS : la page active doit prendre le clavier dès que GPUI l'a
    /// (une page tout juste créée ne lui est confiée qu'à l'image suivante).
    #[cfg(target_os = "macos")]
    focus_native_page: bool,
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
    /// Groupes d'onglets ouverts dans cette fenêtre.
    groups: Vec<groups::TabGroup>,
    next_group_id: groups::GroupId,
    /// Champ de saisie de l'éditeur de groupe ouvert.
    group_editor_input: Option<Entity<TextInput>>,
    group_editor_sub: Option<Subscription>,
    /// Sélection multiple d'onglets (Ctrl+clic / Maj+clic) ; vide hors sélection multiple.
    selected_tabs: HashSet<TabId>,
    /// Onglet d'ancrage pour la sélection de plage (Maj+clic).
    selection_anchor: Option<TabId>,

    address: Entity<TextInput>,
    page_search: Entity<TextInput>,
    new_tab_search: Entity<TextInput>,
    /// Applications web installées (accueil, barre de recherche).
    web_apps: Vec<web_apps::WebApp>,
    settings_search: Entity<TextInput>,
    /// Adresse d'une liste de filtres à ajouter (réglages du bloqueur).
    filter_list_input: Entity<TextInput>,
    addon_catalogue_input: Entity<TextInput>,
    /// Nouvelle règle de « Mes filtres ».
    user_filter_input: Entity<TextInput>,
    mcp_settings: mcp_settings::McpSettings,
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
    /// Onglet où le sélecteur d'éléments a été lancé (« Masquer un élément »).
    picking: Option<TabId>,

    /// Session telle qu'enregistrée la dernière fois.
    saved_session: (Vec<SessionTab>, Vec<SessionGroup>),
    /// Fenêtre du navigateur (principale ou autre) : clé de sa session et
    /// ordre d'ouverture. Absente pour les fenêtres privées, d'application…
    pub(super) session_key: Option<String>,
    pub(super) session_position: i64,
    /// Les onglets viennent d'une session rouverte.
    session_restored: bool,
    /// Tâche périodique : enregistrement de la session, mise en veille.
    _tick: Option<Task<()>>,

    /// Requêtes envoyées au moteur dont on attend la réponse.
    pending: HashMap<u64, tools::Pending>,
    next_request: u64,
    /// Onglets pilotés par un assistant, et depuis quand.
    mcp_driven: HashMap<TabId, Instant>,
    /// Onglets recréés dans le moteur : ce que le serveur MCP savait de leur
    /// page ne vaut plus rien.
    mcp_renewed: HashSet<TabId>,

    update: UpdateStatus,
    update_task: Option<Task<()>>,
    /// Versions plus récentes trouvées à la dernière recherche (gardées
    /// pendant le téléchargement, pour leurs notes).
    update_releases: Vec<crate::update::Release>,
    /// Notification de mise à jour, en haut à droite.
    update_toast: Option<updates_page::UpdateToast>,
    update_toast_rect: Rc<Cell<Option<Rect>>>,
    /// Recherche périodique des mises à jour (fenêtre principale).
    _update_poll: Option<Task<()>>,
    install: Option<install::InstallDialog>,

    /// Menu ou panneau flottant ouvert.
    overlay: Option<overlay::Overlay>,
    overlay_rect: Rc<Cell<Option<Rect>>>,
    last_overlay_close: Option<(overlay::Tag, Instant)>,
    /// Liste de suggestions sous la barre d'adresse.
    suggest: omnibox_ui::SuggestState,
    suggest_rect: Rc<Cell<Option<Rect>>>,
    /// Infobulle active (découpée dans les WebViews sous-jacentes).
    tooltip_rect: Rc<Cell<Option<Rect>>>,
    /// Zones de page découpées pour laisser voir les panneaux du shell.
    sent_occlusion: Vec<Rect>,
    /// Icônes de sites déjà chargées, par nom d'hôte.
    favicons: HashMap<String, Option<Arc<Image>>>,
    /// Couleur dominante du favicon de chaque site, par nom d'hôte.
    favicon_colors: HashMap<String, Option<u32>>,
    bar: bookmarks_bar::BarState,
    page_dialog: Option<dialogs::PageDialog>,
    /// Vidéos demandées au nom du compte YouTube de l'utilisateur.
    media_session: media_session::MediaSessionState,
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
    /// Glisser-déposer d'onglets : place d'insertion locale dans la barre.
    tab_drop: Option<TabDrop>,
    /// Glisser-déposer provenant d'une autre fenêtre TitanFox survolant celle-ci.
    external_tab_drop: Option<TabDrop>,
    /// Onglets ou groupe actuellement saisis en glisser-déposer.
    dragging_payload: Rc<RefCell<Option<DragPayload>>>,
    /// Positions mesurées des onglets et en-têtes de groupes (pour dépôt inter-fenêtres).
    tab_slot_bounds: Rc<RefCell<Vec<TabSlotRect>>>,
    /// macOS : bouton enfoncé sur la barre du haut (glisser = déplacer la fenêtre).
    #[cfg(target_os = "macos")]
    title_bar_pressed: Rc<Cell<bool>>,
    /// Défilement horizontal de la barre d'onglets quand ils n'y tiennent plus.
    tab_strip_scroll: gpui::ScrollHandle,
    /// Boutons de la barre d'outils laissés au menu, faute de place.
    toolbar_hidden: Cell<usize>,
    /// Défilement de la colonne d'onglets (onglets sur le côté).
    tab_rail_scroll: gpui::ScrollHandle,
    /// Onglet amené dans la partie visible de la barre (on n'y revient qu'au
    /// changement d'onglet, pour laisser défiler librement).
    /// Onglet amené à la vue, et si les flèches prenaient alors de la place.
    tab_strip_revealed: Cell<Option<(TabId, bool)>>,
    /// Carte au survol des onglets : onglet survolé, aperçus et mesures.
    hover_cards: hover_card::HoverCards,
    /// Onglets affichés deux par deux (`split.rs`), et place mesurée des deux pages.
    splits: Vec<split::Split>,
    pane_rects: Rc<Cell<[Rect; 2]>>,
    /// Dernière répartition envoyée au moteur, et l'onglet qu'il croit actif.
    sent_beside: Option<(TabId, Rect, Rect)>,
    saved_splits: String,
    engine_active: Option<TabId>,
    /// Place de la carte au survol (découpée dans la fenêtre des pages).
    hover_card_rect: Rc<Cell<Option<Rect>>>,
    /// Avis « Onglet bloqué », sous le bouclier.
    popup_notice: Option<blocked_windows::Notice>,
    popup_notice_serial: u64,
    popup_notice_rect: Rc<Cell<Option<Rect>>>,
    /// Place du bouclier dans la barre d'outils.
    shield_bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Fermeture provoquée par le transfert du dernier onglet vers une autre fenêtre.
    closing_for_merge: bool,
    /// Fenêtre privée : son dossier WebView2 jetable (le même pour toute sa
    /// durée, moteur relancé compris), supprimé à sa fermeture.
    private_folder: Option<String>,
    /// Taille, position et état agrandi de la fenêtre (suivis à chaque
    /// changement), et ceux déjà enregistrés avec sa session.
    window_geometry: Option<crate::store::WindowGeometry>,
    saved_geometry: Option<crate::store::WindowGeometry>,
    _bounds_observer: Option<gpui::Subscription>,
    /// Glisser-déposer d'un favori dans la barre.
    bar_drop: Option<(String, bookmarks_bar::BarDrop)>,
    /// Ouverture prochaine du dossier survolé pendant un glisser-déposer.
    drag_open: Option<Task<()>>,
    /// Panneau du favori (nom, dossier), et coin de l'étoile sous lequel il s'ouvre.
    bookmark_editor: Option<bookmark_editor::BookmarkEditor>,
    star_corner: Rc<Cell<Option<gpui::Point<Pixels>>>>,
    /// Navigation privée : autorisations accordées « toujours », le temps de la fenêtre.
    private_permissions: HashMap<(String, String), bool>,
    /// Dernières décisions de notifications connues du moteur (macOS).
    sent_notice_decisions: Option<std::collections::BTreeMap<String, bool>>,
    /// Un téléchargement a été lancé : le bouton reste dans la barre d'outils.
    downloads_seen: bool,
    /// Un téléchargement s'est terminé depuis la dernière ouverture du panneau.
    downloads_fresh: bool,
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
    /// Dernière relecture des réglages synchronisés des extensions.
    extension_settings_read: Option<std::time::Instant>,
    /// Onglets initiaux en attente de la première mesure non nulle de `content_rect`
    /// (évite un premier chargement WebView2 dans une taille provisoire au démarrage à froid).
    pending_engine_tabs: bool,
    /// Panneau latéral gauche (sites et PWA épinglés).
    side_panel: side_panel::SidePanelState,
    /// État de la page d'accueil Bento Flow (météo, personnalisation, tâches).
    home: home_page::HomeState,
    /// Dernier état connu du mode sombre global (pour détecter les bascules horaires).
    dark_mode_active_cache: bool,
    /// Économie de mémoire automatique en cours (batterie, économie d'énergie).
    pub(super) power_saving: Option<crate::platform::PowerSaving>,
    /// Optimisation réseau : compte utilisé et raison d'un arrêt.
    optimizing: optimize::Optimizing,
    engine_downloads: downloads::EngineDownloads,
    edge: edge::Edge,
    page_capture: page_capture::PageCapture,
    /// Réglages › Recherche : moteur en cours d'édition.
    engine_form: Option<search_settings::EngineForm>,
    /// Mode développeur : journal des onglets.
    dev_log: dev_log::DevLog,
    /// Synchronisation : champs du compte, formulaire choisi, confirmation de suppression.
    sync_inputs: sync_ui::SyncInputs,
    /// Agent utilisateur personnalisé (réglages, moteur de rendu).
    user_agent_input: Entity<TextInput>,
    network_ui: network_page::NetworkUi,
    profiles_ui: profiles_ui::ProfilesUi,
    sync_form: sync_ui::AccountForm,
    sync_confirm_delete: bool,
    /// Mode lecture de chaque onglet.
    reader: reader::ReaderState,
    /// Traduction des pages.
    translate: translate::TranslateState,
    /// Mots de passe : liste, propositions et page de gestion.
    passwords: passwords_ui::PasswordsState,
    /// Adresses et cartes : liste, propositions et page de gestion.
    forms: forms_ui::FormsState,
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
        Self::init(mode, initial, None, None, visible, profile, window, cx)
    }

    /// Rouvre une fenêtre avec les onglets de sa session (lancement, fenêtre fermée).
    pub fn new_restored(
        mode: Mode,
        session: crate::store::WindowSession,
        visible: bool,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::init(mode, Vec::new(), None, Some(session), visible, profile, window, cx)
    }

    /// Clé de la session de cette fenêtre.
    pub fn session_key(&self) -> Option<&str> {
        self.session_key.as_deref()
    }

    /// Taille et position de la fenêtre.
    pub fn geometry(&self) -> Option<crate::store::WindowGeometry> {
        self.window_geometry
    }

    /// Une fenêtre fermée peut-elle être rouverte ?
    pub(super) fn has_closed_window(&self) -> bool {
        self.store
            .as_ref()
            .and_then(|store| store.window_sessions().ok())
            .is_some_and(|sessions| crate::store::last_closed_window(&sessions).is_some())
    }

    /// Les fenêtres de la dernière fois sont-elles rouvertes (réglage) ?
    pub fn restores_sessions(&self) -> bool {
        self.settings().restore_session
    }

    /// Ouvre une fenêtre déjà peuplée d'onglets et de groupes transférés.
    pub fn new_with_transfer(
        mode: Mode,
        transfer: TabTransfer,
        visible: bool,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::init(mode, Vec::new(), Some(transfer), None, visible, profile, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn init(
        mode: Mode,
        initial: Vec<String>,
        initial_transfer: Option<TabTransfer>,
        restored: Option<crate::store::WindowSession>,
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
        let catalogue_url = settings.settings.addons_catalogue.clone();
        let addon_catalogue_input = cx.new(|cx| {
            let mut input = TextInput::new("https://… index.json d'un catalogue", window, cx);
            input.set_text(catalogue_url, cx);
            input
        });
        let filter_list_input = cx.new(|cx| TextInput::new("https://… adresse d'une liste de filtres", window, cx));
        let user_filter_input =
            cx.new(|cx| TextInput::new("||pub.exemple.fr^   ·   exemple.fr##.bandeau   ·   ||site.fr^$document", window, cx));
        let download_input = cx.new(|cx| TextInput::new("Adresse d'un fichier ou lien magnet", window, cx));
        let extension_input =
            cx.new(|cx| TextInput::new("Adresse d'une extension du Chrome Web Store (chromewebstore.google.com/detail/…)", window, cx));
        let side_panel = side_panel::SidePanelState::new(window, cx);
        let home = home_page::HomeState::new(
            &settings.settings.home.weather_city,
            &settings.settings.home.clock_note,
            window,
            cx,
        );

        let mcp_settings = mcp_settings::McpSettings::new(settings.settings.mcp_port, window, cx);

        let subscriptions = vec![
            cx.subscribe_in(&address, window, Self::on_address_event),
            cx.subscribe_in(&new_tab_search, window, Self::on_new_tab_search_event),
            cx.subscribe_in(&page_search, window, Self::on_page_search_event),
            cx.subscribe_in(&side_panel.title_input, window, Self::on_side_panel_input_submit),
            cx.subscribe_in(&side_panel.url_input, window, Self::on_side_panel_input_submit),
            cx.subscribe_in(&home.task_input, window, Self::on_home_task_input),
            cx.subscribe_in(&home.city_input, window, Self::on_home_city_input),
            cx.subscribe_in(&home.clock_note_input, window, Self::on_home_clock_note_input),
            cx.subscribe_in(&home.shortcut_url_input, window, Self::on_home_shortcut_input),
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
            cx.subscribe_in(&addon_catalogue_input, window, |this, _, event, window, cx| {
                if matches!(event, TextInputEvent::Submit(_)) {
                    this.save_catalogue_url(window, cx);
                }
            }),
            cx.subscribe_in(&filter_list_input, window, |this, _, event, _, cx| {
                if let TextInputEvent::Submit(_) = event {
                    this.add_filter_list(cx);
                }
            }),
            cx.subscribe_in(&user_filter_input, window, |this, _, event, _, cx| {
                if let TextInputEvent::Submit(_) = event {
                    this.add_user_filter_from_input(cx);
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx)),
            cx.observe_window_activation(window, |this, window, cx| this.on_window_activation(window, cx)),
            cx.on_app_quit(|this, _| {
                // Écritures en file (visites, icônes…) avant la sortie, même
                // pour une fenêtre sans session (application web).
                this.flush_writes();
                this.save_session(true);
                async {}
            }),
        ];

        // Fermer la fenêtre du navigateur en mode arrière-plan la masque.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.should_close(window, cx)).unwrap_or(true)
        });

        let tooltip_rect: Rc<Cell<Option<Rect>>> = Rc::default();
        let gpui_win_id = window.window_handle().window_id();
        crate::ui::register_tooltip_slot(window, tooltip_rect.clone(), cx.weak_entity(), cx);
        cx.on_release(move |_, cx| crate::ui::unregister_tooltip_slot(gpui_win_id, cx)).detach();

        let device_name = match settings.settings.sync.device_name.trim() {
            "" => crate::sync::hub::default_device_name(),
            name => name.to_owned(),
        };
        let sync_inputs = sync_ui::SyncInputs::new(&settings.settings.sync.server, &device_name, window, cx);
        let user_agent_input = cx.new(|cx| {
            let mut input = TextInput::new("Mozilla/5.0 (…) …", window, cx);
            input.set_text(settings.settings.custom_user_agent.clone(), cx);
            input
        });
        let profiles_ui = profiles_ui::ProfilesUi::new(window, cx);
        let network_ui = network_page::NetworkUi::new(&settings.settings.network, window, cx);
        let user_agent_subscription = cx.subscribe_in(&user_agent_input, window, |this, _, event, _, cx| {
            if let TextInputEvent::Changed(text) | TextInputEvent::Submit(text) = event {
                let text = text.trim().to_owned();
                if this.settings().custom_user_agent != text {
                    this.update_settings(cx, |s| s.custom_user_agent = text);
                    this.send_user_agent();
                }
            }
        });
        let mut this = Self {
            mode,
            focus_handle: cx.focus_handle(),
            window_id: platform::window_id(window),
            visible,
            db: db::Db::new(&profile.database),
            sleep: sleep::SleepState::default(),
            profile,
            settings,
            store,
            engine: None,
            engine_state: EngineState::Starting,
            #[cfg(target_os = "macos")]
            native_pages: HashMap::new(),
            #[cfg(target_os = "macos")]
            mac_window_buttons_top: std::cell::Cell::new(None),
            #[cfg(target_os = "macos")]
            focus_native_page: false,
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
            groups: Vec::new(),
            next_group_id: 1,
            group_editor_input: None,
            group_editor_sub: None,
            selected_tabs: HashSet::new(),
            selection_anchor: None,
            address,
            page_search,
            new_tab_search,
            web_apps: Vec::new(),
            settings_search,
            filter_list_input,
            addon_catalogue_input,
            user_filter_input,
            mcp_settings,
            page_data: PageData::default(),
            confirm_clear_history: false,
            settings_category: 0,
            expanded: HashSet::new(),
            import: ImportState::default(),
            content_rect: Rc::default(),
            sent_bounds: None,
            gpu_names: platform::gpu_names(),
            notice: None,
            picking: None,
            saved_session: (Vec::new(), Vec::new()),
            session_key: None,
            session_position: 0,
            session_restored: false,
            _tick: None,
            pending: HashMap::new(),
            next_request: 1,
            mcp_driven: HashMap::new(),
            mcp_renewed: HashSet::new(),
            update: UpdateStatus::Idle,
            update_task: None,
            update_releases: Vec::new(),
            update_toast: None,
            update_toast_rect: Rc::default(),
            _update_poll: None,
            install: None,
            overlay: None,
            overlay_rect: Rc::default(),
            last_overlay_close: None,
            suggest: omnibox_ui::SuggestState::default(),
            suggest_rect: Rc::default(),
            tooltip_rect,
            sent_occlusion: Vec::new(),
            favicons: HashMap::new(),
            favicon_colors: HashMap::new(),
            bar: bookmarks_bar::BarState::default(),
            page_dialog: None,
            media_session: media_session::MediaSessionState::default(),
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
            external_tab_drop: None,
            dragging_payload: Rc::default(),
            tab_slot_bounds: Rc::default(),
            #[cfg(target_os = "macos")]
            title_bar_pressed: Rc::default(),
            tab_strip_scroll: gpui::ScrollHandle::new(),
            toolbar_hidden: Cell::new(0),
            tab_rail_scroll: gpui::ScrollHandle::new(),
            tab_strip_revealed: Cell::new(None),
            effective_settings: None,
            addons: addons::AddonsState::default(),
            hover_cards: hover_card::HoverCards::default(),
            splits: Vec::new(),
            pane_rects: Rc::default(),
            saved_splits: "[]".into(),
            sent_beside: None,
            engine_active: None,
            hover_card_rect: Rc::default(),
            popup_notice: None,
            popup_notice_serial: 0,
            popup_notice_rect: Rc::default(),
            shield_bounds: Rc::default(),
            closing_for_merge: false,
            private_folder: None,
            window_geometry: None,
            saved_geometry: None,
            _bounds_observer: None,
            bar_drop: None,
            drag_open: None,
            bookmark_editor: None,
            star_corner: Rc::default(),
            private_permissions: HashMap::new(),
            sent_notice_decisions: None,
            downloads_seen: false,
            downloads_fresh: false,
            downloads_active_before: false,
            download_input,
            download_button_at: None,
            _download_refresh: None,
            extensions: extensions_page::ExtensionsState::default(),
            extension_input,
            pending_extensions_restart: false,
            extension_settings_read: None,
            pending_engine_tabs: false,
            side_panel,
            home,
            dark_mode_active_cache: false,
            power_saving: crate::platform::power_saving(),
            optimizing: optimize::Optimizing::default(),
            engine_downloads: downloads::EngineDownloads::new(cx),
            edge: edge::Edge::default(),
            page_capture: page_capture::PageCapture::default(),
            engine_form: None,
            dev_log: dev_log::DevLog::default(),
            sync_inputs,
            user_agent_input,
            network_ui,
            profiles_ui,
            sync_form: sync_ui::AccountForm::default(),
            sync_confirm_delete: false,
            reader: Default::default(),
            translate: translate::TranslateState::default(),
            passwords: passwords_ui::PasswordsState::default(),
            forms: forms_ui::FormsState::default(),
            _subscriptions: subscriptions.into_iter().chain([user_agent_subscription]).collect(),
        };
        this._subscriptions.extend(Self::sync_subscriptions(window, cx));
        if let Some(store) = &this.store
            && let Ok(apps) = store.apps()
        {
            this.page_data.apps = apps;
        }
        this.load_addons();
        this.reload_bar(cx);
        this.apply_theme(window, cx);
        // Chaque fenêtre du navigateur a sa session (comme Firefox) : celle
        // qu'on rouvre, ou au lancement celles de la dernière fois.
        let mut others = Vec::new();
        match restored {
            Some(session) if matches!(this.mode, Mode::Main | Mode::Window) => this.load_window_session(session),
            _ if this.mode == Mode::Main && initial_transfer.is_none() => others = this.restore_windows_at_launch(),
            _ => {},
        }
        if let Some(transfer) = initial_transfer {
            this.load_initial_transfer(transfer);
        } else {
            match &this.mode {
                Mode::App(app) => {
                    let url = app.start_url.clone();
                    this.tabs = vec![Tab::web(1, url)];
                    if let Some(hwnd) = this.window_id
                        && let Err(error) = crate::apps::apply_taskbar_identity(&this.profile.data_dir, app, hwnd)
                    {
                        log::warn!("identité de barre des tâches de « {} » : {error:#}", app.name);
                    }
                },
                Mode::Main => {
                    this.open_initial_tabs(initial);
                    this.show_whats_new();
                    this.start_update_checks(window, cx);
                this.start_addon_checks(window, cx);
                    this.refresh_launch_at_login();
                    platform::refresh_default_browser_registration();
                },
                Mode::Window | Mode::Private | Mode::Viewer { .. } => this.open_initial_tabs(initial),
            }
        }
        if matches!(this.mode, Mode::Main | Mode::Window) && this.session_key.is_none() {
            this.session_key = Some(new_session_key());
            this.session_position = now_secs();
        }
        this.saved_session = this.session_snapshot();
        // Taille et position, gardées avec la session (fenêtres du navigateur).
        if matches!(this.mode, Mode::Main | Mode::Window) {
            this.window_geometry = Some(window_geometry(window));
            this._bounds_observer = Some(cx.observe_window_bounds(window, |this, window, _| {
                this.window_geometry = Some(window_geometry(window));
            }));
        }
        // Une fenêtre rouverte redevient « ouverte » dans la base.
        if matches!(this.mode, Mode::Main | Mode::Window) {
            this.save_session(true);
        }
        if !others.is_empty() {
            cx.defer(move |cx| {
                for session in others {
                    crate::open_restored_window(session, cx);
                }
            });
        }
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
                let alive = this.update_in(cx, |this, window, cx| {
                    let showing = this.tabs.get(this.active).is_some_and(|tab| tab.content == TabContent::Page(InternalPage::Downloads))
                        || matches!(this.overlay.as_ref().map(|o| &o.kind), Some(overlay::OverlayKind::Downloads));
                    let active = cx.global::<crate::Downloads>().0.active_count() > 0;
                    if active {
                        this.downloads_seen = true;
                    }
                    // Barre des tâches ou Dock, jusqu'à la fin du dernier.
                    if active || this.downloads_active_before {
                        let (count, progress) = downloads::summary(cx);
                        crate::platform::show_downloads(crate::platform::window_id(window), count, progress);
                    }
                    this.downloads_fresh = !showing && !active && (this.downloads_fresh || this.downloads_active_before);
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

    /// Onglets de départ : ceux de la session de la fenêtre (déjà chargés),
    /// puis les adresses demandées.
    fn open_initial_tabs(&mut self, initial: Vec<String>) {
        let engines = self.settings().engines();
        let mut added: Vec<Tab> = Vec::new();
        for input in &initial {
            if let Some(destination) = omnibox::resolve(input, &engines) {
                let id = self.allocate_tab_id();
                added.push(match destination {
                    Destination::Url(url) => Tab::web(id, url),
                    Destination::Internal(page) => Tab::page(id, page),
                });
            }
        }
        if added.is_empty() {
            return;
        }
        if self.session_restored {
            self.tabs.extend(added);
        } else {
            self.tabs = added;
        }
        self.active = self.tabs.len() - 1;
        self.ensure_groups_contiguous();
        self.prune_empty_groups();
    }

    /// Charge les onglets et groupes d'une session de fenêtre.
    fn load_window_session(&mut self, session: crate::store::WindowSession) {
        self.session_key = Some(session.key);
        self.session_position = session.position;
        if session.tabs.is_empty() {
            return;
        }
        let mut max_gid = 0u64;
        for g in session.groups {
            max_gid = max_gid.max(g.id);
            self.groups.push(groups::TabGroup {
                id: g.id,
                title: g.title,
                color: groups::GroupColor::parse(&g.color),
                collapsed: g.collapsed,
            });
        }
        self.next_group_id = max_gid + 1;
        let valid_groups: HashSet<groups::GroupId> = self.groups.iter().map(|g| g.id).collect();
        let mut tabs = Vec::with_capacity(session.tabs.len());
        let mut active = 0;
        for (index, entry) in session.tabs.iter().enumerate() {
            let id = self.allocate_tab_id();
            let mut tab = Tab::restored(id, entry);
            if tab.is_web() {
                tab.favicon = self.favicon_for(&tab.url);
            }
            if tab.group.is_some_and(|gid| !valid_groups.contains(&gid)) {
                tab.group = None;
            }
            tabs.push(tab);
            if entry.active {
                active = index;
            }
        }
        self.tabs = tabs;
        self.active = active;
        self.session_restored = true;
        if let Some(saved) = self.store.as_ref().zip(self.session_key.as_ref()).and_then(|(store, key)| store.get_value(&format!("split.{key}")).ok().flatten()) {
            self.restore_splits(&saved);
        }
        self.ensure_groups_contiguous();
        self.prune_empty_groups();
    }

    /// Au lancement : cette fenêtre prend la première session à rouvrir ;
    /// les autres fenêtres de la dernière fois sont renvoyées pour être ouvertes.
    fn restore_windows_at_launch(&mut self) -> Vec<crate::store::WindowSession> {
        if !self.settings().restore_session {
            return Vec::new();
        }
        let Some(store) = self.store.as_ref() else { return Vec::new() };
        let mut list = session::windows_to_restore(store).into_iter();
        if let Some(first) = list.next() {
            self.load_window_session(first);
        }
        list.collect()
    }

    /// Peuple la fenêtre à partir d'un transfert d'onglets/groupes avant démarrage du moteur.
    fn load_initial_transfer(&mut self, transfer: TabTransfer) {
        if transfer.tabs.is_empty() {
            return;
        }
        let mut group_ids = Vec::with_capacity(transfer.groups.len());
        for g in transfer.groups {
            let gid = self.allocate_group_id();
            self.groups.push(groups::TabGroup {
                id: gid,
                title: g.title,
                color: g.color,
                collapsed: g.collapsed,
            });
            group_ids.push(gid);
        }
        let mut tabs = Vec::with_capacity(transfer.tabs.len());
        for t in transfer.tabs {
            let id = self.allocate_tab_id();
            let mut tab = match InternalPage::from_url(&t.url) {
                Some(page) => Tab::page(id, page),
                None if t.url.is_empty() => Tab::page(id, InternalPage::NewTab),
                None => {
                    let mut web = Tab::web(id, t.url);
                    web.title = t.title;
                    web.zoom = t.zoom;
                    web.keep_awake = t.keep_awake;
                    web.muted = t.muted;
                    web.favicon = t.favicon;
                    web
                },
            };
            tab.group = t.group_index.and_then(|i| group_ids.get(i).copied());
            tabs.push(tab);
        }
        self.tabs = tabs;
        self.active = transfer.active_index.min(self.tabs.len().saturating_sub(1));
        self.ensure_groups_contiguous();
        self.prune_empty_groups();
    }

    fn is_app(&self) -> bool {
        matches!(self.mode, Mode::App(_))
    }

    /// Fenêtre de navigation privée.
    pub fn is_private(&self) -> bool {
        self.mode == Mode::Private
    }

    /// Lecteur PDF ou fenêtre d'impression.
    pub fn is_viewer(&self) -> bool {
        matches!(self.mode, Mode::Viewer { .. })
    }

    /// Fenêtre principale du navigateur (ni application, ni navigation privée).
    pub fn is_main(&self) -> bool {
        self.mode == Mode::Main
    }

    /// Fenêtre actuellement affichée (false si masquée en mode arrière-plan).
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Identifiant de l'application web montrée par cette fenêtre.
    pub fn app_id(&self) -> Option<i64> {
        match &self.mode {
            Mode::App(app) => Some(app.id),
            Mode::Main | Mode::Window | Mode::Private | Mode::Viewer { .. } => None,
        }
    }

    fn settings(&self) -> &Settings {
        self.effective_settings.as_ref().unwrap_or(&self.settings.settings)
    }

    /// Modifie les réglages et les enregistre.
    fn update_settings(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings.settings);
        self.settings.save();
        self.refresh_effective_settings();
        self.push_sync_settings(cx);
        self.share_settings(cx);
        crate::mcp::apply(&self.settings.settings, cx);
        crate::network::apply(&self.settings.settings.network);
        cx.notify();
    }

    /// Les autres fenêtres reprennent les réglages de celle-ci : chacune
    /// garde sa copie, et sans cela la première qui enregistrait effaçait
    /// les changements faits dans l'autre.
    fn share_settings(&self, cx: &mut Context<Self>) {
        let settings = self.settings.settings.clone();
        for other in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            let settings = settings.clone();
            // Cette fenêtre-ci, en cours de mise à jour, n'est pas disponible : ignorée.
            let _ = other.update(cx, |browser, window, cx| browser.adopt_settings(settings, window, cx));
        }
    }

    /// Réglages changés dans une autre fenêtre : repris (le fichier est déjà
    /// écrit), puis transmis au moteur. Le moteur est relancé si ses options
    /// de démarrage ont changé et qu'il partage le dossier WebView2 du
    /// navigateur (WebView2 refuse deux options différentes sur un dossier).
    fn adopt_settings(&mut self, mut settings: Settings, window: &mut Window, cx: &mut Context<Self>) {
        // Compteur tenu par chaque fenêtre : le plus grand l'emporte.
        settings.total_ads_blocked = settings.total_ads_blocked.max(self.settings().total_ads_blocked);
        // Idem pour les données économisées, sauf remise à zéro.
        let (mine, theirs) = (&self.settings.settings.optimize, &mut settings.optimize);
        if theirs.original_bytes != 0 && mine.original_bytes > theirs.original_bytes {
            (theirs.original_bytes, theirs.received_bytes) = (mine.original_bytes, mine.received_bytes);
        }
        if settings == self.settings.settings {
            return;
        }
        let old = std::mem::replace(&mut self.settings.settings, settings);
        if old.addons != self.settings.settings.addons {
            self.apply_addons(window, cx);
        } else {
            self.refresh_effective_settings();
        }
        if old.reader != self.settings.settings.reader {
            self.refresh_readers();
        }
        let new = &self.settings.settings;
        let options_changed = old.gpu != new.gpu
            || old.smooth_scrolling != new.smooth_scrolling
            || old.engine_flags_env() != new.engine_flags_env()
            || old.webview_extensions != new.webview_extensions
            || old.adblock_engine != new.adblock_engine
            || old.remote_devtools != new.remote_devtools
            || old.remote_devtools_port != new.remote_devtools_port;
        let restart = old.engine != new.engine
            || (options_changed && new.engine == EngineKind::System && self.shares_main_webview_folder());
        let adblock_changed = old.adblock_enabled != new.adblock_enabled
            || old.filter_lists != new.filter_lists
            || old.adblock_exceptions != new.adblock_exceptions
            || old.user_filters != new.user_filters;
        if restart {
            self.restart_engine(window, cx);
        } else {
            if adblock_changed {
                self.send_adblock_settings();
            }
            self.send_engine_options();
        }
        cx.notify();
    }

    /// Le moteur de cette fenêtre utilise le dossier WebView2 commun (voir
    /// [`Self::webview_folder`]).
    fn shares_main_webview_folder(&self) -> bool {
        match &self.mode {
            Mode::Private => false,
            Mode::App(app) => app.gpu == GpuPreference::Auto || app.gpu == self.settings().gpu,
            _ => true,
        }
    }

    // --- Fenêtre ---------------------------------------------------------

    /// Onglets partis dans une autre fenêtre (fusion) : sa session n'a plus lieu d'être.
    pub(super) fn forget_session(&mut self) {
        // Une session en file ne doit pas la recréer ensuite.
        self.flush_writes();
        if let (Some(store), Some(key)) = (self.store.as_mut(), self.session_key.as_deref()) {
            let _ = store.forget_window_session(key);
        }
    }

    /// Une fenêtre du navigateur se ferme : sa session est enregistrée. Parmi
    /// d'autres fenêtres, elle est gardée comme « fermée récemment » (rouverte
    /// par un nouveau lancement, ou au prochain démarrage si tout est fermé
    /// dans la foulée) et le résultat est vrai ; dernière fenêtre : la date de
    /// sortie est notée et le résultat est faux.
    pub(super) fn record_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_session(true);
        // Fenêtre privée : son dossier WebView2 disparaît avec elle.
        if let Some(folder) = self.private_folder.take() {
            crate::webview_folders::remove_private_folder_later(&self.profile.data_dir, &folder);
        }
        let me = window.window_handle().window_id();
        let others: Vec<gpui::WindowHandle<Browser>> = cx
            .windows()
            .into_iter()
            .filter(|w| w.window_id() != me)
            .filter_map(|w| w.downcast::<Browser>())
            .filter(|w| w.read(cx).is_ok_and(|b| b.visible && matches!(b.mode, Mode::Main | Mode::Window)))
            .collect();
        if others.is_empty() {
            if let Some(store) = self.store.as_mut() {
                let _ = store.set_value(SESSION_EXIT_AT, &now_secs().to_string());
            }
            return false;
        }
        if let (Some(store), Some(key)) = (self.store.as_mut(), self.session_key.as_deref()) {
            let _ = store.close_window_session(key, now_secs());
        }
        if self.mode == Mode::Main {
            // Une autre fenêtre devient la fenêtre principale.
            let next = others[0];
            cx.defer(move |cx| {
                let _ = next.update(cx, |browser, _, _| browser.promote_to_main());
            });
        }
        true
    }

    /// Appelé quand l'utilisateur ferme la fenêtre. `false` : elle reste
    /// ouverte (masquée, en mode arrière-plan).
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing_for_merge {
            self.forget_session();
            return true;
        }
        if !matches!(self.mode, Mode::Main | Mode::Window) || self.record_window_close(window, cx) {
            return true;
        }
        if self.mode != Mode::Main {
            return true;
        }
        if self.settings().clear_cache_on_exit {
            self.send(ShellMsg::ClearCache);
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
        let engines = self.settings().engines();
        for input in urls {
            match omnibox::resolve(&input, &engines) {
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
        if self.settings().clear_cache_on_exit {
            self.send(ShellMsg::ClearCache);
        }
        self.save_session(true);
        if let Some(store) = self.store.as_mut() {
            let _ = store.set_value(SESSION_EXIT_AT, &now_secs().to_string());
        }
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
        self.media_session = media_session::MediaSessionState::default();
        self.permission_rect.set(None);
        self.extensions.runtime_ids.clear();
        self.extensions.open_popup = None;
        self.pending_engine_tabs = false;
        self.side_panel.sent_bounds = None;
        for rt in self.side_panel.runtime.values_mut() {
            rt.in_engine = false;
            rt.loading = false;
        }
        for tab in &mut self.tabs {
            tab.in_engine = false;
            tab.crashed = None;
        }
        // macOS : WebKit (le moteur de Safari) s'affiche dans la fenêtre même.
        #[cfg(target_os = "macos")]
        if self.settings().engine == EngineKind::System || matches!(self.mode, Mode::Viewer { .. }) {
            self.engine_name = None;
            self.native_ui = false;
            // Extensions : comme avec WebView2, si elles sont activées (jamais en privé).
            let extensions = self.settings().webview_extensions && !self.is_private();
            crate::network::apply(&self.settings().network);
            let relay = crate::network::port(&self.settings().network);
            match Engine::webkit(window, self.is_private(), &self.profile, extensions, relay) {
                Ok((engine, events)) => self.attach_engine(engine, events, window, cx),
                Err(error) => self.engine_state = EngineState::Failed(format!("{error:#}")),
            }
            cx.notify();
            return;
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
                let native = self.settings().adblock_engine == crate::settings::AdblockEngine::Native;
                env.push((titanfox_ipc::ENV_ADBLOCK_NATIVE, if native { "1" } else { "0" }.to_owned()));
                crate::network::apply(&self.settings().network);
                let flags = crate::network::engine_flags(self.settings());
                if !flags.is_empty() {
                    env.push((titanfox_ipc::ENV_ENGINE_FLAGS, flags));
                }
                let folder = self.webview_folder(window_id);
                // Débogage distant : la même option pour toutes les fenêtres du
                // dossier commun (WebView2 en refuse d'autres), qui partagent
                // un seul processus Chromium et donc un seul port.
                let devtools = (folder == titanfox_ipc::WEBVIEW_FOLDER && self.settings().remote_devtools)
                    .then_some(self.settings().remote_devtools_port);
                env.push((titanfox_ipc::ENV_WEBVIEW_FOLDER, folder));
                let log_name = format!("webview{suffix}.log");
                Engine::spawn(window_id, &executable, &self.profile, cache_size, &log_name, devtools, env)
            }),
        };
        match spawned {
            Ok((engine, events)) => self.attach_engine(engine, events, window, cx),
            Err(error) => self.engine_state = EngineState::Failed(format!("{error:#}")),
        }
        cx.notify();
    }

    /// Dossier des données de WebView2 de cette fenêtre : le même pour tout
    /// le navigateur, sauf une application web sur un autre GPU (son ancien
    /// dossier) et une fenêtre privée (dossier jetable).
    fn webview_folder(&mut self, window_id: isize) -> String {
        if self.is_private() {
            return self
                .private_folder
                .get_or_insert_with(|| crate::webview_folders::new_private_folder(window_id))
                .clone();
        }
        let settings = self.settings();
        if let Mode::App(app) = &self.mode
            && app.gpu != GpuPreference::Auto
            && app.gpu != settings.gpu
        {
            return titanfox_ipc::webview_folder(gpu_name(app.gpu), settings.smooth_scrolling);
        }
        titanfox_ipc::WEBVIEW_FOLDER.to_owned()
    }

    /// Branche le moteur démarré : ses messages arrivent à cette fenêtre.
    fn attach_engine(
        &mut self,
        engine: Engine,
        mut events: futures::channel::mpsc::UnboundedReceiver<crate::engine::EngineEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::logging::chrono("moteur lancé");
        self.engine = Some(engine);
        self.engine_state = EngineState::Starting;
        #[cfg(target_os = "macos")]
        self.native_pages.clear();
        self.engine_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                let alive = this.update_in(cx, |this, window, cx| this.on_engine_event(event, window, cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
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
            user_filters: self.all_user_filters().join("\n"),
        };
        self.adblock_rules = None;
        self.send(msg);
        // Les publicités des vidéos YouTube suivent le bloqueur (script des pages).
        self.send_privacy_settings();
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
        tab.frozen = Frozen::No;
        tab.loading = true;
        tab.audible = false;
        let url = tab.url.clone();
        let zoom = self.zoom_for_url(&url);
        let tab = &mut self.tabs[index];
        tab.zoom = zoom;
        let (id, muted) = (tab.id, tab.muted);
        self.mcp_renewed.insert(id);
        self.send(ShellMsg::CreateTab { id, url, background: !active });
        if (zoom - 1.0).abs() > 0.001 {
            self.send(ShellMsg::SetZoom { id, zoom });
        }
        if muted {
            self.send(ShellMsg::SetMuted { id, muted });
        }
        if self.tabs[index].keep_awake || self.addon_keeps_awake(&self.tabs[index].url) || self.is_driven(id) {
            self.send_keep_awake(index);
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
        self.engine_downloads.interrupt();
        self.network.clear();
        for tab in &mut self.tabs {
            tab.loading = false;
            tab.blocked = 0;
            tab.blocked_hosts.clear();
            tab.blocked_windows.clear();
            tab.can_go_back = false;
            tab.can_go_forward = false;
        }
        self.spawn_engine(window, cx);
    }

    /// Change le moteur du bloqueur. Les moteurs WebView2 de toutes les
    /// fenêtres partagent le même profil, donc la même extension du bloqueur
    /// intégré : ils redémarrent tous pour appliquer le même mode.
    fn set_adblock_engine(&mut self, kind: crate::settings::AdblockEngine, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings().adblock_engine == kind {
            return;
        }
        self.update_settings(cx, |s| s.adblock_engine = kind);
        if self.settings().engine == EngineKind::System {
            self.restart_engine(window, cx);
        }
        // Les autres fenêtres suivent par `share_settings` (moteurs relancés).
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
        self.send_addons();
        self.send_popup_policy();
        self.send_privacy_settings();
        self.send_user_agent();
        self.send_performance_settings();
        self.send_optimize_settings();
        self.send_dark_mode_settings();
        self.send_password_settings();
        if let Some(tab) = self.inspector.as_ref().map(|i| i.tab) {
            self.send(ShellMsg::SetNetworkCapture { id: Some(tab) });
        }
    }

    /// Navigateur annoncé aux sites (Chrome par défaut).
    pub(super) fn send_user_agent(&self) {
        let settings = self.settings();
        self.send(ShellMsg::SetUserAgent(titanfox_ipc::UserAgentConfig {
            preset: settings.user_agent,
            custom: settings.custom_user_agent.clone(),
        }));
    }

    /// La zone de page du moteur est-elle ce qu'il faut montrer ?
    fn shows_web_content(&self) -> bool {
        self.visible
            && self.install.is_none()
            && self.page_dialog.is_none()
            && self.rename_bookmark.is_none()
            && !self.media_session.is_asking()
            && self.engine_ready()
            && self.tabs.get(self.active).is_some_and(|tab| tab.is_web() && tab.crashed.is_none() && tab.frozen != Frozen::Shown)
    }

    /// Crée tous les onglets web initiaux et les panneaux latéraux persistants
    /// dans le moteur une fois les dimensions réelles transmises.
    fn flush_initial_engine_tabs(&mut self) {
        self.pending_engine_tabs = false;
        for index in 0..self.tabs.len() {
            self.ensure_in_engine(index);
        }
        self.engine_active = None;
        self.sync_view();
        self.start_side_panels_in_engine();
    }

    /// Transmet au moteur l'emplacement de la zone de page, s'il a changé.
    fn sync_content(&mut self) {
        let view = self.engine_view();
        let desired = (view.rect, view.visible);
        if self.sent_bounds != Some(desired) {
            self.sent_bounds = Some(desired);
            self.send(ShellMsg::SetBounds { rect: desired.0, visible: desired.1 });
        }
        if !self.pending_engine_tabs {
            self.sync_view();
        }
        if self.pending_engine_tabs && self.engine_ready() && desired.0.width > 0 && desired.0.height > 0 {
            self.flush_initial_engine_tabs();
        }
        self.sync_side_panel_bounds();
    }

    /// Annonce au moteur l'onglet qui a la main et celui affiché à côté.
    fn sync_view(&mut self) {
        let view = self.engine_view();
        if self.sent_beside != view.beside {
            self.sent_beside = view.beside;
            let (other, active_rect, other_rect) = match view.beside {
                Some((other, mine, theirs)) => (Some(other), mine, theirs),
                None => (None, Rect::default(), Rect::default()),
            };
            self.send(ShellMsg::SetBeside { other, active_rect, other_rect });
        }
        if let Some(id) = view.active
            && self.engine_active != Some(id)
            && self.tabs.iter().any(|tab| tab.id == id && tab.in_engine)
        {
            self.engine_active = Some(id);
            self.send(ShellMsg::ActivateTab { id });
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
                self.sent_beside = None;
                self.engine_active = None;
                for tab in &mut self.tabs {
                    tab.in_engine = false;
                    tab.loading = false;
                }
                self.fail_pending("le moteur s'est arrêté", cx);
                self.engine_downloads.interrupt();
                cx.notify();
                return;
            },
        };
        self.dev_note(&msg);
        match msg {
            EngineMsg::Hello { .. } => {},
            EngineMsg::Failed { reason } => {
                log::error!("le moteur n'a pas démarré : {reason}");
                self.engine_state = EngineState::Failed(reason);
            },
            EngineMsg::Ready { gpu, engine, native_ui } => {
                crate::logging::chrono("moteur prêt");
                self.engine_state = EngineState::Ready;
                self.engine_gpu = (!gpu.is_empty()).then_some(gpu);
                self.engine_name = (!engine.is_empty()).then_some(engine);
                self.native_ui = native_ui;
                self.reset_translation();
                if native_ui {
                    // Les outils intégrés au moteur remplacent l'inspecteur.
                    self.close_inspector(cx);
                }
                self.send(ShellMsg::SetColorScheme { dark: Theme::get(cx).dark });
                self.send_engine_options();
                self.send_adblock_settings();
                self.sent_notice_decisions = None;
                self.send_notice_decisions();
                self.sent_occlusion.clear();
                self.sync_occlusion();
                // Envoie d'abord les dimensions réelles (`SetBounds`) avant tout `CreateTab`,
                // afin que la page restaurée au démarrage à froid ne se charge jamais dans
                // la fenêtre provisoire de 800×600.
                self.sync_content();
                let rect = self.content_rect.get();
                if rect.width > 0 && rect.height > 0 {
                    self.flush_initial_engine_tabs();
                } else {
                    self.pending_engine_tabs = true;
                }
            },
            EngineMsg::UrlChanged { id, url } => {
                let Some(index) = self.index_of(id) else { return };
                if self.tabs[index].url != url {
                    self.tabs[index].title.clear();
                }
                let host_changed = host_of(&self.tabs[index].url) != host_of(&url);
                self.tabs[index].url = url.clone();
                if host_changed {
                    self.tabs[index].pwa_theme_color = None;
                    self.tabs[index].favicon_color = None;
                    self.tabs[index].theme_color = None;
                    self.tabs[index].dark_report = None;
                    // WebKit n'annonce pas que l'icône change : celle qu'on
                    // connaît du nouveau site, en attendant la sienne.
                    if cfg!(target_os = "macos") {
                        self.tabs[index].favicon = self.favicon_for(&url);
                    }
                    // Site qu'un addon veut toujours éveillé (musique).
                    self.send_keep_awake(index);
                    // Les demandes de l'ancien site n'ont plus lieu d'être.
                    self.drop_permission_prompts(id);
                    // Chaque site retrouve son zoom.
                    let zoom = self.zoom_for_url(&url);
                    self.apply_zoom(index, zoom, false);
                }
                if is_web_url(&url) && !self.is_private() {
                    let visited = url.clone();
                    self.write_later("visite", move |store| store.record_visit(&visited, "", now()));
                }
                if index == self.active {
                    self.sync_address(window, cx);
                }
                self.reader_on_url(id, cx);
            },
            EngineMsg::TitleChanged { id, title } => {
                let Some(index) = self.index_of(id) else { return };
                let title = title.unwrap_or_default();
                let url = self.tabs[index].url.clone();
                if !title.is_empty() && is_web_url(&url) && !self.is_private() {
                    let title = title.clone();
                    self.write_later("titre", move |store| store.set_history_title(&url, &title));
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
                self.sleep_on_load_state(id, state);
                self.translate_on_load_state(id, state);
                self.passwords_on_load(id, state, window, cx);
                self.forms_on_load(id, state, window, cx);
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].loading = state != LoadState::Complete;
                    if state == LoadState::Started {
                        self.tabs[index].blocked_hosts.clear();
                        self.tabs[index].blocked_windows.clear();
                    }
                }
                // Page chargée ou rechargée : les surlignages sont à refaire.
                if state == LoadState::Complete && self.find.as_ref().is_some_and(|find| find.tab == id) {
                    self.refresh_find(cx);
                }
                self.reader_on_load_state(id, state, cx);
            },
            EngineMsg::HistoryChanged { id, can_go_back, can_go_forward } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].can_go_back = can_go_back;
                    self.tabs[index].can_go_forward = can_go_forward;
                }
            },
            // Pas encore d'endroit où l'afficher sans recouvrir la page.
            EngineMsg::StatusText { .. } => return,
            // Rien de visible : retenu pour la mise en veille.
            EngineMsg::PageState { id, scroll_x, scroll_y, form_dirty } => {
                self.on_page_state(id, scroll_x, scroll_y, form_dirty);
                return;
            },
            // Jamais redessiné ici : seul un panneau ouvert ou fermé le demande.
            EngineMsg::PasswordMessage { id, source, body } => {
                self.on_password_message(id, &source, &body, window, cx);
                return;
            },
            EngineMsg::FormMessage { id, page, source, frame, body } => {
                self.on_form_message(id, &page, &source, frame, &body, window, cx);
                return;
            },
            EngineMsg::TabOpened { id, opener, background } => {
                let opener_index = self.index_of(opener);
                let position = opener_index.map_or(self.tabs.len(), |index| index + 1);
                let mut tab = Tab::web(id, String::new());
                tab.in_engine = true;
                // Un lien ouvert depuis un onglet groupé rejoint son groupe (comme Chrome).
                tab.group = opener_index.and_then(|i| self.tabs[i].group);
                self.tabs.insert(position, tab);
                if position <= self.active {
                    self.active += 1;
                }
                if background {
                    self.save_session(false);
                } else {
                    self.clear_tab_selection();
                    self.activate(position, window, cx);
                }
            },
            EngineMsg::ExtensionPopupOpened => {
                self.extensions.open_popup.get_or_insert_with(String::new);
            },
            EngineMsg::TabClosed { id } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].in_engine = false;
                    self.close_tab(index, window, cx);
                }
            },
            EngineMsg::Shortcut { shortcut } => self.on_shortcut(shortcut, window, cx),
            EngineMsg::OptimizeReport { original, received, trouble } => self.on_optimize_report(original, received, trouble, cx),
            EngineMsg::BlockedCount { id, count, host } => {
                if host.is_some() && !self.is_private() {
                    self.settings.settings.total_ads_blocked =
                        self.settings.settings.total_ads_blocked.saturating_add(1);
                    if self.settings.settings.total_ads_blocked.is_multiple_of(25) {
                        self.settings.save();
                    }
                }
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
            EngineMsg::ReaderMessage { id, body } => self.on_reader_message(id, &body, cx),
            EngineMsg::AddonMessage { id, body } => self.on_addon_message(id, &body, window, cx),
            EngineMsg::TranslateMessage { id, body } => return self.on_translate_message(id, &body, cx),
            EngineMsg::TranslatorReply { body } => return self.on_translator_reply(&body, cx),
            EngineMsg::WindowBlocked { id, url, .. } => self.on_window_blocked(id, url, cx),
            EngineMsg::AdblockStatus { enabled, rules } => {
                self.adblock_rules = enabled.then_some(rules);
            },
            EngineMsg::NotificationClicked { id } => {
                if let Some(index) = self.index_of(id) {
                    self.activate(index, window, cx);
                    if let Some(id) = self.window_id {
                        platform::show_window(id, true);
                    }
                    cx.activate(true);
                    window.activate_window();
                }
            },
            EngineMsg::CertificateState { id, accepted } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].certificate_accepted = accepted;
                }
            },
            EngineMsg::ElementPicked { id, selector } => self.on_element_picked(id, selector, cx),
            EngineMsg::PageFocused { id } => self.on_page_focused(id, window, cx),
            EngineMsg::OpenBeside { id, url } if self.tabs.get(self.active).is_some_and(|tab| tab.id == id) => {
                self.open_beside(Some(url), window, cx);
            },
            EngineMsg::OpenBeside { .. } => {},
            EngineMsg::PageCommand { id, command } => self.on_page_command(id, command, window, cx),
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
                if self.tooltip_rect.replace(None).is_some() {
                    self.sync_occlusion();
                }
            },
            EngineMsg::Favicon { id, png } => self.on_favicon(id, png),
            EngineMsg::PageMenu { id, x, y, items, link_url, image_url, .. } => {
                if self.index_of(id) != Some(self.active) {
                    self.send(ShellMsg::PageMenuResult { action: None });
                    return;
                }
                let position = self.content_point(x, y, window);
                let menu = overlay::PageMenu { tab: id, items, link_url, image_url, x, y, capture: false };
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
            EngineMsg::PageFrozen { id, frozen, pid } => {
                if let Some(index) = self.index_of(id) {
                    let before = self.tabs[index].frozen;
                    self.tabs[index].frozen = before.update(frozen);
                    if frozen && before == Frozen::No {
                        self.record_frozen_page(index, pid);
                    }
                    self.sync_content();
                }
            },
            EngineMsg::EvalResult { request, result } => {
                self.on_engine_result(request, result, window, cx)
            },
            EngineMsg::TabPreview { id, jpeg } => self.on_tab_preview(id, &jpeg, cx),
            EngineMsg::TabStats { stats } => self.on_tab_stats(stats, cx),
            EngineMsg::CdpResult { request, result } => self.on_engine_result(request, result, window, cx),
            EngineMsg::CdpEvent { id, session, method, params } => {
                crate::mcp::on_event(window.window_handle().window_id(), id, session.as_deref(), &method, &params, cx);
            },
            EngineMsg::ScreenshotResult { request, result } => {
                self.on_engine_result(request, result, window, cx)
            },
            EngineMsg::Cookies { request, result } => self.on_media_cookies(request, result, window, cx),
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
                self.extensions.runtime_ids.insert(folder.clone(), runtime_id);
                // Réglages synchronisés : ceux reçus sont écrits, sinon relus.
                self.request_extension_settings(&folder, cx);
            },
            EngineMsg::ExtensionSettings { folder, json } => self.on_extension_settings(folder, json, cx),
            EngineMsg::SidePanelState { id, url, title, loading, can_go_back } => {
                self.on_side_panel_state(id, url, title, loading, can_go_back);
            },
            EngineMsg::SidePanelNotify { id, count } => {
                self.on_side_panel_notify(id, count);
            },
            EngineMsg::SidePanelFavicon { id, png } => {
                self.on_side_panel_favicon(id, png);
            },
            EngineMsg::ThemeColor { id, color } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].theme_color = color;
                }
            },
            EngineMsg::PwaThemeColor { id, color } => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].pwa_theme_color = color;
                }
            },
            EngineMsg::DarkModeReport { id, host, page_is_dark, applied, anti_flash_triggered } => {
                self.on_dark_mode_report(id, host, page_is_dark, applied, anti_flash_triggered, cx);
            },
            EngineMsg::DownloadProgress { ticket, received, total } => self.on_download_progress(ticket, received, total),
            EngineMsg::DownloadEnded { ticket, error } => self.on_download_ended(ticket, error),
            EngineMsg::Download { url, referrer, cookies, user_agent, filename, size, ticket, engine_only, .. } => {
                // Bouton « Ajouter à Chrome » du Chrome Web Store : WebView2 redirige
                // le CRX vers `permanently-removed.invalid` ; on l'installe nous-mêmes.
                if let Some(id) = crate::extensions::store_id_from_crx_download_url(&url) {
                    if let Some(ticket) = ticket {
                        self.send(ShellMsg::SaveDownload { ticket, path: None });
                    }
                    self.install_extension_from_store(id, cx);
                    self.show_page(InternalPage::Extensions, window, cx);
                } else {
                    let request = titanfox_downloads::HttpRequest { url, referrer, cookies, user_agent, filename, dir: None };
                    match ticket {
                        Some(ticket) => self.on_engine_download(ticket, engine_only, size, request, window, cx),
                        None => self.start_download(request, window, cx),
                    }
                }
            },
        }
        self.update_window_title(window);
        cx.notify();
    }

    fn on_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        match shortcut {
            Shortcut::NewTab => self.new_tab(window, cx),
            Shortcut::CloseTab => self.close_selected_or_active(window, cx),
            Shortcut::ReopenClosedTab => self.reopen_closed_tab(window, cx),
            Shortcut::NextTab => self.cycle_tab(true, window, cx),
            Shortcut::PreviousTab => self.cycle_tab(false, window, cx),
            Shortcut::FocusAddressBar => self.focus_address_bar(window, cx),
            Shortcut::ToggleBookmark => self.toggle_bookmark(window, cx),
            Shortcut::ShowHistory => self.show_page(InternalPage::History, window, cx),
            Shortcut::ShowBookmarks => self.show_page(InternalPage::Bookmarks, window, cx),
            Shortcut::ShowSettings => self.show_page(InternalPage::Settings, window, cx),
            Shortcut::ZoomIn => self.zoom(Some(true), cx),
            Shortcut::ZoomOut => self.zoom(Some(false), cx),
            Shortcut::ZoomReset => self.zoom(None, cx),
            Shortcut::Reload => self.reload(cx),
            Shortcut::HardReload => self.hard_reload(false, cx),
            Shortcut::EdgeToEdge => self.toggle_edge(cx),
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
            Shortcut::OpenFile => self.open_file(window, cx),
            Shortcut::ShowDownloads => self.show_downloads(window, cx),
            Shortcut::ReaderMode => self.toggle_reader(window, cx),

        }
    }

    // --- Fichiers de l'ordinateur --------------------------------------------

    /// Ctrl+O : choisit des fichiers ; le premier s'ouvre dans l'onglet
    /// affiché, les autres dans de nouveaux onglets.
    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        let receiver =
            cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                for (index, path) in paths.iter().enumerate() {
                    let Ok(url) = url::Url::from_file_path(path) else { continue };
                    if index == 0 {
                        this.navigate(Destination::Url(url.into()), window, cx);
                    } else {
                        this.open_url_in_new_tab(url.into(), window, cx);
                    }
                }
            });
        })
        .detach();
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
                // Bord à bord : la fenêtre couvre déjà l'écran.
                if !window.is_fullscreen() && !self.edge.shown {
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
        self.sync_side_panel_bounds();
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
            if !window.is_fullscreen() && !self.edge.shown {
                window.toggle_fullscreen();
            }
        } else if self.fullscreen == Some(Fullscreen::Page) {
            self.exit_fullscreen(window);
        }
        self.sync_side_panel_bounds();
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
            InternalPage::NewTab => {
                let sites = store.top_sites(8).map(|sites| self.page_data.top_sites = sites);
                self.refresh_web_apps();
                sites
            },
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
            InternalPage::Updates | InternalPage::Downloads | InternalPage::SyncedTabs => Ok(()),
            InternalPage::Passwords => {
                self.refresh_passwords_page();
                Ok(())
            },
            InternalPage::Autofill => {
                self.refresh_forms_page();
                Ok(())
            },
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

    // --- Icônes des sites --------------------------------------------------

    fn on_favicon(&mut self, id: TabId, png: Option<String>) {
        let Some(index) = self.index_of(id) else { return };
        let bytes = png.and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok());
        let fav_color = bytes.as_deref().and_then(dominant_favicon_color);
        let image = bytes.as_ref().map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone())));
        self.tabs[index].favicon = image.clone();
        self.tabs[index].favicon_color = fav_color;
        // L'icône d'un document (PDF…) n'est pas celle du site.
        let document = url::Url::parse(&self.tabs[index].url)
            .is_ok_and(|url| url.path().to_ascii_lowercase().ends_with(".pdf"));
        if let (Some(host), Some(bytes)) = (host_of(&self.tabs[index].url), bytes)
            && !document
        {
            if !self.is_private() {
                let host = host.clone();
                self.write_later("icône", move |store| store.set_favicon(&host, &bytes, now()));
            }
            self.favicon_colors.insert(host.clone(), fav_color);
            self.favicons.insert(host, image);
        }
    }

    /// Icône connue pour une adresse (base, puis cache en mémoire).
    fn favicon_for(&mut self, url: &str) -> Option<Arc<Image>> {
        let host = host_of(url)?;
        if let Some(cached) = self.favicons.get(&host) {
            return cached.clone();
        }
        let raw = self.store.as_ref().and_then(|store| store.favicon(&host).ok().flatten());
        let fav_color = raw.as_deref().and_then(dominant_favicon_color);
        let image = raw.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        self.favicon_colors.insert(host.clone(), fav_color);
        self.favicons.insert(host, image.clone());
        image
    }

    /// Couleur d'onglet selon l'ordre de priorité :
    /// 1. Couleur définie dans la PWA (app installée ou manifeste `<link rel="manifest">`),
    /// 2. Couleur prioritaire du favicon,
    /// 3. Couleur du site (`theme-color` ou en-tête/fond).
    fn resolved_tab_color(&self, tab: &Tab) -> Option<u32> {
        if !tab.is_web() {
            return None;
        }
        // 1a. PWA installée correspondant à l'origine du site.
        if let Some(origin) = permissions::origin_of(&tab.url)
            && let Some(app_color) = self
                .page_data
                .apps
                .iter()
                .find(|app| permissions::origin_of(&app.start_url).as_deref() == Some(origin.as_str()))
                .and_then(|app| app.theme_color)
        {
            return Some(app_color);
        }
        // 1b. Couleur déclarée dans le manifeste PWA de la page.
        if let Some(pwa) = tab.pwa_theme_color {
            return Some(pwa);
        }
        // 2. Couleur dominante vive du favicon.
        if let Some(fav) = tab
            .favicon_color
            .or_else(|| host_of(&tab.url).and_then(|h| self.favicon_colors.get(&h).copied().flatten()))
        {
            return Some(fav);
        }
        // 3. Couleur du site (`meta[name="theme-color"]` ou en-tête/fond).
        tab.theme_color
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
        self.clear_tab_selection();
        let id = self.allocate_tab_id();
        self.tabs.push(Tab::page(id, InternalPage::NewTab));
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn open_url_in_new_tab(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_tab_selection();
        let id = self.allocate_tab_id();
        self.tabs.push(Tab::web(id, url));
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// Ouvre une adresse dans un onglet placé après l'onglet actif, sans l'afficher.
    fn open_url_in_background_tab(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(Destination::Url(url)) = omnibox::resolve(&url, &self.settings().engines()) else { return };
        let id = self.allocate_tab_id();
        let at = (self.active + 1).min(self.tabs.len());
        let mut tab = Tab::web(id, url);
        tab.loading = false;
        tab.group = self.tabs.get(self.active).and_then(|t| t.group);
        self.tabs.insert(at, tab);
        self.ensure_in_engine(at);
        cx.notify();
    }

    // --- Sélection multiple d'onglets (Ctrl+clic / Maj+clic) -------------

    pub(super) fn clear_tab_selection(&mut self) {
        self.selected_tabs.clear();
        self.selection_anchor = None;
    }

    /// Vrai si au moins 2 onglets sont sélectionnés et que `id` en fait partie.
    pub(super) fn is_multi_selected(&self, id: TabId) -> bool {
        self.selected_tabs.len() > 1 && self.selected_tabs.contains(&id)
    }

    /// Onglets concernés par une action (glisser, menu contextuel) sur `clicked` :
    /// toute la sélection multiple si `clicked` en fait partie, sinon `[clicked]`.
    pub(super) fn effective_selected_ids(&self, clicked: TabId) -> Vec<TabId> {
        if self.selected_tabs.len() > 1 && self.selected_tabs.contains(&clicked) {
            self.tabs.iter().filter(|t| self.selected_tabs.contains(&t.id)).map(|t| t.id).collect()
        } else {
            vec![clicked]
        }
    }

    /// Clic gauche sur un onglet : simple (active), Ctrl+clic (ajoute/retire), Maj+clic (plage).
    pub(super) fn on_tab_click(
        &mut self,
        id: TabId,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctrl = modifiers.control || modifiers.platform;
        let shift = modifiers.shift;
        if !ctrl && !shift {
            self.clear_tab_selection();
            self.activate_id(id, window, cx);
            return;
        }
        let Some(target) = self.index_of(id) else { return };
        if shift {
            let anchor = self.selection_anchor.and_then(|a| self.index_of(a)).unwrap_or(self.active);
            if !ctrl {
                self.selected_tabs.clear();
            }
            let (lo, hi) = (anchor.min(target), anchor.max(target));
            for i in lo..=hi {
                if !self.is_tab_collapsed(i) {
                    self.selected_tabs.insert(self.tabs[i].id);
                }
            }
            if self.selected_tabs.len() <= 1 {
                self.selected_tabs.clear();
            }
            self.selection_anchor = Some(self.tabs[anchor].id);
            cx.notify();
            return;
        }
        // Ctrl+clic seul : bascule l'onglet dans la sélection.
        if self.selected_tabs.is_empty()
            && let Some(active_tab) = self.tabs.get(self.active)
        {
            self.selected_tabs.insert(active_tab.id);
        }
        if self.selected_tabs.contains(&id) {
            if self.selected_tabs.len() > 1 {
                self.selected_tabs.remove(&id);
                if self.tabs.get(self.active).is_some_and(|t| t.id == id)
                    && let Some(next_idx) = self.tabs.iter().position(|t| self.selected_tabs.contains(&t.id))
                {
                    self.activate(next_idx, window, cx);
                }
                if self.selected_tabs.len() <= 1 {
                    self.clear_tab_selection();
                }
            }
        } else {
            self.selected_tabs.insert(id);
            self.selection_anchor = Some(id);
        }
        cx.notify();
    }

    // --- Réorganisation et glisser-déposer inter-fenêtres ----------------

    /// Déplace l'onglet `from` à la place `to` ; l'onglet affiché ne change pas.
    fn move_tab(&mut self, from: usize, to: usize, _window: &mut Window, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = moved_index(self.active, from, to);
        self.ensure_groups_contiguous();
        cx.notify();
    }

    /// Onglet(s) ou groupe lâché(s) dans la barre locale.
    pub(super) fn drop_payload(&mut self, payload: DragPayload, cx: &mut Context<Self>) {
        *self.dragging_payload.borrow_mut() = None;
        self.clear_external_drag_hovers(cx);
        let Some(drop) = self.tab_drop.take() else { return };
        match payload {
            DragPayload::Tabs(ids) => match drop {
                TabDrop::IntoGroup(gid) => self.add_tabs_to_group(ids, gid, cx),
                TabDrop::At(at) => self.move_tabs_to(ids, at, cx),
            },
            DragPayload::Group(gid) => {
                let at = match drop {
                    TabDrop::At(at) => at,
                    TabDrop::IntoGroup(other) => {
                        if other == gid {
                            return;
                        }
                        self.group_range(other).map_or(self.tabs.len(), |(_, last)| last + 1)
                    },
                };
                self.move_group_to(gid, at, cx);
            },
        }
    }

    /// Déplace un ensemble d'onglets à l'indice `at` (0..=tabs.len()), en mettant à jour
    /// leur appartenance à un groupe si l'insertion tombe à l'intérieur ou hors d'un groupe.
    fn move_tabs_to(&mut self, ids: Vec<TabId>, at: usize, cx: &mut Context<Self>) {
        let id_set: HashSet<TabId> = ids.into_iter().collect();
        if id_set.is_empty() {
            return;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let before_count = self
            .tabs
            .iter()
            .take(at.min(self.tabs.len()))
            .filter(|t| id_set.contains(&t.id))
            .count();
        let mut extracted = Vec::new();
        let mut remaining = Vec::new();
        for tab in self.tabs.drain(..) {
            if id_set.contains(&tab.id) {
                extracted.push(tab);
            } else {
                remaining.push(tab);
            }
        }
        if extracted.is_empty() {
            self.tabs = remaining;
            return;
        }
        let insert_at = at.saturating_sub(before_count).min(remaining.len());
        // Si on dépose entre deux onglets d'un même groupe, les onglets rejoignent ce groupe ;
        // sinon, s'ils ne formaient pas un groupe complet déplacé ensemble, ils sortent de leur ancien groupe.
        let surrounding_group = if insert_at > 0 && insert_at < remaining.len() {
            let left = remaining[insert_at - 1].group;
            let right = remaining[insert_at].group;
            if left.is_some() && left == right { left } else { None }
        } else {
            None
        };
        for tab in &mut extracted {
            if let Some(gid) = surrounding_group {
                tab.group = Some(gid);
            } else if let Some(old_gid) = tab.group {
                // Garde le groupe si on reste immédiatement collé à un autre membre de ce groupe.
                let touches_old = (insert_at > 0 && remaining[insert_at - 1].group == Some(old_gid))
                    || (insert_at < remaining.len() && remaining[insert_at].group == Some(old_gid));
                if !touches_old {
                    tab.group = None;
                }
            }
        }
        remaining.splice(insert_at..insert_at, extracted);
        self.tabs = remaining;
        if let Some(aid) = active_id
            && let Some(idx) = self.index_of(aid)
        {
            self.active = idx;
        }
        self.ensure_groups_contiguous();
        self.prune_empty_groups();
        self.save_session(true);
        cx.notify();
    }

    /// Déplace un groupe entier (et tous ses onglets) à l'indice `at`, sans couper un autre groupe.
    fn move_group_to(&mut self, gid: groups::GroupId, at: usize, cx: &mut Context<Self>) {
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let before_count = self
            .tabs
            .iter()
            .take(at.min(self.tabs.len()))
            .filter(|t| t.group == Some(gid))
            .count();
        let mut extracted = Vec::new();
        let mut remaining = Vec::new();
        for tab in self.tabs.drain(..) {
            if tab.group == Some(gid) {
                extracted.push(tab);
            } else {
                remaining.push(tab);
            }
        }
        if extracted.is_empty() {
            self.tabs = remaining;
            return;
        }
        let mut insert_at = at.saturating_sub(before_count).min(remaining.len());
        // Ne jamais scinder un autre groupe en deux : on se place après lui.
        if insert_at > 0
            && insert_at < remaining.len()
            && let Some(split_gid) = remaining[insert_at - 1].group
            && remaining[insert_at].group == Some(split_gid)
        {
            while insert_at < remaining.len() && remaining[insert_at].group == Some(split_gid) {
                insert_at += 1;
            }
        }
        remaining.splice(insert_at..insert_at, extracted);
        self.tabs = remaining;
        if let Some(aid) = active_id
            && let Some(idx) = self.index_of(aid)
        {
            self.active = idx;
        }
        self.save_session(true);
        cx.notify();
    }

    /// Indique si cette fenêtre peut recevoir des onglets déplacés depuis une fenêtre `private`.
    pub(super) fn can_accept_tabs_from(&self, private: bool) -> bool {
        !self.is_app() && !matches!(self.mode, Mode::Viewer { .. }) && self.is_private() == private
    }

    /// Calcule la position de dépôt (`TabDrop`) correspondant à un point local client (pixels physiques).
    pub(super) fn compute_external_drop(&self, client_px: (i32, i32), scale: f32) -> TabDrop {
        let scale = scale.max(0.5);
        let pos = gpui::point(gpui::px(client_px.0 as f32 / scale), gpui::px(client_px.1 as f32 / scale));
        let vertical = self.settings().tab_layout == crate::settings::TabLayout::Vertical;
        let slots = self.tab_slot_bounds.borrow();
        // Si le curseur survole directement une pastille de groupe ou un onglet, on vise cet endroit exact.
        for slot in slots.iter() {
            if slot.bounds.contains(&pos) {
                if let Some(gid) = slot.group_header {
                    return TabDrop::IntoGroup(gid);
                }
                let center = slot.bounds.center();
                let after = if vertical { pos.y > center.y } else { pos.x > center.x };
                return TabDrop::At(if after { slot.index + 1 } else { slot.index });
            }
        }
        // Sur la bande d'onglets (entre deux onglets ou après le dernier), on trouve l'onglet le plus proche.
        let in_strip = if vertical { f32::from(pos.x) <= 260. } else { f32::from(pos.y) <= 56. };
        if in_strip && !slots.is_empty() {
            for slot in slots.iter() {
                let center = slot.bounds.center();
                if (!vertical && pos.x < center.x) || (vertical && pos.y < center.y) {
                    return TabDrop::At(slot.index);
                }
            }
        }
        TabDrop::At(self.tabs.len())
    }

    /// Met à jour l'indicateur visuel de dépôt sur une autre fenêtre TitanFox survolée pendant le glisser.
    pub(super) fn update_external_drag_hover(&mut self, cx: &mut Context<Self>) {
        if self.is_app() || matches!(self.mode, Mode::Viewer { .. }) {
            return;
        }
        let cursor = platform::cursor_position();
        let private = self.is_private();
        let my_hwnd = self.window_id;
        let others: Vec<(isize, gpui::WindowHandle<Browser>)> = cx
            .windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Browser>())
            .filter_map(|w| {
                let (hwnd, ok) = w.read(cx).ok().map(|b| (b.window_id, b.can_accept_tabs_from(private)))?;
                let hwnd = hwnd?;
                (ok && Some(hwnd) != my_hwnd).then_some((hwnd, w))
            })
            .collect();
        let candidate_hwnds: Vec<isize> = others.iter().map(|(h, _)| *h).collect();
        let hovered = cursor.and_then(|pt| platform::find_window_at(pt, &candidate_hwnds, my_hwnd));

        for (hwnd, handle) in others {
            let wanted = hovered.filter(|(hit, _)| *hit == hwnd).map(|(_, local_px)| local_px);
            let _ = handle.update(cx, |target, win, cx| {
                let drop = wanted.map(|px_pt| target.compute_external_drop(px_pt, win.scale_factor()));
                if target.external_tab_drop != drop {
                    target.external_tab_drop = drop;
                    cx.notify();
                }
            });
        }
    }

    /// Efface tout indicateur de dépôt externe sur les autres fenêtres.
    pub(super) fn clear_external_drag_hovers(&self, cx: &mut Context<Self>) {
        let my_hwnd = self.window_id;
        for w in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            if w.read(cx).ok().and_then(|b| b.window_id) == my_hwnd {
                continue;
            }
            let _ = w.update(cx, |target, _, cx| {
                if target.external_tab_drop.take().is_some() {
                    cx.notify();
                }
            });
        }
    }

    /// Reçoit un lot d'onglets (et groupes) déplacés depuis une autre fenêtre.
    pub(super) fn accept_transfer(
        &mut self,
        transfer: TabTransfer,
        drop: Option<TabDrop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if transfer.tabs.is_empty() {
            return;
        }
        self.external_tab_drop = None;
        let mut group_ids = Vec::with_capacity(transfer.groups.len());
        for g in transfer.groups {
            let gid = self.allocate_group_id();
            self.groups.push(groups::TabGroup {
                id: gid,
                title: g.title,
                color: g.color,
                collapsed: g.collapsed,
            });
            group_ids.push(gid);
        }

        let (mut insert_at, forced_group) = match drop {
            Some(TabDrop::IntoGroup(gid)) if self.group(gid).is_some() => {
                if let Some(g) = self.group_mut(gid) {
                    g.collapsed = false;
                }
                let at = self.group_range(gid).map_or(self.tabs.len(), |(_, last)| last + 1);
                (at, Some(gid))
            },
            Some(TabDrop::At(at)) => {
                let at = at.min(self.tabs.len());
                if at > 0 && at < self.tabs.len() {
                    let left = self.tabs[at - 1].group;
                    let right = self.tabs[at].group;
                    if let Some(split_gid) = left
                        && right == Some(split_gid)
                    {
                        if group_ids.is_empty() {
                            (at, Some(split_gid))
                        } else {
                            // On transfère déjà un groupe : ne pas couper le groupe existant.
                            let end = self.group_range(split_gid).map_or(at, |(_, last)| last + 1);
                            (end, None)
                        }
                    } else {
                        (at, None)
                    }
                } else {
                    (at, None)
                }
            },
            _ => (self.tabs.len(), None),
        };
        insert_at = insert_at.min(self.tabs.len());

        let mut incoming = Vec::with_capacity(transfer.tabs.len());
        for t in transfer.tabs {
            let id = self.allocate_tab_id();
            let mut tab = match InternalPage::from_url(&t.url) {
                Some(page) => Tab::page(id, page),
                None if t.url.is_empty() => Tab::page(id, InternalPage::NewTab),
                None => {
                    let mut web = Tab::web(id, t.url);
                    web.title = t.title;
                    web.zoom = t.zoom;
                    web.keep_awake = t.keep_awake;
                    web.muted = t.muted;
                    web.favicon = t.favicon;
                    web
                },
            };
            tab.group = t.group_index.and_then(|i| group_ids.get(i).copied()).or(forced_group);
            incoming.push(tab);
        }

        let incoming_len = incoming.len();
        self.tabs.splice(insert_at..insert_at, incoming);
        if insert_at <= self.active {
            self.active += incoming_len;
        }
        let target_active = (insert_at + transfer.active_index).min(self.tabs.len().saturating_sub(1));
        for i in insert_at..insert_at + incoming_len {
            if i != target_active {
                self.ensure_in_engine(i);
            }
        }
        self.ensure_groups_contiguous();
        self.clear_tab_selection();
        self.activate(target_active, window, cx);
        self.save_session(true);
        window.activate_window();
        if let Some(id) = self.window_id {
            platform::focus_window(id);
        }
    }

    /// Promeut une fenêtre secondaire en fenêtre principale quand l'ancienne principale
    /// se ferme après transfert de son dernier onglet.
    pub(super) fn promote_to_main(&mut self) {
        if self.mode == Mode::Window {
            self.mode = Mode::Main;
            self.save_session(true);
        }
    }

    /// Termine un glisser-déposer lâché hors de la barre locale : fusion dans une autre
    /// fenêtre TitanFox si survolée, sinon détachement dans une nouvelle fenêtre.
    pub(super) fn finish_external_drag(
        &mut self,
        payload: DragPayload,
        cursor: Option<(i32, i32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_external_drag_hovers(cx);
        if self.is_app() || matches!(self.mode, Mode::Viewer { .. }) {
            return;
        }
        let indices: Vec<usize> = match &payload {
            DragPayload::Tabs(ids) => {
                let set: HashSet<TabId> = ids.iter().copied().collect();
                self.tabs.iter().enumerate().filter_map(|(i, t)| set.contains(&t.id).then_some(i)).collect()
            },
            DragPayload::Group(gid) => {
                self.tabs.iter().enumerate().filter_map(|(i, t)| (t.group == Some(*gid)).then_some(i)).collect()
            },
        };
        if indices.is_empty() {
            return;
        }

        // 1. Vérifie si le curseur est au-dessus d'une autre fenêtre TitanFox compatible.
        let private = self.is_private();
        let my_hwnd = self.window_id;
        let others: Vec<(isize, gpui::WindowHandle<Browser>)> = cx
            .windows()
            .into_iter()
            .filter_map(|w| w.downcast::<Browser>())
            .filter_map(|w| {
                let (hwnd, ok) = w.read(cx).ok().map(|b| (b.window_id, b.can_accept_tabs_from(private)))?;
                let hwnd = hwnd?;
                (ok && Some(hwnd) != my_hwnd).then_some((hwnd, w))
            })
            .collect();
        let candidate_hwnds: Vec<isize> = others.iter().map(|(h, _)| *h).collect();
        if let Some((hit_hwnd, local_px)) = cursor.and_then(|pt| platform::find_window_at(pt, &candidate_hwnds, my_hwnd))
            && let Some((_, target_handle)) = others.into_iter().find(|(h, _)| *h == hit_hwnd)
        {
            let transfer = self.build_transfer(&indices);
            let moved_ids: Vec<TabId> = indices.iter().map(|&i| self.tabs[i].id).collect();
            let emptying = indices.len() == self.tabs.len();
            let was_main = self.mode == Mode::Main;
            let _ = target_handle.update(cx, |target, target_window, cx| {
                let drop = Some(target.compute_external_drop(local_px, target_window.scale_factor()));
                target.accept_transfer(transfer, drop, target_window, cx);
                if emptying && was_main {
                    target.promote_to_main();
                }
            });
            if emptying {
                self.forget_session();
                self.closing_for_merge = true;
                for tab in &self.tabs {
                    if tab.in_engine {
                        self.send(ShellMsg::CloseTab { id: tab.id });
                    }
                }
                window.remove_window();
            } else {
                self.remove_tabs_for_transfer(&moved_ids, window, cx);
            }
            return;
        }

        // 2. Sinon (lâché sur le bureau ou une autre application) : détachement dans une nouvelle fenêtre,
        // seulement s'il reste au moins un onglet dans la fenêtre d'origine.
        if indices.len() >= self.tabs.len() {
            return;
        }
        let transfer = self.build_transfer(&indices);
        let moved_ids: Vec<TabId> = indices.iter().map(|&i| self.tabs[i].id).collect();
        let scale = window.scale_factor();
        let is_private = self.is_private();
        self.remove_tabs_for_transfer(&moved_ids, window, cx);
        crate::open_detached_transfer(transfer, cursor, scale, is_private, cx);
    }

    /// Retire des onglets qui viennent d'être transférés vers une autre fenêtre (sans les mettre
    /// dans l'historique des onglets fermés `Ctrl+Maj+T`).
    fn remove_tabs_for_transfer(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let id_set: HashSet<TabId> = ids.iter().copied().collect();
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let old_active = self.active;
        let mut remaining = Vec::with_capacity(self.tabs.len());
        for tab in std::mem::take(&mut self.tabs) {
            if id_set.contains(&tab.id) {
                self.drop_permission_prompts(tab.id);
                self.selected_tabs.remove(&tab.id);
                if tab.in_engine {
                    self.send(ShellMsg::CloseTab { id: tab.id });
                }
            } else {
                remaining.push(tab);
            }
        }
        self.tabs = remaining;
        self.prune_splits();
        self.prune_empty_groups();
        self.clear_tab_selection();
        if self.tabs.is_empty() {
            if matches!(self.mode, Mode::App(_) | Mode::Window | Mode::Private) {
                self.forget_session();
                self.closing_for_merge = true;
                window.remove_window();
                return;
            }
            let id = self.allocate_tab_id();
            self.tabs.push(Tab::page(id, InternalPage::NewTab));
            self.active = 0;
            self.activate(0, window, cx);
        } else if let Some(new_active) = active_id.and_then(|aid| self.index_of(aid)) {
            self.active = new_active;
            self.sync_content();
            self.save_session(true);
            cx.notify();
        } else {
            self.active = old_active.min(self.tabs.len() - 1);
            self.activate(self.active, window, cx);
            self.save_session(true);
        }
    }

    /// Détache un ou plusieurs onglets dans une nouvelle fenêtre (menu contextuel).
    pub(super) fn detach_tabs(
        &mut self,
        ids: Vec<TabId>,
        origin_px: Option<(i32, i32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_app() {
            return;
        }
        let id_set: HashSet<TabId> = ids.into_iter().collect();
        let indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| id_set.contains(&t.id).then_some(i))
            .collect();
        if indices.is_empty() || indices.len() >= self.tabs.len() {
            return;
        }
        let transfer = self.build_transfer(&indices);
        let moved_ids: Vec<TabId> = indices.iter().map(|&i| self.tabs[i].id).collect();
        let scale = window.scale_factor();
        let is_private = self.is_private();
        self.remove_tabs_for_transfer(&moved_ids, window, cx);
        crate::open_detached_transfer(transfer, origin_px, scale, is_private, cx);
    }

    /// Détache un groupe entier dans une nouvelle fenêtre.
    pub(super) fn detach_group(
        &mut self,
        gid: groups::GroupId,
        origin_px: Option<(i32, i32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<TabId> = self.tabs.iter().filter(|t| t.group == Some(gid)).map(|t| t.id).collect();
        self.detach_tabs(ids, origin_px, window, cx);
    }

    /// Ferme tous les onglets sélectionnés (ou l'onglet actif s'il n'y a pas de sélection multiple).
    fn close_selected_or_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_tabs.len() > 1 {
            let ids: Vec<TabId> = self
                .tabs
                .iter()
                .filter(|t| self.selected_tabs.contains(&t.id))
                .map(|t| t.id)
                .collect();
            self.close_tabs_by_ids(&ids, window, cx);
        } else {
            self.close_tab(self.active, window, cx);
        }
    }

    /// Ferme un ensemble d'onglets par identifiant.
    pub(super) fn close_tabs_by_ids(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let id_set: HashSet<TabId> = ids.iter().copied().collect();
        if id_set.is_empty() {
            return;
        }
        let count_to_close = self.tabs.iter().filter(|t| id_set.contains(&t.id)).count();
        if matches!(self.mode, Mode::App(_) | Mode::Window) && count_to_close >= self.tabs.len() {
            if self.mode == Mode::Window {
                self.record_window_close(window, cx);
            }
            window.remove_window();
            return;
        }
        // Deux pages côte à côte : celle qui reste prend la main.
        if let Some(beside) = self.beside_index()
            && id_set.contains(&self.tabs[self.active].id)
            && !id_set.contains(&self.tabs[beside].id)
        {
            self.activate(beside, window, cx);
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let old_active = self.active;
        let mut remaining = Vec::with_capacity(self.tabs.len());
        for tab in std::mem::take(&mut self.tabs) {
            if id_set.contains(&tab.id) {
                self.drop_permission_prompts(tab.id);
                self.selected_tabs.remove(&tab.id);
                if tab.in_engine {
                    self.send(ShellMsg::CloseTab { id: tab.id });
                }
                if tab.is_web() && !tab.url.is_empty() {
                    self.closed_tabs.push(tab.url);
                    if self.closed_tabs.len() > MAX_CLOSED_TABS {
                        self.closed_tabs.remove(0);
                    }
                }
            } else {
                remaining.push(tab);
            }
        }
        self.tabs = remaining;
        self.prune_splits();
        self.prune_empty_groups();
        if self.selected_tabs.len() <= 1 {
            self.clear_tab_selection();
        }
        if self.tabs.is_empty() {
            let id = self.allocate_tab_id();
            self.tabs.push(Tab::page(id, InternalPage::NewTab));
            self.active = 0;
            self.activate(0, window, cx);
        } else if let Some(new_active) = active_id.and_then(|aid| self.index_of(aid)) {
            self.active = new_active;
            self.sync_content();
            self.save_session(true);
            cx.notify();
        } else {
            self.active = old_active.min(self.tabs.len() - 1);
            self.activate(self.active, window, cx);
            self.save_session(true);
        }
    }

    fn duplicate_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let (content, url, zoom, group) = {
            let source = &self.tabs[index];
            (source.content.clone(), source.url.clone(), source.zoom, source.group)
        };
        let new_id = self.allocate_tab_id();
        let mut copy = match content {
            TabContent::Web => Tab::web(new_id, url),
            TabContent::Page(page) => Tab::page(new_id, page),
        };
        copy.zoom = zoom;
        copy.group = group;
        self.tabs.insert(index + 1, copy);
        if index < self.active {
            self.active += 1;
        }
        self.clear_tab_selection();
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
            // Aperçu de l'onglet quitté pour la carte au survol, pris tant
            // qu'il est encore affiché (le moteur n'en prend plus après
            // chaque navigation).
            let settings = self.settings();
            if settings.tab_hover == crate::settings::TabHover::Card
                && settings.tab_hover_preview
                && let Some(previous) = self.tabs.get(self.active).filter(|tab| tab.is_web() && tab.in_engine)
            {
                self.send(ShellMsg::CaptureTabPreview { id: previous.id });
            }
        }
        if self.fullscreen == Some(Fullscreen::Page) && index != self.active {
            let id = self.tabs[self.active].id;
            self.send(ShellMsg::ExitPageFullscreen { id });
            self.exit_fullscreen(window);
        }
        self.active = index;
        self.tabs[index].last_active = Instant::now();
        self.confirm_clear_history = false;
        self.leave_passwords_page(cx);
        self.close_password_popup(cx);
        self.leave_forms(cx);
        self.notice = None;
        self.close_overlay(cx);
        self.close_suggestions(cx);
        self.retarget_inspector(window, cx);
        self.ensure_in_engine(index);
        if let Some(beside) = self.beside_index() {
            self.tabs[beside].last_active = Instant::now();
            self.ensure_in_engine(beside);
        }
        // Un onglet recréé dans le moteur doit être réaffiché.
        self.engine_active = None;
        let tab = &self.tabs[index];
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
        let title = match self.profile_title().filter(|_| !self.is_app()) {
            Some(profile) => format!("{title} ({profile})"),
            None => title,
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
            if self.mode == Mode::Window {
                self.record_window_close(window, cx);
            }
            window.remove_window();
            return;
        }
        let tab = self.tabs.remove(index);
        self.drop_permission_prompts(tab.id);
        self.selected_tabs.remove(&tab.id);
        if self.selected_tabs.len() <= 1 {
            self.clear_tab_selection();
        }
        self.prune_empty_groups();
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
        self.clear_tab_selection();
        let count = self.tabs.len();
        let next = if forward { (self.active + 1) % count } else { (self.active + count - 1) % count };
        self.activate(next, window, cx);
    }

    /// `index` à partir de 0 ; au-delà du nombre d'onglets : le dernier.
    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_tab_selection();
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
        if let Some(destination) = omnibox::resolve(input, &self.settings().engines()) {
            self.navigate(destination, window, cx);
        }
    }

    /// Affiche une page interne : dans son onglet si elle est déjà ouverte,
    /// à la place d'un « Nouvel onglet » vide, sinon dans un nouvel onglet.
    fn show_page(&mut self, page: InternalPage, window: &mut Window, cx: &mut Context<Self>) {
        // Fenêtre d'application (PWA) : sans onglets, les pages de TitanFox
        // (extensions, réglages…) s'ouvrent dans la fenêtre principale.
        if self.is_app() && page != InternalPage::NewTab {
            crate::open_in_main_window(page.url().to_owned(), cx);
            return;
        }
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

    /// Garde de quoi comprendre une page figée. Sur Mac, `sample` note où son
    /// processus est bloqué (`logs/page-figee.txt`, sans contenu de la page).
    fn record_frozen_page(&self, index: usize, pid: Option<u32>) {
        let host = host_of(&self.tabs[index].url).unwrap_or_default();
        log::warn!("la page de {host} ne répond plus (processus {pid:?})");
        #[cfg(target_os = "macos")]
        if let Some(pid) = pid {
            let file = self.profile.logs_dir().join("page-figee.txt");
            let started = std::process::Command::new("/usr/bin/sample")
                .args([&pid.to_string(), "2", "-mayDie", "-file"])
                .arg(file)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match started {
                // Attendu à part : sans cela, il resterait en processus « zombie ».
                Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
                Err(error) => log::warn!("relevé de la page figée : {error}"),
            }
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let index = self.active;
        if self.tabs[index].is_web() && (self.tabs[index].crashed.is_some() || self.tabs[index].frozen != Frozen::No) {
            // L'onglet a planté ou ne répond plus : on le recrée dans le moteur.
            let id = self.tabs[index].id;
            self.send(ShellMsg::CloseTab { id });
            self.tabs[index].in_engine = false;
            self.ensure_in_engine(index);
            self.engine_active = None;
            self.sync_content();
        } else if let Some(tab) = self.active_web_tab() {
            self.send(ShellMsg::Reload { id: tab.id });
        }
        cx.notify();
    }

    /// Recharge sans rien reprendre du cache ; `clear` : le vide d'abord.
    fn hard_reload(&mut self, clear: bool, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        // Page plantée ou figée : à recréer, comme avec Actualiser.
        if tab.crashed.is_some() || tab.frozen != Frozen::No {
            self.reload(cx);
        } else if let Some(tab) = self.active_web_tab() {
            self.send(ShellMsg::HardReload { id: tab.id, clear });
            cx.notify();
        }
    }

    /// Cookies et données du site affiché, puis rechargement.
    fn clear_site_data(&mut self, origin: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_web_tab() {
            log::info!("données du site effacées à la demande de l'utilisateur");
            self.send(ShellMsg::ClearSiteData { id: tab.id, origin });
            cx.notify();
        }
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
            // macOS : GPUI ne donne le clavier qu'à la page qui a son focus.
            #[cfg(target_os = "macos")]
            match self.active_native_page() {
                Some(page) => window.focus(&page.focus_handle(cx), cx),
                None => self.focus_native_page = true,
            }
            self.send(ShellMsg::FocusContent);
        }
    }

    /// macOS : confie à GPUI les pages que le moteur WebKit vient de créer, et
    /// rend celles des onglets fermés ou endormis.
    #[cfg(target_os = "macos")]
    fn adopt_native_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else {
            self.native_pages.clear();
            return;
        };
        let adopted = engine.adopt_native_pages(window, cx);
        if !adopted.is_empty() {
            let background = Theme::get(cx).surface;
            for (id, page) in adopted {
                // Couleur montrée le temps que la page suive un redimensionnement.
                page.set_background(background, cx);
                self.native_pages.insert(id, page);
            }
        }
        let tabs = &self.tabs;
        self.native_pages.retain(|id, _| tabs.iter().any(|tab| tab.id == *id && tab.in_engine));
        if std::mem::take(&mut self.focus_native_page)
            && self.shows_web_content()
            && let Some(page) = self.active_native_page()
        {
            // Pas de changement de focus pendant le dessin : juste après.
            let handle = page.focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
    }

    /// macOS : la page de l'onglet actif, telle que GPUI l'affiche.
    #[cfg(target_os = "macos")]
    pub(crate) fn active_native_page(&self) -> Option<gpui::NativeView> {
        self.native_page(self.active)
    }

    /// macOS : la page de l'onglet `index` (celle d'à côté comprise).
    #[cfg(target_os = "macos")]
    pub(crate) fn native_page(&self, index: usize) -> Option<gpui::NativeView> {
        self.native_pages.get(&self.tabs.get(index)?.id).cloned()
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
            TextInputEvent::Changed(text) => {
                self.suggest.home = false;
                self.on_address_typed(text.clone(), window, cx);
            },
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
        // Mêmes suggestions que la barre d'adresse, sous ce champ.
        match event {
            TextInputEvent::Submit(text) => self.submit_address(text.clone(), window, cx),
            TextInputEvent::Changed(text) => {
                self.suggest.home = true;
                self.on_address_typed(text.clone(), window, cx);
            },
            TextInputEvent::Cancel if self.suggest.open => {
                let typed = self.suggest.typed.clone();
                self.close_suggestions(cx);
                self.new_tab_search.update(cx, |input, cx| input.set_text(typed, cx));
            },
            TextInputEvent::Cancel => {},
            TextInputEvent::Blurred => {
                if self.suggest.home {
                    self.close_suggestions(cx);
                }
            },
            TextInputEvent::Up => self.move_suggestion(false, cx),
            TextInputEvent::Down => self.move_suggestion(true, cx),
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
        #[cfg(target_os = "macos")]
        self.adopt_native_pages(window, cx);
        self.sync_edge(window, cx);
        self.render_window(window, cx)
            .key_context("Browser")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                if !this.is_app() {
                    this.new_tab(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_selected_or_active(window, cx)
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
            .on_action(cx.listener(|this, _: &HardReload, _, cx| this.hard_reload(false, cx)))
            .on_action(cx.listener(|this, _: &ToggleEdge, _, cx| this.toggle_edge(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &ToggleBookmark, window, cx| this.toggle_bookmark(window, cx)))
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
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.on_shortcut(Shortcut::OpenFile, window, cx)))
            .on_action(cx.listener(|this, _: &NewPrivateWindow, window, cx| {
                this.on_shortcut(Shortcut::NewPrivateWindow, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowDownloads, window, cx| {
                this.on_shortcut(Shortcut::ShowDownloads, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleReader, window, cx| this.toggle_reader(window, cx)))
            .on_action(cx.listener(|this, _: &DismissOverlay, _, cx| {
                if this.overlay.is_some() {
                    this.close_overlay(cx);
                } else if !this.selected_tabs.is_empty() {
                    this.clear_tab_selection();
                    cx.notify();
                }
                if let Some(inspector) = this.inspector.as_mut() {
                    inspector.picking = false;
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                this.drag_inspector(event, cx);
                this.drag_side_panel_resize(event, cx);
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.inspector_drag {
                        this.inspector_drag = false;
                        this.settings.save();
                        cx.notify();
                    }
                    if this.side_panel.resizing {
                        this.side_panel.resizing = false;
                        this.settings.save();
                        this.sync_side_panel_bounds();
                        cx.notify();
                    }
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_frozen_page_is_shown_then_waited_for() {
        use super::{FROZEN_REMINDER, Frozen, Instant};
        assert_eq!(Frozen::No.update(true), Frozen::Shown);
        let waiting = Frozen::Waiting(Instant::now());
        assert_eq!(waiting.update(true), waiting, "la question ne revient pas aussitôt");
        if let Some(long_ago) = Instant::now().checked_sub(FROZEN_REMINDER) {
            assert_eq!(Frozen::Waiting(long_ago).update(true), Frozen::Shown);
        }
        assert_eq!(Frozen::Shown.update(false), Frozen::No);
    }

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
            group_id: Some(3),
        };
        let tab = Tab::restored(7, &saved);
        assert!(tab.is_web() && tab.hibernated && !tab.loading);
        assert_eq!((tab.title.as_str(), tab.zoom, tab.group), ("A", 1.5, Some(3)));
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

    #[test]
    fn dominant_favicon_color_picks_brand_over_neutral_and_skips_monochrome() {
        // Icône style YouTube : carré rouge vif avec triangle blanc au centre.
        let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([220, 20, 20, 255]));
        for y in 5..11 {
            for x in 5..11 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let color = dominant_favicon_color(png.get_ref()).unwrap();
        let (r, g, b) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
        assert!(r > 200 && g < 40 && b < 40, "attendu rouge vif, obtenu #{color:06x}");

        // Icône purement monochrome (noir et blanc) : renvoie None pour laisser la couleur du site.
        let mono = image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 30, 30, 255]));
        let mut mono_png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(mono).write_to(&mut mono_png, image::ImageFormat::Png).unwrap();
        assert_eq!(dominant_favicon_color(mono_png.get_ref()), None);
    }
}
