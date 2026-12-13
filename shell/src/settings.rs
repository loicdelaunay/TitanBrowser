//! Réglages de l'utilisateur, enregistrés en JSON dans le profil.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
pub use titanfox_ipc::{
    DarkModeConfig, DarkModeMode, FingerprintLevel, PerformanceConfig, PrivacyConfig, SiteDarkMode,
    SiteDarkRule, TrackingLevel,
};

use crate::platform::GpuPreference;
use crate::theme::{ColorSource, Contrast, Density, ThemeMode, ThemeStyle};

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

/// Liste de filtres proposée par TitanFox.
pub struct FilterListInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub url: &'static str,
    /// Activée sur un profil neuf.
    pub default: bool,
}

/// Catalogue des listes de filtres connues, activables d'un clic.
pub const FILTER_CATALOG: [FilterListInfo; 12] = [
    FilterListInfo {
        name: "EasyList",
        description: "Publicités, la liste de référence.",
        url: "https://easylist.to/easylist/easylist.txt",
        default: true,
    },
    FilterListInfo {
        name: "EasyPrivacy",
        description: "Traqueurs et mesures d'audience.",
        url: "https://easylist.to/easylist/easyprivacy.txt",
        default: true,
    },
    FilterListInfo {
        name: "Liste FR",
        description: "Publicités des sites francophones.",
        url: "https://easylist-downloads.adblockplus.org/liste_fr.txt",
        default: true,
    },
    FilterListInfo {
        name: "uBlock filters",
        description: "Complément d'EasyList maintenu par uBlock Origin.",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.txt",
        default: false,
    },
    FilterListInfo {
        name: "uBlock Privacy",
        description: "Traqueurs supplémentaires (uBlock Origin).",
        url: "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
        default: false,
    },
    FilterListInfo {
        name: "uBlock Badware",
        description: "Sites malveillants ou trompeurs (uBlock Origin).",
        url: "https://ublockorigin.github.io/uAssets/filters/badware.txt",
        default: false,
    },
    FilterListInfo {
        name: "AdGuard Base",
        description: "Publicités, sans les règles déjà dans EasyList.",
        url: "https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt",
        default: false,
    },
    FilterListInfo {
        name: "AdGuard Français",
        description: "Publicités des sites en français (AdGuard).",
        url: "https://filters.adtidy.org/extension/ublock/filters/16.txt",
        default: false,
    },
    FilterListInfo {
        name: "Peter Lowe",
        description: "Serveurs de publicité et de pistage connus.",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=1&mimetype=plaintext",
        default: false,
    },
    FilterListInfo {
        name: "Fanboy Annoyances",
        description: "Fenêtres surgissantes, lettres d'information, widgets sociaux.",
        url: "https://secure.fanboy.co.nz/fanboy-annoyance.txt",
        default: false,
    },
    FilterListInfo {
        name: "EasyList Cookie",
        description: "Bandeaux de consentement aux cookies.",
        url: "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
        default: false,
    },
    FilterListInfo {
        name: "Online Malicious URL Blocklist",
        description: "Adresses de logiciels malveillants (URLhaus).",
        url: "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-ag-online.txt",
        default: false,
    },
];

pub fn default_filter_lists() -> Vec<String> {
    FILTER_CATALOG.iter().filter(|list| list.default).map(|list| list.url.to_owned()).collect()
}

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
            custom_shortcuts: Vec::new(),
            show_clock: true,
            clock_note: String::new(),
            show_tasks: true,
            tasks: Vec::new(),
            show_stats: true,
        }
    }
}

fn default_100() -> u8 {
    100
}

fn default_schedule_start() -> u16 {
    20 * 60
}

fn default_schedule_end() -> u16 {
    7 * 60
}

/// Configuration persistée du module Mode sombre automatique et protection anti-flashs blancs.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct DarkModeSettings {
    /// Activation manuelle globale du mode sombre sur les sites clairs.
    #[serde(default)]
    pub enabled: bool,
    /// N'applique pas de transformation sur les sites déjà sombres.
    #[serde(default = "default_true")]
    pub auto_detect_dark: bool,
    /// Empêche les flashs blancs au chargement et atténue les pages trop blanches.
    #[serde(default)]
    pub anti_white_flash: bool,
    /// Algorithme par défaut appliqué aux sites clairs.
    #[serde(default)]
    pub mode: DarkModeMode,
    #[serde(default = "default_100")]
    pub brightness: u8,
    #[serde(default = "default_100")]
    pub contrast: u8,
    #[serde(default)]
    pub sepia: u8,
    #[serde(default)]
    pub grayscale: u8,
    /// Active automatiquement le mode sombre pendant la plage horaire choisie.
    #[serde(default)]
    pub schedule_enabled: bool,
    /// Début de la plage horaire en minutes depuis minuit (ex. 20:00 = 1200).
    #[serde(default = "default_schedule_start")]
    pub schedule_start_minutes: u16,
    /// Fin de la plage horaire en minutes depuis minuit (ex. 07:00 = 420).
    #[serde(default = "default_schedule_end")]
    pub schedule_end_minutes: u16,
    /// Préférences mémorisées par nom d'hôte (mode choisi, forcé ou exclu).
    #[serde(default)]
    pub sites: BTreeMap<String, SiteDarkRule>,
}

impl Default for DarkModeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_detect_dark: true,
            anti_white_flash: false,
            mode: DarkModeMode::Dynamic,
            brightness: 100,
            contrast: 100,
            sepia: 0,
            grayscale: 0,
            schedule_enabled: false,
            schedule_start_minutes: default_schedule_start(),
            schedule_end_minutes: default_schedule_end(),
            sites: BTreeMap::new(),
        }
    }
}

impl DarkModeSettings {
    /// Vrai si `now_minutes` (0..1440) se trouve dans la plage `[start, end)`.
    /// Gère les plages à cheval sur minuit (ex. 20:00 → 07:00).
    pub fn is_in_schedule(&self, now_minutes: u16) -> bool {
        let now = now_minutes % 1440;
        let start = self.schedule_start_minutes % 1440;
        let end = self.schedule_end_minutes % 1440;
        if start == end {
            return true;
        }
        if start < end {
            now >= start && now < end
        } else {
            now >= start || now < end
        }
    }

    /// Vrai si le mode sombre global est actif à cet instant (manuel ou planifié).
    pub fn is_active_at(&self, now_minutes: u16) -> bool {
        self.enabled || (self.schedule_enabled && self.is_in_schedule(now_minutes))
    }

    /// Formate des minutes depuis minuit en « HH:MM ».
    pub fn format_time(minutes: u16) -> String {
        let m = minutes % 1440;
        format!("{:02}:{:02}", m / 60, m % 60)
    }

    /// Construit la charge utile IPC envoyée au moteur.
    pub fn to_ipc(&self, now_minutes: u16) -> DarkModeConfig {
        DarkModeConfig {
            active_now: self.is_active_at(now_minutes),
            auto_detect_dark: self.auto_detect_dark,
            anti_white_flash: self.anti_white_flash,
            mode: self.mode,
            brightness: self.brightness.clamp(50, 150),
            contrast: self.contrast.clamp(50, 150),
            sepia: self.sepia.min(100),
            grayscale: self.grayscale.min(100),
            sites: self.sites.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub theme_mode: ThemeMode,
    pub color: ColorSource,
    pub style: ThemeStyle,
    pub contrast: Contrast,
    pub tab_layout: TabLayout,
    /// Rail des onglets verticaux réduit aux icônes.
    pub rail_collapsed: bool,
    pub search_engine: SearchEngine,
    pub adblock_enabled: bool,
    /// URL des listes de filtres du bloqueur.
    pub filter_lists: Vec<String>,
    pub gpu: GpuPreference,
    /// Serveur MCP local pour piloter le navigateur (désactivé par défaut).
    pub mcp_enabled: bool,
    pub mcp_port: u16,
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
    /// Identifiants des extensions épinglées dans la barre d'outils.
    pub pinned_extensions: Vec<String>,
    /// Zoom des pages sans zoom propre (1.0 = 100 %).
    pub default_zoom: f32,
    /// Chaque site garde le zoom choisi la dernière fois.
    pub zoom_per_site: bool,
    /// Dossier des téléchargements (`None` : « Téléchargements » de l'utilisateur).
    pub download_dir: Option<String>,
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
    /// Module Mode sombre automatique (Dark Reader intégré) et anti-flashs blancs.
    pub dark_mode: DarkModeSettings,
    /// Synchronisation : ce que cet appareil synchronise (jamais synchronisé lui-même).
    pub sync: SyncSettings,
}

/// Synchronisation des onglets entre appareils.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabsSync {
    /// Les onglets de cet appareil restent ici.
    Off,
    /// Comme Chrome et Firefox : les onglets des autres appareils sont visibles
    /// et ouvrables d'ici, et ceux d'ici de là-bas.
    #[default]
    Devices,
    /// Les mêmes onglets sur tous les appareils en miroir.
    Mirror,
}

/// Réglages de synchronisation de cet appareil. Le compte (serveur,
/// identifiant, clés) est conservé à part, chiffré par le système.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct SyncSettings {
    /// Dernier serveur utilisé (prérempli à la connexion).
    pub server: String,
    /// Nom de cet appareil chez les autres.
    pub device_name: String,
    pub tabs: TabsSync,
    pub history: bool,
    /// Ancienneté maximale de l'historique synchronisé, en jours (0 : tout).
    pub history_days: u32,
    pub bookmarks: bool,
    /// Réglages partagés (thème, recherche, confidentialité…), hors réglages propres à l'appareil.
    pub settings: bool,
    /// Zoom et autorisations mémorisés par site.
    pub sites: bool,
    /// Applications web installées.
    pub apps: bool,
    /// Instantanés automatiques des onglets.
    pub snapshots: bool,
    pub snapshot_minutes: u32,
    /// Instantanés gardés par appareil.
    pub snapshot_keep: u32,
    /// Sessions d'onglets enregistrées sous un nom.
    pub sessions: bool,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            device_name: String::new(),
            tabs: TabsSync::default(),
            history: true,
            history_days: 90,
            bookmarks: true,
            settings: true,
            sites: true,
            apps: true,
            snapshots: true,
            snapshot_minutes: 60,
            snapshot_keep: 10,
            sessions: true,
        }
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
            rail_collapsed: false,
            search_engine: SearchEngine::default(),
            adblock_enabled: true,
            filter_lists: default_filter_lists(),
            gpu: GpuPreference::default(),
            mcp_enabled: false,
            mcp_port: 47800,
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
            pinned_extensions: Vec::new(),
            default_zoom: 1.0,
            zoom_per_site: true,
            download_dir: None,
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
            dark_mode: DarkModeSettings::default(),
            sync: SyncSettings::default(),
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
        let settings = match fs::read_to_string(&path) {
            // Un éditeur de texte peut ajouter une marque d'ordre des octets.
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_else(|error| {
                log::warn!("settings.json illisible ({error}) : réglages par défaut");
                let _ = fs::copy(&path, path.with_extension("json.invalide"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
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
        assert_eq!(file.settings, Settings::default());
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
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_file_falls_back_and_is_kept() {
        let dir = temp_dir("settings-corrupt");
        fs::write(dir.join("settings.json"), "{ pas du json").unwrap();
        let file = SettingsFile::load(&dir);
        assert_eq!(file.settings, Settings::default());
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
