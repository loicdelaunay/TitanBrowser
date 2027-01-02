//! Réglages de l'utilisateur, enregistrés en JSON dans le profil.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
pub use titanfox_core::sync::{SyncSettings, TabsSync};
pub use titanfox_ipc::{DarkModeMode, FingerprintLevel, PerformanceConfig, PrivacyConfig, SiteDarkMode, TrackingLevel};

use crate::platform::GpuPreference;
use crate::theme::{ColorSource, Contrast, Density, ThemeMode, ThemeStyle};

/// Barre unique : côté des onglets, l'adresse et ses outils occupant l'autre.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabsSide {
    Left,
    #[default]
    Right,
}

/// Survol d'un onglet : carte d'aperçu ou infobulle simple.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabHover {
    /// Carte immédiate : titre, adresse, aperçu de la page, mémoire et processeur.
    #[default]
    Card,
    /// Infobulle du titre, après un court délai.
    Tooltip,
}

/// Onglet affiché quand celui qu'on regarde se ferme.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterClose {
    /// Le dernier regardé.
    LastUsed,
    /// Celui d'avant (à gauche, ou au-dessus).
    Left,
    /// Celui d'après (à droite, ou au-dessous).
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabLayout {
    /// Onglets en haut de la fenêtre.
    #[default]
    Horizontal,
    /// Onglets dans un rail latéral.
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Qwant,
    Brave,
    Google,
    Bing,
}

impl SearchEngine {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::DuckDuckGo, "DuckDuckGo"),
        (Self::Qwant, "Qwant"),
        (Self::Brave, "Brave Search"),
        (Self::Google, "Google"),
        (Self::Bing, "Bing"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(engine, _)| *engine == self).map_or("", |(_, name)| name)
    }

    /// Adresse des suggestions de recherche ; la requête encodée s'ajoute à
    /// la fin. Réponse au format OpenSearch (`["requête", ["suggestion", …]]`),
    /// sauf Qwant (objet JSON).
    pub fn suggest_prefix(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/ac/?type=list&q=",
            Self::Qwant => "https://api.qwant.com/v3/suggest?locale=fr_FR&q=",
            Self::Brave => "https://search.brave.com/api/suggest?q=",
            Self::Google => "https://suggestqueries.google.com/complete/search?client=firefox&q=",
            Self::Bing => "https://api.bing.com/osjson.aspx?query=",
        }
    }

    /// Adresse de recherche ; la requête encodée s'ajoute à la fin.
    pub fn query_prefix(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Qwant => "https://www.qwant.com/?q=",
            Self::Brave => "https://search.brave.com/search?q=",
            Self::Google => "https://www.google.com/search?q=",
            Self::Bing => "https://www.bing.com/search?q=",
        }
    }
}

/// Moteur qui affiche les pages.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    /// Servo, embarqué avec TitanFox.
    Servo,
    /// WebView du système : WebView2 (Chromium d'Edge) sous Windows (par défaut).
    #[default]
    System,
}

impl EngineKind {
    pub const ALL: [(Self, &'static str); 2] = [(Self::System, "WebView du système"), (Self::Servo, "Servo")];
}

/// Qui applique le bloqueur de publicités avec le WebView du système.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdblockEngine {
    /// Le moteur lui-même : TitanFox lui confie ses listes sous forme
    /// d'extension (`declarativeNetRequest`, comme uBlock Origin Lite).
    #[default]
    Native,
    /// TitanFox juge chaque requête (adblock-rust).
    Compat,
}

impl AdblockEngine {
    pub const ALL: [(Self, &'static str); 2] =
        [(Self::Native, "Intégré au moteur (rapide)"), (Self::Compat, "TitanFox (compatibilité)")];
}

/// Quand afficher la barre de favoris.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BarVisibility {
    #[default]
    Always,
    /// Seulement sur la page « Nouvel onglet ».
    NewTabOnly,
    Never,
}

impl BarVisibility {
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Always, "Toujours"),
        (Self::NewTabOnly, "Nouvel onglet"),
        (Self::Never, "Jamais"),
    ];
}

pub use titanfox_pages::catalog::{FILTER_CATALOG, default_filter_lists};

/// Adresse acceptable pour une liste ajoutée à la main.
pub fn valid_filter_list_url(input: &str) -> Option<String> {
    let url = url::Url::parse(input.trim()).ok()?;
    matches!(url.scheme(), "https" | "http").then(|| url.to_string())
}

/// Largeur maximale de la barre d'adresse / de recherche dans la barre d'outils.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressBarWidth {
    /// Étroite (760 px).
    Compact,
    /// Normale (990 px, +30 % — valeur par défaut).
    #[default]
    Normal,
    /// Large (1280 px).
    Wide,
    /// Toute la largeur disponible.
    Full,
}

impl AddressBarWidth {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Compact, "Étroite"),
        (Self::Normal, "Normale"),
        (Self::Wide, "Large"),
        (Self::Full, "Pleine"),
    ];

    /// Largeur maximale logique en pixels, ou `None` pour toute la largeur.
    pub fn max_px(self) -> Option<f32> {
        match self {
            Self::Compact => Some(760.),
            Self::Normal => Some(990.),
            Self::Wide => Some(1280.),
            Self::Full => None,
        }
    }
}

/// Force de l'optimisation réseau.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OptimizeLevel {
    /// Images allégées, à leurs dimensions.
    #[default]
    Balanced,
    /// Images nettement plus légères, les plus larges réduites.
    Maximum,
}

impl OptimizeLevel {
    /// Qualité des images et largeur maximale (0 : gardée).
    pub fn images(self) -> (u8, u32) {
        match self {
            OptimizeLevel::Balanced => (60, 0),
            OptimizeLevel::Maximum => (30, 1280),
        }
    }
}

/// Optimisation réseau : images et pages réduites par le serveur de synchronisation.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct OptimizeSettings {
    pub enabled: bool,
    pub level: OptimizeLevel,
    /// Demander aussi les pages des sites sans cookie.
    pub pages: bool,
    /// Octets que les sites auraient envoyés, et octets reçus.
    pub original_bytes: u64,
    pub received_bytes: u64,
}

impl Default for OptimizeSettings {
    fn default() -> Self {
        Self { enabled: false, level: OptimizeLevel::default(), pages: true, original_bytes: 0, received_bytes: 0 }
    }
}

/// État d'affichage du panneau latéral (cycle en 3 états sur le bouton de la barre).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidePanelVisibility {
    /// Complètement masqué.
    #[default]
    Hidden,
    /// Barre d'icônes seule à gauche pour ouvrir rapidement une page.
    IconsOnly,
    /// Barre d'icônes + panneau ouvert.
    Open,
}

impl SidePanelVisibility {
    pub fn next(self) -> Self {
        match self {
            Self::Hidden => Self::IconsOnly,
            Self::IconsOnly => Self::Open,
            Self::Open => Self::Hidden,
        }
    }
}

/// Mode d'ouverture du panneau latéral : pousse la page ou s'affiche par-dessus.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidePanelPlacement {
    /// Pousse le contenu de la page vers la droite.
    #[default]
    Push,
    /// Flotte par-dessus la page.
    Overlay,
}

/// Taille d'écran choisie en mode mobile pour un panneau latéral.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileSize {
    /// Compact (360 × 740).
    Compact,
    /// Standard (390 × 844).
    #[default]
    Standard,
    /// Grand (430 × 932).
    Large,
    /// Tablette portrait (768 × 1024).
    Tablet,
}

impl MobileSize {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Compact, "Compact (360 px)"),
        (Self::Standard, "Standard (390 px)"),
        (Self::Large, "Grand (430 px)"),
        (Self::Tablet, "Tablette (768 px)"),
    ];

    pub fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Compact => (360., 740.),
            Self::Standard => (390., 844.),
            Self::Large => (430., 932.),
            Self::Tablet => (768., 1024.),
        }
    }
}

fn default_panel_desktop_width() -> f32 {
    460.
}

/// Page web ou PWA enregistrée dans le panneau latéral.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SidePanelEntry {
    pub id: u64,
    pub title: String,
    pub url: String,
    /// Identifiant de la PWA installée si ce panneau lui est lié.
    #[serde(default)]
    pub app_id: Option<i64>,
    /// Affichage mobile (User-Agent + émulation mobile) ; sinon affichage PC.
    #[serde(default)]
    pub mobile: bool,
    /// Taille du téléphone en mode mobile.
    #[serde(default)]
    pub mobile_size: MobileSize,
    /// Affiche un cadre de smartphone autour de la page en mode mobile.
    #[serde(default)]
    pub phone_frame: bool,
    /// Empêche la mise en veille de ce panneau (reste actif en arrière-plan).
    #[serde(default)]
    pub keep_awake: bool,
    /// Met en avant les notifications / badges non lus de ce panneau.
    #[serde(default = "default_true")]
    pub highlight_notifications: bool,
    /// Largeur du panneau en mode PC (pixels logiques).
    #[serde(default = "default_panel_desktop_width")]
    pub desktop_width: f32,
}

fn default_true() -> bool {
    true
}

fn default_weather_city() -> String {
    "Paris".into()
}

/// Tâche rapide affichée sur la page d'accueil Bento Flow.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct HomeTask {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

/// Raccourci épinglé personnalisé sur la page d'accueil.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct HomeShortcut {
    pub title: String,
    pub url: String,
}

/// Configuration des widgets de la page d'accueil (Bento Flow).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct HomeSettings {
    #[serde(default = "default_true")]
    pub show_search: bool,
    #[serde(default = "default_true")]
    pub show_weather: bool,
    #[serde(default = "default_weather_city")]
    pub weather_city: String,
    #[serde(default)]
    pub weather_fahrenheit: bool,
    #[serde(default = "default_true")]
    pub show_shortcuts: bool,
    /// Carte des applications web installées.
    #[serde(default = "default_true")]
    pub show_apps: bool,
    #[serde(default)]
    pub custom_shortcuts: Vec<HomeShortcut>,
    #[serde(default = "default_true")]
    pub show_clock: bool,
    /// Rappel ou note affichée dans la pilule sous l'horloge (optionnel).
    #[serde(default)]
    pub clock_note: String,
    #[serde(default = "default_true")]
    pub show_tasks: bool,
    #[serde(default)]
    pub tasks: Vec<HomeTask>,
    #[serde(default = "default_true")]
    pub show_stats: bool,
}

impl Default for HomeSettings {
    fn default() -> Self {
        Self {
            show_search: true,
            show_weather: true,
            weather_city: default_weather_city(),
            weather_fahrenheit: false,
            show_shortcuts: true,
            show_apps: true,
            custom_shortcuts: Vec::new(),
            show_clock: true,
            clock_note: String::new(),
            show_tasks: true,
            tasks: Vec::new(),
            show_stats: true,
        }
    }
}

pub use titanfox_pages::dark::DarkModeSettings;
pub use titanfox_pages::reader::{ReaderLook, ReaderSettings, ReaderTheme};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub theme_mode: ThemeMode,
    pub color: ColorSource,
    pub style: ThemeStyle,
    pub contrast: Contrast,
    pub tab_layout: TabLayout,
    /// Onglets en haut sur la même ligne que la barre d'adresse. À part de
    /// `tab_layout` : les versions plus anciennes l'ignorent sans rien perdre.
    pub tabs_in_toolbar: bool,
    /// Mac : fenêtre sur tout l'écran, autour de l'encoche. Propre à cet
    /// appareil, comme `edge_prompt_done` (proposé une seule fois).
    pub edge_to_edge: bool,
    pub edge_prompt_done: bool,
    /// Bord à bord : le Dock reste affiché, la fenêtre s'arrête à son bord.
    /// Demandé à la première utilisation (`edge_dock_asked`).
    pub edge_keep_dock: bool,
    pub edge_dock_asked: bool,
    /// Journal des onglets et « Copier les logs » (voir `browser::dev_log`).
    pub developer_mode: bool,
    /// Applications web (adresse de départ) affichées bord à bord.
    pub edge_apps: std::collections::BTreeSet<String>,
    pub tabs_side: TabsSide,
    /// Part de la largeur donnée aux onglets, en pour cent.
    pub tabs_share: u8,
    /// Rail des onglets verticaux réduit aux icônes.
    pub rail_collapsed: bool,
    pub search_engine: SearchEngine,
    /// Moteurs ajoutés et mots-clés (voir `search_engines`).
    pub custom_search: crate::search_engines::SearchSettings,
    /// Raccourcis clavier changés (voir `titanfox_ipc::shortcuts`), propres à
    /// cet appareil : ils dépendent du système et du clavier.
    pub shortcuts: titanfox_ipc::shortcuts::Overrides,
    pub adblock_enabled: bool,
    /// URL des listes de filtres du bloqueur.
    pub filter_lists: Vec<String>,
    pub gpu: GpuPreference,
    /// Serveur MCP local pour piloter le navigateur (désactivé par défaut).
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    /// Le serveur MCP accepte les autres appareils du réseau local (avec une
    /// clé qui a ce droit).
    pub mcp_lan: bool,
    /// Prévenir quand un assistant se met à piloter le navigateur.
    pub mcp_notice: bool,
    /// Rouvrir les onglets de la dernière fois.
    pub restore_session: bool,
    /// Mise en veille des onglets inactifs (0 : jamais).
    pub hibernate_after_minutes: u32,
    /// Taille maximale du cache HTTP.
    pub cache_size_mb: u64,
    /// Démarrer avec le système et rester en arrière-plan à la fermeture.
    pub background_mode: bool,
    /// La proposition de lancement en arrière-plan a reçu une réponse.
    pub background_prompt_done: bool,
    pub check_updates: bool,
    /// Intervalle entre deux recherches automatiques de mise à jour, en minutes.
    pub update_check_minutes: u32,
    /// Une nouvelle version est téléchargée en arrière-plan puis installée
    /// au redémarrage suivant.
    pub auto_download_updates: bool,
    pub include_prereleases: bool,
    /// Espacements et tailles de l'interface.
    pub density: Density,
    pub bookmarks_bar: BarVisibility,
    /// Dossier affiché dans la barre de favoris (`None` : détecté, voir
    /// `Browser::bar_folder`).
    pub bookmarks_bar_folder: Option<String>,
    /// Noms des favoris dans la barre (sinon, icônes seules).
    pub bookmarks_bar_labels: bool,
    pub smooth_scrolling: bool,
    /// Suggestions du moteur de recherche dans la barre d'adresse.
    pub search_suggestions: bool,
    /// Complétion de l'adresse pendant la frappe.
    pub inline_autocomplete: bool,
    /// Sites où le bloqueur ne bloque rien.
    pub adblock_exceptions: Vec<String>,
    /// Correctif des couleurs d'icônes SVG des sites (voir le module `compat` du moteur).
    pub svg_color_fix: bool,
    /// Serveur de débogage distant pour les outils de développement de Firefox.
    pub remote_devtools: bool,
    pub remote_devtools_port: u16,
    /// Inspecteur : hauteur du panneau, en fraction de la zone de page.
    pub inspector_height: f32,
    /// Moteur de rendu des pages.
    pub engine: EngineKind,
    /// Extensions du dossier `extensions` du profil (WebView du système).
    pub webview_extensions: bool,
    /// Moteur du bloqueur avec le WebView du système (propre à cet appareil).
    pub adblock_engine: AdblockEngine,
    /// Identifiants des extensions épinglées dans la barre d'outils.
    pub pinned_extensions: Vec<String>,
    /// Zoom des pages sans zoom propre (1.0 = 100 %).
    pub default_zoom: f32,
    /// Chaque site garde le zoom choisi la dernière fois.
    pub zoom_per_site: bool,
    /// Dossier des téléchargements (`None` : « Téléchargements » de l'utilisateur).
    pub download_dir: Option<String>,
    /// Demander où enregistrer chaque fichier (sinon, le dossier des téléchargements).
    pub download_ask: bool,
    /// Téléchargement classique : écrit par le moteur web en une seule fois,
    /// comme dans Chrome, plutôt que par le gestionnaire (segments, reprise).
    pub download_classic: bool,
    /// Survol d'un onglet : carte d'aperçu (par défaut) ou infobulle simple.
    pub tab_hover: TabHover,
    /// Carte au survol : aperçu de la page.
    pub tab_hover_preview: bool,
    /// Carte au survol : mémoire et processeur de l'onglet.
    pub tab_hover_resources: bool,
    /// Croix de fermeture seulement au survol : le titre prend toute la largeur.
    pub tab_close_on_hover: bool,
    pub after_close: AfterClose,
    /// Navigateur annoncé aux sites (agent utilisateur et indices client).
    pub user_agent: titanfox_ipc::UserAgentPreset,
    /// Agent utilisateur complet du préréglage « Personnalisé ».
    pub custom_user_agent: String,
    /// Sur Mac, l'annonce « Chrome » d'avant la 0.5.22 a été remplacée une
    /// fois par « Safari » ; un choix fait depuis est gardé.
    pub user_agent_reviewed: bool,
    /// Paiements sur le Web (Payment Request) dans WebView2, expérimental.
    pub web_payments: bool,
    /// « Mes filtres » : règles du bloqueur de l'utilisateur (sites bloqués,
    /// éléments masqués…), au format des listes.
    pub user_filters: Vec<String>,
    /// Addons de TitanFox : actifs ou non, et leurs réglages.
    pub addons: titanfox_addons::States,
    /// Met à jour tout seul les addons livrés ou venus du catalogue.
    pub addons_auto_update: bool,
    /// Adresse du catalogue des addons (par défaut, celui de TitanFox sur GitHub).
    pub addons_catalogue: String,
    /// Fenêtres et onglets que les pages peuvent ouvrir.
    pub popup_level: titanfox_ipc::PopupLevel,
    /// Sites autorisés à ouvrir toutes leurs fenêtres.
    pub popup_sites: Vec<String>,
    /// Connexions simultanées par fichier (1 à 16).
    pub download_segments: u8,
    /// Téléchargements menés en même temps ; les autres attendent.
    pub download_concurrent: u8,
    /// Largeur maximale de la barre d'adresse dans la barre d'outils.
    pub address_bar_width: AddressBarWidth,
    /// Visibilité du panneau latéral (masqué, icônes seules, ouvert).
    pub side_panel_visibility: SidePanelVisibility,
    /// Mode d'ouverture du panneau latéral (pousse la page ou par-dessus).
    pub side_panel_placement: SidePanelPlacement,
    /// Identifiant du dernier panneau latéral actif.
    pub side_panel_active: Option<u64>,
    /// Pages et PWA enregistrées dans le panneau latéral.
    pub side_panels: Vec<SidePanelEntry>,
    /// Configuration des widgets de la page d'accueil (Bento Flow).
    pub home: HomeSettings,
    /// Nombre cumulé de requêtes publicitaires bloquées (affiché sur l'accueil).
    pub total_ads_blocked: u64,
    /// Teinte chaque onglet avec la couleur de la page ouverte (`theme-color`).
    pub tab_theme_color: bool,
    /// Protections de confidentialité avancées (style Brave Shields).
    pub privacy: PrivacyConfig,
    /// Vide le cache des pages à la fermeture du navigateur.
    pub clear_cache_on_exit: bool,
    /// Réglages de performances du navigateur et du rendu.
    pub performance: PerformanceConfig,
    /// Optimisation réseau, propre à cet appareil : elle dépend de sa connexion.
    pub optimize: OptimizeSettings,
    /// Module Mode sombre automatique (Dark Reader intégré) et anti-flashs blancs.
    pub dark_mode: DarkModeSettings,
    /// Synchronisation : ce que cet appareil synchronise (jamais synchronisé lui-même).
    pub sync: SyncSettings,
    /// Conservation de l'historique, en jours (0 : sans limite) ; au-delà,
    /// les pages sont oubliées, sur les autres appareils aussi.
    pub history_retention_days: u32,
    /// Mode lecture : présentation, sites toujours ouverts ainsi.
    pub reader: ReaderSettings,
    /// Lecture à voix haute : vitesse et voix, propres à cet appareil.
    pub read_aloud: titanfox_pages::aloud::AloudSettings,
    /// Traduction des pages, faite sur l'ordinateur.
    pub translate: TranslateSettings,
    /// Gestionnaire de mots de passe (le coffre est à part, chiffré).
    pub passwords: crate::passwords::PasswordSettings,
    /// DNS chiffré et proxy, propres à cet ordinateur.
    pub network: crate::network::NetworkSettings,
    /// Remplissage des adresses et des cartes bancaires (même coffre).
    pub forms: crate::passwords::FormSettings,
}

/// Traduction des pages (voir `browser/translate.rs`). Langues : codes des modèles (`en`, `zh-Hans`).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct TranslateSettings {
    /// Icône dans la barre d'adresse quand la page est dans une autre langue.
    pub suggest: bool,
    /// Langue de l'utilisateur.
    pub target: String,
    /// Toutes les langues sont traduites vers `target` sans demander.
    pub automatic: bool,
    /// Langues traduites sans demander.
    pub always: Vec<String>,
    /// Langues jamais proposées.
    pub never: Vec<String>,
    /// Sites où rien n'est proposé ni traduit.
    pub never_sites: Vec<String>,
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self { suggest: true, target: "fr".to_owned(), automatic: false, always: Vec::new(), never: Vec::new(), never_sites: Vec::new() }
    }
}

/// Navigateur annoncé par défaut : celui dont TitanFox a le moteur. Sur Mac,
/// Google Drive envoie à « Chrome » du code qui fige WebKit.
const DEFAULT_USER_AGENT: titanfox_ipc::UserAgentPreset =
    if cfg!(target_os = "macos") { titanfox_ipc::UserAgentPreset::Safari } else { titanfox_ipc::UserAgentPreset::Chrome };

impl Settings {
    /// Voir [`Settings::user_agent_reviewed`].
    fn review_user_agent(&mut self, mac: bool) {
        use titanfox_ipc::UserAgentPreset::{Chrome, Safari};
        if mac && !self.user_agent_reviewed && self.user_agent == Chrome {
            self.user_agent = Safari;
        }
        self.user_agent_reviewed = true;
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::default(),
            color: ColorSource::default(),
            style: ThemeStyle::default(),
            contrast: Contrast::default(),
            tab_layout: TabLayout::default(),
            tabs_in_toolbar: false,
            edge_to_edge: false,
            edge_prompt_done: false,
            edge_keep_dock: false,
            edge_dock_asked: false,
            developer_mode: false,
            edge_apps: Default::default(),
            tabs_side: TabsSide::default(),
            tabs_share: 45,
            rail_collapsed: false,
            search_engine: SearchEngine::default(),
            custom_search: Default::default(),
            shortcuts: Default::default(),
            adblock_enabled: true,
            filter_lists: default_filter_lists(),
            gpu: GpuPreference::default(),
            mcp_enabled: false,
            mcp_port: 47800,
            mcp_lan: false,
            mcp_notice: true,
            restore_session: true,
            hibernate_after_minutes: 30,
            cache_size_mb: 250,
            background_mode: false,
            background_prompt_done: false,
            check_updates: true,
            update_check_minutes: 60,
            auto_download_updates: true,
            include_prereleases: false,
            density: Density::default(),
            bookmarks_bar: BarVisibility::default(),
            bookmarks_bar_folder: None,
            bookmarks_bar_labels: true,
            smooth_scrolling: true,
            search_suggestions: true,
            inline_autocomplete: true,
            adblock_exceptions: Vec::new(),
            svg_color_fix: true,
            remote_devtools: false,
            remote_devtools_port: 6080,
            inspector_height: 0.4,
            engine: EngineKind::default(),
            webview_extensions: false,
            adblock_engine: AdblockEngine::default(),
            pinned_extensions: Vec::new(),
            default_zoom: 1.0,
            zoom_per_site: true,
            download_dir: None,
            download_ask: false,
            download_classic: false,
            tab_hover: TabHover::Card,
            tab_hover_preview: true,
            tab_hover_resources: true,
            tab_close_on_hover: false,
            after_close: AfterClose::default(),
            user_agent: DEFAULT_USER_AGENT,
            custom_user_agent: String::new(),
            user_agent_reviewed: false,
            web_payments: false,
            user_filters: Vec::new(),
            addons: titanfox_addons::States::new(),
            addons_auto_update: true,
            addons_catalogue: titanfox_addons::catalogue::DEFAULT_URL.to_owned(),
            popup_level: titanfox_ipc::PopupLevel::default(),
            popup_sites: Vec::new(),
            download_segments: 8,
            download_concurrent: 3,
            address_bar_width: AddressBarWidth::default(),
            side_panel_visibility: SidePanelVisibility::default(),
            side_panel_placement: SidePanelPlacement::default(),
            side_panel_active: None,
            side_panels: Vec::new(),
            home: HomeSettings::default(),
            total_ads_blocked: 0,
            tab_theme_color: false,
            privacy: PrivacyConfig::default(),
            clear_cache_on_exit: false,
            performance: PerformanceConfig::default(),
            optimize: OptimizeSettings::default(),
            dark_mode: DarkModeSettings::default(),
            sync: SyncSettings::default(),
            history_retention_days: crate::store::DEFAULT_HISTORY_RETENTION_DAYS,
            reader: ReaderSettings::default(),
            read_aloud: Default::default(),
            translate: TranslateSettings::default(),
            passwords: crate::passwords::PasswordSettings::default(),
            network: crate::network::NetworkSettings::default(),
            forms: crate::passwords::FormSettings::default(),
        }
    }
}

impl Settings {
    /// Chaîne compacte d'options de démarrage transmise au moteur via `ENV_ENGINE_FLAGS`.
    pub fn engine_flags_env(&self) -> String {
        let mut flags = Vec::new();
        if !self.performance.hardware_acceleration {
            flags.push("no_hw_accel");
        }
        if self.performance.gpu_rasterization {
            flags.push("gpu_raster");
        }
        if !self.performance.background_throttling {
            flags.push("no_bg_throttle");
        }
        if !self.performance.dns_prefetch {
            flags.push("no_dns_prefetch");
        }
        if self.privacy.block_webrtc_leak {
            flags.push("webrtc_block");
        }
        if self.web_payments {
            flags.push("web_payments");
        }
        // Remplacé par le port du relais au lancement du moteur.
        if self.network.active() {
            flags.push(crate::network::ENGINE_FLAG);
        }
        flags.join(",")
    }
}

/// Réglages et emplacement du fichier qui les conserve.
pub struct SettingsFile {
    path: PathBuf,
    pub settings: Settings,
}

impl SettingsFile {
    /// Charge les réglages ; un fichier absent ou illisible donne les
    /// réglages par défaut (le fichier illisible est conservé à côté).
    pub fn load(profile_dir: &Path) -> Self {
        let path = profile_dir.join("settings.json");
        let mut settings: Settings = match fs::read_to_string(&path) {
            // Un éditeur de texte peut ajouter une marque d'ordre des octets.
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|error| {
                log::warn!("settings.json illisible ({error}) : réglages par défaut");
                let _ = fs::copy(&path, path.with_extension("json.invalide"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        settings.review_user_agent(cfg!(target_os = "macos"));
        Self { path, settings }
    }

    pub fn save(&self) {
        if let Err(error) = self.try_save() {
            log::error!("réglages non enregistrés : {error}");
        }
    }

    fn try_save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.settings).map_err(std::io::Error::other)?;
        // Écriture puis renommage : une coupure ne laisse pas un fichier tronqué.
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mac_announces_its_own_engine_unless_chosen_otherwise() {
        use titanfox_ipc::UserAgentPreset::{Chrome, Firefox, Safari};
        let reviewed = |user_agent, user_agent_reviewed, mac| {
            let mut settings = Settings { user_agent, user_agent_reviewed, ..Settings::default() };
            settings.review_user_agent(mac);
            assert!(settings.user_agent_reviewed);
            settings.user_agent
        };
        assert_eq!(reviewed(Chrome, false, true), Safari);
        assert_eq!(reviewed(Chrome, true, true), Chrome, "choisi depuis, malgré l'avertissement");
        assert_eq!(reviewed(Firefox, false, true), Firefox);
        assert_eq!(reviewed(Chrome, false, false), Chrome, "Windows : le moteur est bien celui de Chrome");
    }

    #[test]
    fn filter_catalog_defaults_and_custom_urls() {
        let defaults = default_filter_lists();
        assert_eq!(defaults.len(), 3);
        assert!(defaults.iter().all(|url| url.starts_with("https://")));
        let mut urls: Vec<&str> = FILTER_CATALOG.iter().map(|list| list.url).collect();
        urls.sort();
        urls.dedup();
        assert_eq!(urls.len(), FILTER_CATALOG.len());
        assert_eq!(valid_filter_list_url(" https://exemple.fr/liste.txt "), Some("https://exemple.fr/liste.txt".into()));
        assert_eq!(valid_filter_list_url("ftp://exemple.fr/l.txt"), None);
        assert_eq!(valid_filter_list_url("pas une adresse"), None);
    }

    #[test]
    fn a_byte_order_mark_is_tolerated() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-bom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), "\u{feff}{\"engine\": \"servo\"}").unwrap();
        assert_eq!(SettingsFile::load(&dir).settings.engine, EngineKind::Servo);
        fs::remove_dir_all(dir).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titanfox-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = temp_dir("settings-missing");
        let file = SettingsFile::load(&dir);
        assert_eq!(file.settings, Settings { user_agent_reviewed: true, ..Settings::default() });
        assert!(file.settings.adblock_enabled);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("settings-roundtrip");
        let mut file = SettingsFile::load(&dir);
        file.settings.theme_mode = ThemeMode::Dark;
        file.settings.color = ColorSource::Seed(0x386A20);
        file.settings.tab_layout = TabLayout::Vertical;
        file.settings.gpu = GpuPreference::HighPerformance;
        file.settings.adblock_enabled = false;
        file.save();
        assert_eq!(SettingsFile::load(&dir).settings, file.settings);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_and_missing_fields_are_tolerated() {
        let dir = temp_dir("settings-partial");
        fs::write(dir.join("settings.json"), r#"{"tab_layout":"vertical","future_option":42}"#).unwrap();
        let file = SettingsFile::load(&dir);
        assert_eq!(file.settings.tab_layout, TabLayout::Vertical);
        assert_eq!(file.settings.search_engine, SearchEngine::DuckDuckGo);
        assert_eq!(file.settings.reader, ReaderSettings::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_file_falls_back_and_is_kept() {
        let dir = temp_dir("settings-corrupt");
        fs::write(dir.join("settings.json"), "{ pas du json").unwrap();
        let file = SettingsFile::load(&dir);
        assert_eq!(file.settings, Settings { user_agent_reviewed: true, ..Settings::default() });
        assert!(dir.join("settings.json.invalide").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dark_mode_schedule_handles_overnight_and_daytime_spans() {
        let overnight = DarkModeSettings {
            enabled: false,
            schedule_enabled: true,
            schedule_start_minutes: 20 * 60,
            schedule_end_minutes: 7 * 60,
            ..DarkModeSettings::default()
        };
        assert!(overnight.is_active_at(20 * 60));
        assert!(overnight.is_active_at(23 * 60 + 30));
        assert!(overnight.is_active_at(3 * 60));
        assert!(!overnight.is_active_at(7 * 60));
        assert!(!overnight.is_active_at(14 * 60));
        assert_eq!(DarkModeSettings::format_time(20 * 60), "20:00");
        assert_eq!(DarkModeSettings::format_time(7 * 60 + 30), "07:30");

        let daytime = DarkModeSettings {
            enabled: false,
            schedule_enabled: true,
            schedule_start_minutes: 9 * 60,
            schedule_end_minutes: 17 * 60,
            ..DarkModeSettings::default()
        };
        assert!(daytime.is_active_at(12 * 60));
        assert!(!daytime.is_active_at(18 * 60));
    }
}
