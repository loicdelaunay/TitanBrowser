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
    Shutdown,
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
}

/// Messages du moteur vers le shell.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum EngineMsg {
    Hello { token: String, pid: u32 },
    /// Servo est démarré et la fenêtre de rendu existe. `gpu` : nom du GPU
    /// qui dessine les pages (`GL_RENDERER`).
    Ready { gpu: String },
    UrlChanged { id: TabId, url: String },
    TitleChanged { id: TabId, title: Option<String> },
    LoadStateChanged { id: TabId, state: LoadState },
    HistoryChanged { id: TabId, can_go_back: bool, can_go_forward: bool },
    /// Texte d'état (URL du lien survolé).
    StatusText { id: TabId, text: Option<String> },
    /// Une page a ouvert un nouvel onglet ; le moteur l'a déjà créé.
    TabOpened { id: TabId, opener: TabId },
    /// La page a demandé sa fermeture (`window.close`).
    TabClosed { id: TabId },
    Shortcut { shortcut: Shortcut },
    /// Nombre total de requêtes bloquées pour cet onglet depuis sa dernière navigation.
    BlockedCount { id: TabId, count: u32 },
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
