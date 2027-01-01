//! Protocole entre le shell TitanFox (GPUI) et le processus moteur (Servo).
//!
//! Transport : une connexion TCP sur la boucle locale, ouverte par le moteur
//! vers le port que le shell lui passe au lancement. Chaque message est un
//! objet JSON sur une ligne. Le premier message du moteur doit être
//! [`EngineMsg::Hello`] avec le jeton reçu par variable d'environnement, sinon
//! le shell ferme la connexion.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

mod secret;
pub use secret::Secret;
pub mod shortcuts;

/// Variable d'environnement : port TCP local sur lequel le shell écoute.
pub const ENV_PORT: &str = "TITANFOX_IPC_PORT";
/// Variable d'environnement : jeton d'authentification de la connexion.
pub const ENV_TOKEN: &str = "TITANFOX_IPC_TOKEN";
/// Variable d'environnement : HWND (décimal) de la fenêtre du shell.
pub const ENV_PARENT_WINDOW: &str = "TITANFOX_PARENT_WINDOW";
/// Variable d'environnement : dossier des données du moteur (stockage des sites).
pub const ENV_PROFILE_DIR: &str = "TITANFOX_PROFILE_DIR";
/// Variable d'environnement : base SQLite partagée (cache HTTP, listes de filtres).
pub const ENV_DATABASE: &str = "TITANFOX_DATABASE";
/// Variable d'environnement : taille maximale du cache HTTP, en mégaoctets.
pub const ENV_CACHE_SIZE_MB: &str = "TITANFOX_CACHE_SIZE_MB";
/// Variable d'environnement : GPU demandé pour les pages (« auto »,
/// « power_saving », « high_performance »). Le moteur Servo suit la
/// préférence de Windows attachée à son exécutable ; le WebView du système
/// reçoit l'option correspondante de Chromium.
pub const ENV_GPU: &str = "TITANFOX_GPU";
/// Variable d'environnement : « 1 » pour une fenêtre de navigation privée :
/// rien n'est écrit sur le disque (cookies, cache, stockage des sites).
pub const ENV_PRIVATE: &str = "TITANFOX_PRIVATE";
/// Variable d'environnement : nom du dossier des données de WebView2 dans le
/// profil (cookies, connexions, stockage des sites et des extensions),
/// choisi par le shell (voir [`webview_folder`]).
pub const ENV_WEBVIEW_FOLDER: &str = "TITANFOX_WEBVIEW_FOLDER";
/// Dossier des données de WebView2 du navigateur, quels que soient le GPU et
/// le défilement fluide.
pub const WEBVIEW_FOLDER: &str = "webview2";
/// Début du nom des dossiers jetables des fenêtres privées.
pub const PRIVATE_WEBVIEW_FOLDER_PREFIX: &str = "webview2-prive-";

/// Ancien nom du dossier de WebView2, qui dépendait du GPU et du défilement
/// fluide (deux environnements aux options différentes ne peuvent pas
/// partager un dossier). Gardé pour les applications web qui ont leur
/// propre GPU, et pour reprendre l'ancien dossier du navigateur.
pub fn webview_folder(gpu: &str, smooth_scrolling: bool) -> String {
    let mut name = WEBVIEW_FOLDER.to_owned();
    match gpu {
        "high_performance" => name.push_str("-hp"),
        "power_saving" => name.push_str("-lp"),
        _ => {},
    }
    if !smooth_scrolling {
        name.push_str("-noss");
    }
    name
}

/// Variable d'environnement : « 1 » pour charger les extensions du dossier
/// `extensions` du profil (WebView du système).
pub const ENV_EXTENSIONS: &str = "TITANFOX_EXTENSIONS";
/// Variable d'environnement : « 1 » pour confier le bloqueur au moteur
/// (WebView du système) : une extension `declarativeNetRequest` générée par
/// TitanFox bloque les requêtes dans le moteur lui-même, au lieu d'une
/// décision de TitanFox pour chacune. « 0 » ou absente : TitanFox décide.
pub const ENV_ADBLOCK_NATIVE: &str = "TITANFOX_ADBLOCK_NATIVE";
/// Variable d'environnement : port du serveur de débogage distant (protocole
/// des outils de développement de Firefox avec Servo, de Chrome avec
/// WebView2). Absente : serveur coupé.
pub const ENV_DEVTOOLS_PORT: &str = "TITANFOX_DEVTOOLS_PORT";
/// Variable d'environnement : options de démarrage du moteur (accélération GPU,
/// rasterisation, limitation arrière-plan, WebRTC).
pub const ENV_ENGINE_FLAGS: &str = "TITANFOX_ENGINE_FLAGS";

/// Étapes du démarrage notées dans les journaux du shell et du moteur si
/// cette variable existe (voir `tools/bench`).
pub const ENV_CHRONO: &str = "TITANFOX_CHRONO";

/// Ligne `chrono <millisecondes depuis 1970> <étape>`, si c'est demandé.
pub fn chrono_line(step: &str) -> Option<String> {
    std::env::var_os(ENV_CHRONO)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("chrono {} {step}", now.as_millis()))
}

/// Début des messages des addons parmi ceux des pages (voir `titanfox-addons`).
pub const ADDON_MESSAGE_PREFIX: &str = "__tf_addon:";

/// Fenêtres et onglets que les pages peuvent ouvrir.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PopupLevel {
    /// Seules celles qui mènent à un domaine des listes sont refusées.
    Ads,
    /// En plus : sans geste de l'utilisateur, ou vers un autre site que le
    /// lien touché.
    #[default]
    Suspicious,
    /// Seuls les liens touchés s'ouvrent.
    All,
}

/// Niveau de prévention du pistage intégrée (WebView2 / Brave-like).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackingLevel {
    Off,
    Basic,
    #[default]
    Balanced,
    Strict,
}

/// Niveau de protection contre l'empreinte numérique (Canvas, WebGL, Audio, Navigator).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FingerprintLevel {
    Off,
    #[default]
    Standard,
    Strict,
}

fn default_true() -> bool {
    true
}

fn default_100() -> u8 {
    100
}

/// Réglages de confidentialité avancés (style Brave Shields).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub tracking_prevention: TrackingLevel,
    #[serde(default = "default_true")]
    pub strip_tracking_params: bool,
    #[serde(default = "default_true")]
    pub upgrade_https: bool,
    pub fingerprint_protection: FingerprintLevel,
    #[serde(default = "default_true")]
    pub send_gpc: bool,
    #[serde(default = "default_true")]
    pub send_dnt: bool,
    #[serde(default = "default_true")]
    pub strict_referrer: bool,
    #[serde(default)]
    pub block_third_party_cookies: bool,
    #[serde(default)]
    pub block_third_party_scripts: bool,
    #[serde(default = "default_true")]
    pub block_beacons: bool,
    #[serde(default)]
    pub block_webrtc_leak: bool,
    /// Sites sans protections (« désactivé sur ce site », comme les sites sans
    /// blocage) : le script des pages n'y retouche rien. Rempli à l'envoi au moteur.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exempt_hosts: Vec<String>,
    /// Publicités des vidéos YouTube et YouTube Music, que le bloqueur réseau
    /// ne voit pas : retirées par le script des pages. Rempli à l'envoi au
    /// moteur (bloqueur de publicités activé).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub block_video_ads: bool,
    /// Éléments masqués par l'utilisateur (« Mes filtres », sélecteur
    /// d'éléments) : règles `domaines##sélecteur` (domaines facultatifs, `~`
    /// pour exclure). Rempli à l'envoi au moteur.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_elements: Vec<String>,
}

/// Navigateur que TitanFox annonce aux sites (agent utilisateur et indices client).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UserAgentPreset {
    /// Google Chrome : le plus répandu, donc le mieux accepté par les sites.
    #[default]
    Chrome,
    Edge,
    Firefox,
    Safari,
    /// Celui du moteur, sans retouche (WebView2, WebView d'Android…).
    Engine,
    /// Texte choisi (`UserAgentConfig::custom`).
    Custom,
}

impl UserAgentPreset {
    pub const ALL: [Self; 6] = [Self::Chrome, Self::Edge, Self::Firefox, Self::Safari, Self::Engine, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Chrome",
            Self::Edge => "Edge",
            Self::Firefox => "Firefox",
            Self::Safari => "Safari",
            Self::Engine => "Moteur (sans retouche)",
            Self::Custom => "Personnalisé",
        }
    }
}

/// Agent utilisateur choisi.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct UserAgentConfig {
    pub preset: UserAgentPreset,
    /// Agent utilisateur complet, pour `UserAgentPreset::Custom`.
    pub custom: String,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            tracking_prevention: TrackingLevel::Balanced,
            strip_tracking_params: true,
            upgrade_https: true,
            fingerprint_protection: FingerprintLevel::Standard,
            send_gpc: true,
            send_dnt: true,
            strict_referrer: true,
            block_third_party_cookies: false,
            block_third_party_scripts: false,
            block_beacons: true,
            block_webrtc_leak: false,
            exempt_hosts: Vec::new(),
            block_video_ads: false,
            hidden_elements: Vec::new(),
        }
    }
}

/// Optimisation réseau : serveur qui réduit les images et les pages.
#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
pub struct OptimizeConfig {
    pub server: String,
    pub token: String,
    /// Qualité des images, de 10 à 90.
    pub quality: u8,
    /// Largeur au-delà de laquelle une image est réduite (0 : jamais).
    pub max_width: u32,
    /// Demander aussi les pages des sites sans cookie.
    pub documents: bool,
}

/// Le jeton du compte ne doit pas finir dans un journal.
impl std::fmt::Debug for OptimizeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OptimizeConfig({}, qualité {})", self.server, self.quality)
    }
}

/// Réglages de performances du navigateur et du rendu des pages.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct PerformanceConfig {
    /// Demande à WebView2 de réduire activement son empreinte RAM.
    #[serde(default)]
    pub low_memory_mode: bool,
    /// Suspend nativement les onglets en arrière-plan (`TrySuspend` / `Resume`).
    #[serde(default = "default_true")]
    pub suspend_background_tabs: bool,
    /// Réduit les animations CSS / transitions (`prefers-reduced-motion`).
    #[serde(default)]
    pub reduced_motion: bool,
    /// Active le chargement différé des images et iframes hors écran (`loading="lazy"`).
    #[serde(default = "default_true")]
    pub lazy_media: bool,
    /// Empêche la lecture automatique des vidéos / sons tant que l'utilisateur n'interagit pas.
    #[serde(default)]
    pub block_autoplay: bool,
    /// Accélération matérielle GPU (prise en compte au redémarrage du moteur).
    #[serde(default = "default_true")]
    pub hardware_acceleration: bool,
    /// Rasterisation GPU + Zero-Copy pour un défilement plus fluide.
    #[serde(default = "default_true")]
    pub gpu_rasterization: bool,
    /// Limite les timers et l'activité CPU des onglets en arrière-plan.
    #[serde(default = "default_true")]
    pub background_throttling: bool,
    /// Préchargement DNS des liens pour accélérer la navigation.
    #[serde(default = "default_true")]
    pub dns_prefetch: bool,
    /// Économie de mémoire automatique sur batterie ou en mode économie
    /// d'énergie (le shell en déduit `low_memory_mode` envoyé au moteur).
    #[serde(default = "default_true")]
    pub auto_memory_saver: bool,
    /// Bouton « image dans l'image » au survol des vidéos.
    #[serde(default = "default_true")]
    pub pip_button: bool,
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            low_memory_mode: false,
            suspend_background_tabs: true,
            reduced_motion: false,
            lazy_media: true,
            block_autoplay: false,
            hardware_acceleration: true,
            gpu_rasterization: true,
            background_throttling: true,
            dns_prefetch: true,
            auto_memory_saver: true,
            pip_button: true,
        }
    }
}

/// Algorithme de passage en thème sombre d'une page (inspiré de Dark Reader).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DarkModeMode {
    /// Analyse rapide des styles, variables CSS et luminances (préserve images et couleurs de marque).
    #[default]
    Dynamic,
    /// Filtre GPU ultra-rapide (`invert + hue-rotate`) avec double inversion des médias.
    Filter,
    /// Filtre GPU adouci avec contraste velouté et protection des médias.
    FilterPlus,
    /// Feuille CSS sombre statique instantanée (zéro parcours DOM).
    Static,
    /// Atténuation douce de l'éblouissement sans inverser les couleurs.
    Dim,
}

impl DarkModeMode {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Dynamic, "Dynamique"),
        (Self::Filter, "Filtre"),
        (Self::FilterPlus, "Filtre+"),
        (Self::Static, "Statique"),
        (Self::Dim, "Atténué"),
    ];

    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(m, _)| *m == self).map_or("Dynamique", |(_, l)| l)
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Dynamic => "Analyse intelligente des fonds clairs et variables CSS tout en préservant photos et vidéos.",
            Self::Filter => "Inversion GPU instantanée (0 % CPU) avec double inversion automatique des images et vidéos.",
            Self::FilterPlus => "Filtre GPU adouci aux noirs veloutés et teinte légèrement chaude.",
            Self::Static => "Thème sombre CSS statique ultra-léger, idéal pour wikis et documentations.",
            Self::Dim => "Réduit l'éblouissement blanc en douceur sans modifier la palette du site.",
        }
    }
}

/// Comportement mémorisé du mode sombre pour un site précis.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteDarkMode {
    /// Suit le réglage global et l'auto-détection des sites déjà sombres.
    #[default]
    Auto,
    /// Force toujours le mode sombre sur ce site.
    ForceOn,
    /// Laisse toujours ce site dans son apparence d'origine.
    ForceOff,
}

/// Règle enregistrée par nom d'hôte pour le module Mode sombre.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SiteDarkRule {
    pub state: SiteDarkMode,
    pub mode: Option<DarkModeMode>,
    pub brightness: Option<u8>,
    pub contrast: Option<u8>,
    pub sepia: Option<u8>,
    pub grayscale: Option<u8>,
}

/// Configuration active du module Mode sombre + anti-flashs blancs transmise au moteur.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct DarkModeConfig {
    /// Mode sombre global actuellement actif (manuel ou dans la plage horaire).
    pub active_now: bool,
    /// Ne modifie que les sites détectés comme clairs / blancs.
    #[serde(default = "default_true")]
    pub auto_detect_dark: bool,
    /// Bloque les flashs blancs au chargement et atténue les pages excessivement blanches.
    #[serde(default)]
    pub anti_white_flash: bool,
    pub mode: DarkModeMode,
    #[serde(default = "default_100")]
    pub brightness: u8,
    #[serde(default = "default_100")]
    pub contrast: u8,
    #[serde(default)]
    pub sepia: u8,
    #[serde(default)]
    pub grayscale: u8,
    #[serde(default)]
    pub sites: BTreeMap<String, SiteDarkRule>,
}

impl Default for DarkModeConfig {
    fn default() -> Self {
        Self {
            active_now: false,
            auto_detect_dark: true,
            anti_white_flash: false,
            mode: DarkModeMode::Dynamic,
            brightness: 100,
            contrast: 100,
            sepia: 0,
            grayscale: 0,
            sites: BTreeMap::new(),
        }
    }
}

/// Identifiant d'onglet. Le shell alloue les identifiants sous
/// [`ENGINE_TAB_ID_BASE`], le moteur ceux au-dessus (onglets ouverts par une
/// page : `window.open`, `target=_blank`).
pub type TabId = u64;

pub const ENGINE_TAB_ID_BASE: TabId = 1 << 48;

/// Rectangle en pixels physiques, relatif à la zone cliente de la fenêtre du
/// shell. Le moteur le convertit en coordonnées d'écran et suit lui-même les
/// déplacements de la fenêtre.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Messages du shell vers le moteur.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ShellMsg {
    CreateTab { id: TabId, url: String, background: bool },
    CloseTab { id: TabId },
    ActivateTab { id: TabId },
    Navigate { id: TabId, url: String },
    GoBack { id: TabId },
    GoForward { id: TabId },
    Reload { id: TabId },
    /// Recharge sans rien reprendre du cache (Ctrl+Maj+R) ; `clear` : vide
    /// d'abord tout le cache.
    HardReload { id: TabId, clear: bool },
    /// Efface les cookies et les données du site affiché, si la page est
    /// toujours de l'origine `origin`, puis la recharge.
    ClearSiteData { id: TabId, origin: String },
    /// Réponse à un [`EngineMsg::Download`] qui porte ce `ticket` : le moteur
    /// l'écrit lui-même dans `path`, ou l'abandonne (`None`).
    SaveDownload { ticket: u64, path: Option<String> },
    /// Annule un téléchargement que le moteur écrit.
    CancelDownload { ticket: u64 },
    /// Place la zone de rendu ; `visible = false` la masque (page de réglages, etc.).
    SetBounds { rect: Rect, visible: bool },
    SetZoom { id: TabId, zoom: f32 },
    /// Thème annoncé aux pages (`prefers-color-scheme`).
    SetColorScheme { dark: bool },
    /// Active ou coupe le bloqueur ; `lists` : URL des listes de filtres
    /// (syntaxe Adblock Plus). Le moteur les télécharge et les met en cache
    /// dans le profil.
    SetAdblock {
        enabled: bool,
        lists: Vec<String>,
        /// Filtres de l'utilisateur (« Mes filtres », « Bloquer ce site »), une règle par ligne.
        #[serde(default)]
        user_filters: String,
    },
    /// Addons de TitanFox : `scripts` au début de chaque document à venir ;
    /// `live` tout de suite dans les pages ouvertes (réglages changés).
    SetAddons { scripts: Vec<String>, live: String },
    /// Documents de fond autorisés : identifiant, adresse HTTPS, script initial.
    SetAddonWorkers { jobs: Vec<(String, String, String)> },
    /// Fenêtres que les pages peuvent ouvrir ; `allowed` : sites (noms
    /// d'hôte) qui peuvent toutes les ouvrir, sauf celles des listes.
    SetPopupPolicy { level: PopupLevel, allowed: Vec<String> },
    /// Lance le sélecteur d'éléments dans la page de l'onglet : l'élément
    /// choisi revient par [`EngineMsg::ElementPicked`].
    ///
    /// `capture` : pour une image de l'élément ; un clic suffit, et c'est sa
    /// zone dans la page (JSON `x`, `y`, `width`, `height`) qui revient, vide
    /// si l'utilisateur annule.
    PickElement {
        id: TabId,
        #[serde(default)]
        capture: bool,
    },
    /// Sites autorisés ou non à afficher des notifications, par origine, pour
    /// les moteurs sans API `Notification` (WebKit). Envoyé à chaque changement.
    SetNotificationDecisions { decisions: std::collections::BTreeMap<String, bool> },
    /// Retire l'accord donné au certificat du site `url` (macOS).
    ForgetCertificate { url: String },
    /// Donne le focus clavier à la page.
    FocusContent,
    /// Vide le cache HTTP.
    ClearCache,
    /// Cookies que la page de l'onglet enverrait à son site, pour un
    /// téléchargement que l'utilisateur vient d'autoriser en son nom. Le moteur
    /// refuse si la page affichée n'est plus de l'origine `origin`.
    /// Réponse : [`EngineMsg::Cookies`].
    ReadCookies { id: TabId, request: u64, origin: String },
    /// Exécute du JavaScript dans la page ; réponse : [`EngineMsg::EvalResult`].
    EvalJs { id: TabId, request: u64, script: String },
    /// Capture la page en PNG ; réponse : [`EngineMsg::ScreenshotResult`].
    Screenshot { id: TabId, request: u64 },
    /// Commande du protocole DevTools (WebView2) ; `params` : objet JSON,
    /// `session` : cadre d'un autre site. Réponse : [`EngineMsg::CdpResult`].
    Cdp { id: TabId, request: u64, session: Option<String>, method: String, params: String },
    /// Enregistre la page complète dans `path` (`.webarchive`, WebKit seulement).
    /// Réponse : [`EngineMsg::EvalResult`].
    SaveArchive { id: TabId, request: u64, path: String },
    /// Événements DevTools à remettre pour cet onglet ([`EngineMsg::CdpEvent`]) ;
    /// ils s'ajoutent à ceux déjà demandés.
    CdpWatch { id: TabId, events: Vec<String> },
    /// Zones de la fenêtre du shell (menus, listes déroulantes) qui recouvrent
    /// la page : la zone de rendu y est découpée pour les laisser voir.
    SetOcclusion { rects: Vec<Rect> },
    /// Sites (noms d'hôte) sur lesquels le bloqueur ne bloque rien.
    SetAdblockExceptions { hosts: Vec<String> },
    SetSmoothScrolling { enabled: bool },
    /// Correctifs de compatibilité injectés dans les pages.
    SetCompatFixes { svg_colors: bool },
    /// Onglet dont le moteur signale les requêtes réseau (inspecteur ouvert).
    SetNetworkCapture { id: Option<TabId> },
    /// Ouvre les outils de développement intégrés au moteur (WebView du
    /// système), voir [`EngineMsg::Ready`].
    OpenDevTools { id: TabId },
    /// Réponse au menu contextuel d'une page (`None` : fermé sans choix).
    PageMenuResult { action: Option<PageAction> },
    /// Réponse à une liste `<select>` (`None` : fermée sans choix).
    SelectResult { selected: Option<Vec<usize>> },
    /// Réponse à `alert()`, `confirm()` ou `prompt()`.
    DialogResult { ok: bool, value: Option<String> },
    /// Réponse au sélecteur de fichiers (`None` : annulé).
    FilesResult { paths: Option<Vec<String>> },
    /// Boîte d'impression du moteur (WebView du système).
    Print { id: TabId },
    /// Coupe ou rétablit le son d'un onglet.
    SetMuted { id: TabId, muted: bool },
    /// Réponse à [`EngineMsg::PermissionRequest`].
    PermissionResult { request: u64, allow: bool },
    /// Fait sortir la page de son plein écran (vidéo).
    ExitPageFullscreen { id: TabId },
    /// Ouvre le popup d'une extension Chrome (WebView2) sous la barre d'outils ;
    /// `right_x` est le bord droit du bouton en pixels physiques dans la zone de page.
    OpenExtensionPopup { url: String, right_x: i32 },
    /// Ferme le popup d'extension ouvert.
    CloseExtensionPopup,
    /// Lit (ou remplace puis lit) les réglages synchronisés d'une extension
    /// (`chrome.storage.sync`), dans une page invisible de l'extension.
    /// `write` : objet JSON à écrire.
    ExtensionSettings { folder: String, runtime_id: String, write: Option<String> },
    /// Ouvre ou met à jour un panneau latéral (WebView2).
    OpenSidePanel {
        id: u64,
        url: String,
        mobile: bool,
        background: bool,
    },
    /// Change le mode PC/mobile d'un panneau latéral déjà ouvert (et recharge la page).
    ConfigureSidePanel {
        id: u64,
        mobile: bool,
    },
    /// Place et affiche/masque la fenêtre du panneau latéral ; `overlay_rect`
    /// découpe éventuellement la zone principale en mode « par-dessus ».
    SetSidePanelBounds {
        rect: Rect,
        visible: bool,
        #[serde(default)]
        overlay_rect: Option<Rect>,
    },
    /// Affiche un panneau latéral déjà créé.
    ActivateSidePanel { id: u64 },
    /// Navigation arrière dans un panneau latéral.
    SidePanelBack { id: u64 },
    /// Recharge un panneau latéral.
    SidePanelReload { id: u64 },
    /// Ferme (met en veille ou supprime) la WebView d'un panneau latéral.
    CloseSidePanel { id: u64 },
    /// Met à jour les protections de confidentialité (style Brave Shields).
    SetPrivacy(PrivacyConfig),
    /// Agent utilisateur annoncé aux sites (Chrome par défaut).
    SetUserAgent(UserAgentConfig),
    /// Met à jour les réglages de performances du moteur.
    SetPerformance(PerformanceConfig),
    /// Optimisation réseau : serveur à utiliser, ou `None` pour l'arrêter.
    SetOptimize { config: Option<OptimizeConfig> },
    /// Met à jour le module Mode sombre automatique et la protection anti-flashs blancs.
    SetDarkMode(DarkModeConfig),
    /// Suspend immédiatement les onglets inactifs en arrière-plan pour libérer la RAM.
    SuspendBackgroundTabs,
    /// Onglet « jamais mis en veille » (menu de l'onglet) : ni suspendu en
    /// arrière-plan, ni ses médias mis en pause.
    SetKeepAwake { id: TabId, keep_awake: bool },
    /// Aperçu de la page de l'onglet (carte au survol des onglets), s'il est
    /// affiché ; réponse : [`EngineMsg::TabPreview`].
    CaptureTabPreview { id: TabId },
    /// Mémoire et processeur des onglets ; réponse : [`EngineMsg::TabStats`].
    RequestTabStats,
    /// Deux pages côte à côte (WebView du système) : `other` s'affiche avec
    /// l'onglet actif, chacune à sa place dans la zone de rendu. `None` :
    /// l'onglet actif seul, sur toute la zone.
    SetBeside { other: Option<TabId>, active_rect: Rect, other_rect: Rect },
    Shutdown,
    /// Traduction des pages : ouvre la page invisible du traducteur, qui lit
    /// ses modèles dans `dir`, ou la ferme (`None`).
    SetTranslator { dir: Option<String> },
    /// Travail (JSON) pour la page du traducteur ; réponse : [`EngineMsg::TranslatorReply`].
    TranslatorJob { job: String },
    /// Gestionnaire de mots de passe de TitanFox : son script surveille les
    /// formulaires de connexion (`enabled`) ; `capture` : il rapporte aussi
    /// les identifiants envoyés, pour proposer de les enregistrer (jamais en
    /// navigation privée).
    SetPasswordManager { enabled: bool, capture: bool },
    /// Raccourcis en vigueur : ces combinaisons vont au shell
    /// ([`EngineMsg::Shortcut`]), les autres à la page. Avant ce message, les
    /// combinaisons d'origine.
    SetShortcuts { keys: shortcuts::Keymap },
    /// Remplit le formulaire de l'onglet, après un clic dans la liste de
    /// TitanFox. Le moteur n'écrit rien si la page affichée n'est plus de
    /// l'origine `origin`. `field` : champ annoncé par la page.
    FillPassword { id: TabId, origin: String, field: u32, username: Option<String>, password: Option<Secret> },
    /// Remplissage des adresses et des cartes : son script surveille les
    /// formulaires si l'un des deux est actif ; `capture` : il rapporte aussi
    /// ce qui est envoyé, pour proposer de l'enregistrer (jamais en navigation
    /// privée).
    SetFormFiller { addresses: bool, cards: bool, capture: bool },
    /// Remplit un formulaire d'adresse ou de carte, après un clic dans la
    /// liste de TitanFox. Le moteur n'écrit rien si la page affichée n'est plus
    /// de l'origine `page`, ou le cadre `frame` (`None` : la page elle-même) de
    /// l'origine `origin`. `values` : JSON des valeurs par champ.
    FillForm { id: TabId, page: String, origin: String, frame: Option<u32>, field: u32, values: Secret },
}

/// Cadre d'un autre site d'où vient un message ([`EngineMsg::FormMessage`]).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct FormFrame {
    /// Donné par le moteur, à lui rendre pour remplir ce cadre.
    pub key: u32,
    /// Place du cadre dans la page ; `None` : pas demandée, ou cadre invisible.
    pub place: Option<FramePlace>,
}

/// Place d'un cadre dans la page, en pixels CSS ; `scale` : agrandissement
/// de son contenu.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct FramePlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// Cookie d'un site ([`ShellMsg::ReadCookies`]).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Cookie {
    pub name: String,
    pub value: Secret,
    /// `.exemple.fr` : aussi pour les sous-domaines.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Secondes Unix ; `None` : jusqu'à la fermeture du navigateur.
    pub expires: Option<i64>,
}

/// Deux adresses de la même origine (protocole, nom d'hôte, port) ?
pub fn same_origin(page: &str, origin: &str) -> bool {
    let of = |url: &str| {
        let (scheme, rest) = url.split_once("://")?;
        let host = rest.split(['/', '?', '#']).next()?;
        (!host.is_empty()).then(|| format!("{scheme}://{host}").to_ascii_lowercase())
    };
    of(page).is_some_and(|page| of(origin) == Some(page))
}

/// Ressources d'un onglet : celles de son processus de rendu.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct TabStat {
    pub id: TabId,
    /// Mémoire privée du processus, en Kio.
    pub memory_kb: u64,
    /// Processeur depuis la mesure précédente, en % de la machine.
    pub cpu_percent: f32,
    /// Autres onglets servis par le même processus (même site).
    pub shared_with: u32,
}

/// Entrée de TitanFox choisie dans le menu contextuel d'une page, quand ce
/// menu est celui du moteur (WebView2, WebKit).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageCommand {
    /// « Lire plus tard » : la page, ou le lien visé.
    ReadLater {
        link: Option<String>,
        /// Texte du lien.
        #[serde(default)]
        title: String,
    },
    /// Page complète, en un seul fichier.
    SavePage,
    CaptureFull,
    CaptureVisible,
    CaptureElement,
}

/// Action d'un menu contextuel de page, exécutée par le moteur.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PageAction {
    GoBack,
    GoForward,
    Reload,
    CopyLink,
    OpenLinkInNewTab,
    CopyImageLink,
    OpenImageInNewTab,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Entrée du menu contextuel proposé par le moteur.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum PageMenuEntry {
    Item { label: String, action: PageAction, enabled: bool },
    Separator,
}

/// Option d'une liste `<select>`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PageOption {
    pub id: usize,
    pub label: String,
    pub disabled: bool,
    /// Libellé du groupe (`<optgroup>`), s'il y en a un.
    pub group: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    /// Dessiné par le shell pour [`EngineMsg::Login`].
    Login,
}

/// Serveur qui demande un identifiant et un mot de passe (protection HTTP,
/// « htaccess », ou proxy du réseau).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LoginChallenge {
    /// « https://exemple.fr », avec le port s'il est particulier ; pour un
    /// proxy, « hôte:port ».
    pub server: String,
    /// Nom que le serveur donne à ce qu'il protège ; peut être vide.
    pub realm: String,
    /// C'est le serveur de la page affichée, pas celui d'une image ou d'un cadre.
    pub own: bool,
    pub proxy: bool,
    /// Il vient de refuser les identifiants donnés.
    pub refused: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadState {
    Started,
    HeadParsed,
    Complete,
}

/// Raccourcis clavier saisis pendant que la page a le focus et qui
/// concernent le shell. Leurs combinaisons : [`shortcuts::ACTIONS`].
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shortcut {
    NewTab,
    CloseTab,
    ReopenClosedTab,
    NextTab,
    PreviousTab,
    FocusAddressBar,
    ToggleBookmark,
    ShowHistory,
    ShowBookmarks,
    ShowSettings,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Reload,
    /// Ctrl+Maj+R, Ctrl+F5.
    HardReload,
    Back,
    Forward,
    /// Ctrl+1 … Ctrl+8 (index à partir de 0) ; Ctrl+9 = dernier onglet (`u8::MAX`).
    SelectTab(u8),
    /// Ctrl+F.
    Find,
    /// F3.
    FindNext,
    /// Maj+F3.
    FindPrevious,
    /// Ctrl+P.
    Print,
    /// Ctrl+O.
    OpenFile,
    /// F11.
    Fullscreen,
    /// Ctrl+Maj+N.
    NewPrivateWindow,
    /// Ctrl+J.
    ShowDownloads,
    /// Ctrl+Maj+B.
    ToggleBookmarksBar,
    /// F12, Ctrl+Maj+I.
    DevTools,
    /// Échap quand la page ne l'utilise pas (fermeture de la recherche, du plein écran).
    Escape,
    /// F9.
    ReaderMode,
    /// ⌃⌘E, sur Mac.
    EdgeToEdge,
    Quit,
    /// Garde la page affichée dans la liste de lecture.
    ReadLater,
    ShowReadingList,
    /// Lit la page à voix haute, ou arrête.
    ReadAloud,
    /// Ctrl+S ; la page peut le garder pour elle.
    SavePage,
}

/// Messages du moteur vers le shell.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum EngineMsg {
    Hello { token: String, pid: u32 },
    /// Le moteur ne peut pas démarrer (WebView du système absent, etc.) ;
    /// la connexion se ferme ensuite.
    Failed { reason: String },
    /// Le moteur est démarré et la fenêtre de rendu existe. `gpu` : nom du
    /// GPU qui dessine les pages, s'il est connu ; `engine` : nom et version
    /// du moteur ; `native_ui` : le moteur affiche lui-même menus contextuels,
    /// listes, dialogues et outils de développement (WebView du système).
    Ready {
        gpu: String,
        #[serde(default)]
        engine: String,
        #[serde(default)]
        native_ui: bool,
    },
    UrlChanged { id: TabId, url: String },
    TitleChanged { id: TabId, title: Option<String> },
    LoadStateChanged { id: TabId, state: LoadState },
    HistoryChanged { id: TabId, can_go_back: bool, can_go_forward: bool },
    /// Texte d'état (URL du lien survolé).
    StatusText { id: TabId, text: Option<String> },
    /// Une page a ouvert un nouvel onglet ; le moteur l'a déjà créé.
    TabOpened {
        id: TabId,
        opener: TabId,
        /// Ouvrir en arrière-plan (clic molette, Ctrl+clic).
        #[serde(default)]
        background: bool,
    },
    /// La page a demandé sa fermeture (`window.close`).
    TabClosed { id: TabId },
    /// Le moteur a ouvert de lui-même le popup d'une extension (fenêtre
    /// demandée par l'extension : déverrouillage, clé d'accès…) : un clic
    /// dans la page doit pouvoir le fermer.
    ExtensionPopupOpened,
    Shortcut { shortcut: Shortcut },
    /// Nombre total de requêtes bloquées pour cet onglet depuis sa dernière
    /// navigation ; `host` : domaine de la dernière requête bloquée (absent
    /// quand le compteur est remis à zéro).
    BlockedCount { id: TabId, count: u32, host: Option<String> },
    /// Optimisation réseau : octets que les sites auraient envoyés et octets
    /// reçus depuis le dernier message, et raison d'un arrêt (nom stable).
    OptimizeReport { original: u64, received: u64, trouble: Option<String> },
    /// Fenêtre ou onglet demandé par la page de l'onglet `id` et refusé ;
    /// `known` : son domaine est dans les listes (sinon, seulement suspect).
    WindowBlocked { id: TabId, url: String, known: bool },
    /// Message d'un addon depuis la page de l'onglet (sans son préfixe).
    AddonMessage { id: TabId, body: String },
    /// État du bloqueur après chargement des listes.
    AdblockStatus { enabled: bool, rules: u32 },
    /// Une notification du site a été touchée : son onglet revient devant.
    NotificationClicked { id: TabId },
    /// La page affichée ne tient que par un certificat refusé que
    /// l'utilisateur a accepté : elle n'est pas « sécurisée ».
    CertificateState { id: TabId, accepted: bool },
    /// Élément choisi avec le sélecteur ([`ShellMsg::PickElement`]) : sélecteur CSS.
    ElementPicked { id: TabId, selector: String },
    /// L'utilisateur a cliqué dans la page : elle a pris le focus clavier.
    ContentFocused,
    /// Fermeture de la fenêtre demandée pendant que la page avait le focus
    /// (Alt+F4).
    CloseRequested,
    Crashed { id: TabId, reason: String },
    /// La page ne répond plus (répété tant que cela dure), ou répond de
    /// nouveau (`frozen` faux). `pid` : processus de la page, s'il est connu.
    PageFrozen { id: TabId, frozen: bool, pid: Option<u32> },
    /// Résultat de [`ShellMsg::EvalJs`] : la valeur renvoyée par le script, en JSON.
    EvalResult { request: u64, result: Result<String, String> },
    /// Résultat de [`ShellMsg::Screenshot`] : l'image PNG encodée en base64.
    ScreenshotResult { request: u64, result: Result<String, String> },
    /// Résultat de [`ShellMsg::Cdp`] : la réponse, en JSON.
    CdpResult { request: u64, result: Result<String, String> },
    /// Événement DevTools suivi ([`ShellMsg::CdpWatch`]) ; `params` en JSON.
    CdpEvent { id: TabId, session: Option<String>, method: String, params: String },
    /// Aperçu réduit de la page d'un onglet (JPEG en base64), pour la carte au survol.
    TabPreview { id: TabId, jpeg: String },
    /// Ressources des onglets (réponse à [`ShellMsg::RequestTabStats`]).
    TabStats { stats: Vec<TabStat> },
    /// Icône du site (PNG 32×32 en base64), ou `None` si la page n'en a pas.
    Favicon { id: TabId, png: Option<String> },
    /// Clic dans la page : les menus du shell doivent se fermer.
    ContentPointerDown,
    /// Menu contextuel demandé par un clic droit dans la page. `x`, `y` :
    /// position en pixels physiques dans la zone de rendu.
    PageMenu {
        id: TabId,
        x: i32,
        y: i32,
        items: Vec<PageMenuEntry>,
        link_url: Option<String>,
        image_url: Option<String>,
        editable: bool,
        selection: bool,
    },
    /// Liste `<select>` ouverte ; `rect` : l'élément, en pixels physiques dans
    /// la zone de rendu.
    SelectPopup { id: TabId, rect: Rect, options: Vec<PageOption>, selected: Vec<usize>, multiple: bool },
    /// `alert()`, `confirm()` ou `prompt()`.
    Dialog { id: TabId, kind: DialogKind, message: String, default: String },
    /// Un serveur demande des identifiants. Réponse : [`ShellMsg::DialogResult`],
    /// avec le JSON `{ "user", "password" }`.
    Login { id: TabId, challenge: LoginChallenge },
    /// Sélecteur de fichiers (`<input type=file>`).
    FilePicker { id: TabId, multiple: bool, directory: bool, filters: Vec<String> },
    /// La page a retiré la commande en cours (menu, liste, dialogue).
    HideControl { id: TabId },
    /// Message de la console de la page.
    Console { id: TabId, level: String, message: String },
    /// L'onglet joue du son (ou plus) ; `muted` : son coupé.
    Audible { id: TabId, playing: bool, muted: bool },
    /// La page demande une autorisation ; `kind` : « camera », « microphone »,
    /// « geolocation », « notifications », « clipboard », « midi »,
    /// « sensors », « downloads », « autoplay », « window_management »,
    /// « local_fonts », « file_access »… Réponse : [`ShellMsg::PermissionResult`].
    PermissionRequest { id: TabId, request: u64, origin: String, kind: String },
    /// La page entre dans son plein écran (vidéo) ou en sort.
    PageFullscreen { id: TabId, fullscreen: bool },
    /// Un téléchargement est demandé. Avec un `ticket`, le moteur attend
    /// [`ShellMsg::SaveDownload`] ; sans, il l'a déjà abandonné et le
    /// confie au gestionnaire de téléchargements du shell.
    Download {
        id: TabId,
        url: String,
        referrer: Option<String>,
        /// En-tête `Cookie` pour l'adresse, si le moteur le connaît.
        cookies: Option<String>,
        user_agent: Option<String>,
        /// Nom de fichier proposé par le serveur ou le moteur.
        filename: Option<String>,
        size: Option<u64>,
        #[serde(default)]
        ticket: Option<u64>,
        /// Le redemander à l'adresse ne donnerait pas le même fichier :
        /// fabriqué par la page (`blob:`, `data:`) ou réponse à un formulaire.
        #[serde(default)]
        engine_only: bool,
    },
    /// Avancement d'un téléchargement que le moteur écrit.
    DownloadProgress { ticket: u64, received: u64, total: Option<u64> },
    /// Il est terminé ; `error` : ce qui l'a interrompu.
    DownloadEnded { ticket: u64, error: Option<String> },
    /// Réponse à [`ShellMsg::ReadCookies`].
    Cookies { request: u64, result: Result<Vec<Cookie>, String> },
    /// Document que ce moteur n'affiche pas (PDF avec Servo).
    OpenPdf { id: TabId, url: String },
    /// Le zoom de la page a changé côté moteur (Ctrl+molette avec WebView2).
    ZoomChanged { id: TabId, zoom: f32 },
    /// Requête réseau de l'onglet observé (voir [`ShellMsg::SetNetworkCapture`]).
    Request { id: TabId, url: String, method: String, kind: String, main_frame: bool, blocked: bool },
    /// Une extension du dossier `<profil>/extensions/<folder>` a été chargée
    /// par WebView2 sous l'identifiant d'exécution `runtime_id`.
    ExtensionLoaded { folder: String, runtime_id: String },
    /// Réglages synchronisés d'une extension (objet JSON), après lecture ou
    /// écriture ; `None` : l'extension n'a pas pu être lue.
    ExtensionSettings { folder: String, json: Option<String> },
    /// État mis à jour d'un panneau latéral (URL, titre, chargement, historique).
    SidePanelState {
        id: u64,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        loading: Option<bool>,
        #[serde(default)]
        can_go_back: Option<bool>,
    },
    /// Notification ou badge (`setAppBadge` / `Notification`) détecté dans un panneau latéral.
    SidePanelNotify {
        id: u64,
        #[serde(default)]
        count: Option<u32>,
    },
    /// Favicon PNG base64 d'un panneau latéral.
    SidePanelFavicon {
        id: u64,
        png: Option<String>,
    },
    /// Couleur dominante / `theme-color` de la page (0xRRGGBB), pour teinter l'onglet.
    ThemeColor {
        id: TabId,
        color: Option<u32>,
    },
    /// Couleur déclarée dans le manifeste PWA (`<link rel="manifest">` › `theme_color`).
    PwaThemeColor {
        id: TabId,
        color: Option<u32>,
    },
    /// Rapport en direct du module Mode sombre pour l'onglet (site déjà sombre, appliqué, anti-flash).
    DarkModeReport {
        id: TabId,
        host: String,
        page_is_dark: bool,
        applied: bool,
        anti_flash_triggered: bool,
    },
    /// État de la page signalé par son script, pour la mise en veille :
    /// position de défilement (rétablie si l'onglet est déchargé puis
    /// rechargé) et champ de formulaire modifié (l'onglet n'est alors jamais
    /// déchargé automatiquement).
    PageState { id: TabId, scroll_x: i32, scroll_y: i32, form_dirty: bool },
    /// La page de l'onglet a pris le clavier (deux pages côte à côte).
    PageFocused { id: TabId },
    /// « Ouvrir le lien à côté », dans le menu d'un lien de la page.
    OpenBeside { id: TabId, url: String },
    /// Entrée de TitanFox choisie dans le menu contextuel de la page.
    PageCommand { id: TabId, command: PageCommand },
    /// Message de la vue de lecture affichée dans l'onglet (sans son préfixe).
    ReaderMessage { id: TabId, body: String },
    /// Message (JSON) du script de traduction de la page de l'onglet.
    TranslateMessage { id: TabId, body: String },
    /// Message (JSON) de la page du traducteur.
    TranslatorReply { body: String },
    /// Cartes natives uniquement, jamais de commande d'onglet depuis une tâche.
    AddonCard { worker: String, body: String },
    /// Message du script des mots de passe (sans son préfixe), écrit par une
    /// page : hostile jusqu'à preuve du contraire. `source` : adresse de la
    /// page qui l'envoie, donnée par le moteur et non par la page.
    PasswordMessage { id: TabId, source: String, body: Secret },
    /// Message du script des adresses et des cartes (sans son préfixe), tout
    /// aussi hostile. `page` : adresse de l'onglet ; `source` : celle du
    /// document qui l'envoie, qui diffère dans un cadre d'un autre site. Les
    /// deux, comme `frame`, sont données par le moteur et non par la page.
    FormMessage { id: TabId, page: String, source: String, frame: Option<FormFrame>, body: Secret },
}

/// Écrit un message sur une ligne et vide le tampon. Un message impossible à
/// écrire en JSON (`InvalidInput`) n'a rien envoyé : la connexion reste bonne.
pub fn write_msg<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> io::Result<()> {
    // Effacée après l'envoi : un message peut porter un mot de passe.
    let mut line = Zeroizing::new(serde_json::to_vec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?);
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Lit le message suivant. `Ok(None)` : connexion fermée.
pub fn read_msg<R: BufRead, T: DeserializeOwned>(reader: &mut R) -> io::Result<Option<T>> {
    let mut line = Zeroizing::new(String::new());
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        return serde_json::from_str(trimmed)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let msgs = vec![
            ShellMsg::CreateTab { id: 1, url: "https://example.org/".into(), background: false },
            ShellMsg::SetBounds {
                rect: Rect { x: 0, y: 96, width: 1280, height: 624 },
                visible: true,
            },
            ShellMsg::Shutdown,
        ];
        let mut buf = Vec::new();
        for m in &msgs {
            write_msg(&mut buf, m).unwrap();
        }
        let mut reader = io::BufReader::new(&buf[..]);
        for m in &msgs {
            assert_eq!(read_msg::<_, ShellMsg>(&mut reader).unwrap().as_ref(), Some(m));
        }
        assert_eq!(read_msg::<_, ShellMsg>(&mut reader).unwrap(), None);
    }

    #[test]
    fn network_optimisation_round_trips_on_and_off() {
        let config = OptimizeConfig { server: "https://sync.exemple.fr".into(), token: "secret".into(), quality: 60, max_width: 0, documents: true };
        assert!(!format!("{config:?}").contains("secret"));
        for msg in [ShellMsg::SetOptimize { config: Some(config) }, ShellMsg::SetOptimize { config: None }] {
            let mut buf = Vec::new();
            write_msg(&mut buf, &msg).unwrap();
            assert_eq!(read_msg::<_, ShellMsg>(&mut io::BufReader::new(&buf[..])).unwrap(), Some(msg));
        }
    }

    #[test]
    fn engine_msgs_round_trip() {
        let msg = EngineMsg::Shortcut { shortcut: Shortcut::SelectTab(3) };
        let mut buf = Vec::new();
        write_msg(&mut buf, &msg).unwrap();
        let back: EngineMsg = read_msg(&mut io::BufReader::new(&buf[..])).unwrap().unwrap();
        assert_eq!(back, msg);
    }

    #[test]
    fn cookies_are_never_shown() {
        let cookie = Cookie {
            name: "SID".into(),
            value: "valeur-secrete".into(),
            domain: ".exemple.fr".into(),
            path: "/".into(),
            secure: true,
            http_only: true,
            expires: None,
        };
        let msg = EngineMsg::Cookies { request: 1, result: Ok(vec![cookie]) };
        assert!(!format!("{msg:?}").contains("secrete"));
        let mut buf = Vec::new();
        write_msg(&mut buf, &msg).unwrap();
        assert_eq!(read_msg::<_, EngineMsg>(&mut io::BufReader::new(&buf[..])).unwrap(), Some(msg));
    }

    #[test]
    fn origins_are_compared_whole() {
        let origin = "https://www.exemple.fr/";
        assert!(same_origin("https://WWW.exemple.fr/a?b#c", origin));
        for other in ["http://www.exemple.fr/", "https://exemple.fr/", "https://www.exemple.fr.pirate.net/", "https://www.exemple.fr:8443/", "https://a@www.exemple.fr/", "about:blank", ""] {
            assert!(!same_origin(other, origin), "{other}");
        }
        assert!(!same_origin("", ""));
    }

    #[test]
    fn results_round_trip() {
        let msg = EngineMsg::EvalResult { request: 4, result: Err("échec".into()) };
        let mut buf = Vec::new();
        write_msg(&mut buf, &msg).unwrap();
        let back: EngineMsg = read_msg(&mut io::BufReader::new(&buf[..])).unwrap().unwrap();
        assert_eq!(back, msg);
    }

    #[test]
    fn invalid_line_is_an_error() {
        let mut reader = io::BufReader::new(&b"not json\n"[..]);
        assert!(read_msg::<_, ShellMsg>(&mut reader).is_err());
    }
}
