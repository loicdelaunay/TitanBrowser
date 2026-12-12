//! Protocole entre le shell TitanFox (GPUI) et le processus moteur (Servo).
//!
//! Transport : une connexion TCP sur la boucle locale, ouverte par le moteur
//! vers le port que le shell lui passe au lancement. Chaque message est un
//! objet JSON sur une ligne. Le premier message du moteur doit être
//! [`EngineMsg::Hello`] avec le jeton reçu par variable d'environnement, sinon
//! le shell ferme la connexion.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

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
/// Variable d'environnement : « 1 » pour charger les extensions du dossier
/// `extensions` du profil (WebView du système).
pub const ENV_EXTENSIONS: &str = "TITANFOX_EXTENSIONS";
/// Variable d'environnement : port du serveur de débogage distant (protocole
/// des outils de développement de Firefox). Absente : serveur coupé.
pub const ENV_DEVTOOLS_PORT: &str = "TITANFOX_DEVTOOLS_PORT";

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
    /// Place la zone de rendu ; `visible = false` la masque (page de réglages, etc.).
    SetBounds { rect: Rect, visible: bool },
    SetZoom { id: TabId, zoom: f32 },
    /// Thème annoncé aux pages (`prefers-color-scheme`).
    SetColorScheme { dark: bool },
    /// Active ou coupe le bloqueur ; `lists` : URL des listes de filtres
    /// (syntaxe Adblock Plus). Le moteur les télécharge et les met en cache
    /// dans le profil.
    SetAdblock { enabled: bool, lists: Vec<String> },
    /// Donne le focus clavier à la page.
    FocusContent,
    /// Vide le cache HTTP.
    ClearCache,
    /// Exécute du JavaScript dans la page ; réponse : [`EngineMsg::EvalResult`].
    EvalJs { id: TabId, request: u64, script: String },
    /// Capture la page en PNG ; réponse : [`EngineMsg::ScreenshotResult`].
    Screenshot { id: TabId, request: u64 },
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
    Shutdown,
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
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadState {
    Started,
    HeadParsed,
    Complete,
}

/// Raccourcis clavier saisis pendant que la page a le focus et qui
/// concernent le shell.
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
    Shortcut { shortcut: Shortcut },
    /// Nombre total de requêtes bloquées pour cet onglet depuis sa dernière
    /// navigation ; `host` : domaine de la dernière requête bloquée (absent
    /// quand le compteur est remis à zéro).
    BlockedCount { id: TabId, count: u32, host: Option<String> },
    /// État du bloqueur après chargement des listes.
    AdblockStatus { enabled: bool, rules: u32 },
    /// L'utilisateur a cliqué dans la page : elle a pris le focus clavier.
    ContentFocused,
    /// Fermeture de la fenêtre demandée pendant que la page avait le focus
    /// (Alt+F4).
    CloseRequested,
    Crashed { id: TabId, reason: String },
    /// Résultat de [`ShellMsg::EvalJs`] : la valeur renvoyée par le script, en JSON.
    EvalResult { request: u64, result: Result<String, String> },
    /// Résultat de [`ShellMsg::Screenshot`] : l'image PNG encodée en base64.
    ScreenshotResult { request: u64, result: Result<String, String> },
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
    /// Un téléchargement est demandé ; le moteur l'a annulé de son côté et le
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
    },
    /// Document que ce moteur n'affiche pas (PDF avec Servo).
    OpenPdf { id: TabId, url: String },
    /// Le zoom de la page a changé côté moteur (Ctrl+molette avec WebView2).
    ZoomChanged { id: TabId, zoom: f32 },
    /// Requête réseau de l'onglet observé (voir [`ShellMsg::SetNetworkCapture`]).
    Request { id: TabId, url: String, method: String, kind: String, main_frame: bool, blocked: bool },
    /// Une extension du dossier `<profil>/extensions/<folder>` a été chargée
    /// par WebView2 sous l'identifiant d'exécution `runtime_id`.
    ExtensionLoaded { folder: String, runtime_id: String },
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
}

/// Écrit un message sur une ligne et vide le tampon.
pub fn write_msg<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Lit le message suivant. `Ok(None)` : connexion fermée.
pub fn read_msg<R: BufRead, T: DeserializeOwned>(reader: &mut R) -> io::Result<Option<T>> {
    let mut line = String::new();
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
    fn engine_msgs_round_trip() {
        let msg = EngineMsg::Shortcut { shortcut: Shortcut::SelectTab(3) };
        let mut buf = Vec::new();
        write_msg(&mut buf, &msg).unwrap();
        let back: EngineMsg = read_msg(&mut io::BufReader::new(&buf[..])).unwrap().unwrap();
        assert_eq!(back, msg);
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
