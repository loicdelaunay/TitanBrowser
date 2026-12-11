//! Réglages de l'utilisateur, enregistrés en JSON dans le profil.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
    #[default]
    Servo,
    /// WebView du système : WebView2 (Chromium d'Edge) sous Windows.
    System,
}

impl EngineKind {
    pub const ALL: [(Self, &'static str); 2] = [(Self::Servo, "Servo"), (Self::System, "WebView du système")];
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

pub fn default_filter_lists() -> Vec<String> {
    vec![
        "https://easylist.to/easylist/easylist.txt".into(),
        "https://easylist.to/easylist/easyprivacy.txt".into(),
    ]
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
        }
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
    fn a_byte_order_mark_is_tolerated() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-bom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.json"), "\u{feff}{\"engine\": \"system\"}").unwrap();
        assert_eq!(SettingsFile::load(&dir).settings.engine, EngineKind::System);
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
}
