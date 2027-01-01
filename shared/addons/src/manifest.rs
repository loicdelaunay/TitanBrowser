//! Le fichier `addon.json` d'un addon. Référence complète : `addons/README.md`
//! et `addons/README-IA.md`.

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::pattern;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Identifiant unique : minuscules, chiffres et tirets.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub homepage: String,
    /// Plateformes visées (`windows`, `macos`, `android`, `linux`) ; vide : toutes.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Version de TitanFox nécessaire ; vide : toutes.
    #[serde(default)]
    pub min_titanfox: String,
    /// Outils de sélection, de suivi et d'affichage à partir de TitanFox 0.5.37.
    #[serde(default)]
    pub tools: bool,
    /// Évite la veille automatique uniquement pendant un suivi dans cet onglet.
    #[serde(default)]
    pub keep_active: bool,
    /// Documents de fond du profil, chacun sous le contrôle d'un réglage natif.
    #[serde(default)]
    pub background: Vec<Background>,
    /// Script local pour une adresse choisie explicitement dans la capsule.
    #[serde(default)]
    pub follow: Option<String>,
    /// Actif aussi en navigation privée.
    #[serde(default)]
    pub private: bool,
    /// Code et styles à ajouter aux pages.
    #[serde(default)]
    pub pages: Vec<PageRule>,
    /// Règles de blocage, au format des listes de filtres.
    #[serde(default)]
    pub filters: Vec<String>,
    /// Domaines que `titan.fetch` peut joindre.
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub commands: Vec<Command>,
    /// Comportement du navigateur sur certains sites.
    #[serde(default)]
    pub sites: Vec<SiteOptions>,
    /// Fonctions du navigateur à demander : `media` (`titan.media`).
    #[serde(default)]
    pub permissions: Vec<Permission>,
    /// Réglages du navigateur imposés tant que l'addon est actif (ordinateur).
    #[serde(default)]
    pub browser: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub url: String,
    pub js: String,
    pub when: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Télécharger et convertir les vidéos des sites de l'addon.
    Media,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageRule {
    pub matches: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub js: Vec<String>,
    #[serde(default)]
    pub css: Vec<String>,
    #[serde(default)]
    pub run_at: RunAt,
    /// Aussi dans les cadres de la page.
    #[serde(default)]
    pub frames: bool,
    #[serde(default)]
    pub window: WindowKind,
    /// Seulement si ce réglage (de type `toggle`) est activé.
    #[serde(default)]
    pub when: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RunAt {
    /// Avant le premier script de la page.
    #[default]
    Start,
    /// Page lue (`DOMContentLoaded`).
    Ready,
    /// Page chargée, images comprises.
    Idle,
}

impl RunAt {
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Ready => "ready",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    #[default]
    Any,
    /// Seulement dans la fenêtre d'une application web installée.
    App,
    /// Seulement dans un onglet.
    Tab,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    /// Ce réglage n'est modifiable que dans les réglages natifs du profil.
    #[serde(default)]
    pub native_only: bool,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    pub label: String,
    #[serde(default)]
    pub description: String,
    /// Titre de la section dans le panneau de réglages.
    #[serde(default)]
    pub group: String,
    pub default: Value,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub unit: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    Toggle,
    Choice,
    Number,
    Text,
    Color,
}

impl SettingKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Choice => "choice",
            Self::Number => "number",
            Self::Text => "text",
            Self::Color => "color",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Setting {
    /// `value` si elle est valable pour ce réglage, ramenée dans ses bornes.
    pub fn accept(&self, value: &Value) -> Option<Value> {
        match self.kind {
            SettingKind::Toggle => value.is_boolean().then(|| value.clone()),
            SettingKind::Choice => {
                let text = value.as_str()?;
                self.options.iter().any(|option| option.value == text).then(|| value.clone())
            },
            SettingKind::Number => {
                let number = value.as_f64().filter(|n| n.is_finite())?;
                let number = number.max(self.min.unwrap_or(f64::MIN)).min(self.max.unwrap_or(f64::MAX));
                serde_json::Number::from_f64(number).map(Value::Number)
            },
            SettingKind::Text => value.as_str().filter(|text| text.len() <= 4000).map(|_| value.clone()),
            SettingKind::Color => {
                let hex = value.as_str()?.strip_prefix('#')?;
                (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| value.clone())
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    /// `Ctrl+Shift+L`, `Alt+P`… (`Ctrl` vaut `⌘` sur Mac).
    #[serde(default)]
    pub shortcut: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteOptions {
    pub matches: Vec<String>,
    /// `false` : le mode sombre de TitanFox ne touche pas à ce site.
    #[serde(default)]
    pub dark_mode: Option<bool>,
    /// L'onglet n'est jamais mis en veille.
    #[serde(default)]
    pub keep_awake: bool,
}

fn valid_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn valid_key(key: &str) -> bool {
    (1..=64).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Chemin d'un fichier de l'addon : relatif, sans remonter.
fn valid_file(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

impl Manifest {
    /// Lit et vérifie un `addon.json` ; l'erreur dit quoi corriger.
    pub fn parse(json: &str) -> Result<Self> {
        let manifest: Self = serde_json::from_str(json.trim_start_matches('\u{feff}')).context("addon.json illisible")?;
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("« id » : 2 à 64 caractères, minuscules, chiffres et tirets ({:?})", self.id);
        }
        if self.name.trim().is_empty() || self.version.trim().is_empty() {
            bail!("« name » et « version » sont obligatoires");
        }
        if !self.version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
            bail!("« version » : chiffres et points, par exemple \"1.2\"");
        }
        let patterns = self.pages.iter().flat_map(|page| page.matches.iter().chain(&page.exclude));
        for text in patterns.chain(self.sites.iter().flat_map(|site| &site.matches)) {
            pattern::check(text)?;
        }
        for page in &self.pages {
            if page.matches.is_empty() {
                bail!("« pages » : chaque élément a besoin de « matches »");
            }
            if let Some(file) = page.js.iter().chain(&page.css).find(|file| !valid_file(file)) {
                bail!("chemin de fichier refusé : {file:?}");
            }
            if let Some(key) = &page.when
                && !self.settings.iter().any(|setting| setting.key == *key && setting.kind == SettingKind::Toggle)
            {
                bail!("« when » : {key:?} n'est pas un réglage de type « toggle »");
            }
        }
        if self.follow.as_ref().is_some_and(|path| !valid_file(path)) {
            bail!("follow : chemin de script invalide");
        }
        if self.background.len() > 5 {
            bail!("cinq tâches de fond maximum par addon");
        }
        for job in &self.background {
            let url = url::Url::parse(&job.url)?;
            if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
                || self.background.iter().filter(|b| b.url == job.url).count() != 1
                || !self.runs_on(url.as_str()) || !valid_file(&job.js)
                || !self.settings.iter().any(|s| s.key == job.when && s.kind == SettingKind::Toggle && s.default == false)
                || self.settings.iter().filter(|s| s.key == job.when).count() != 1
            {
                bail!("background : site HTTPS déclaré, script local et interrupteur désactivé par défaut requis");
            }
        }
        for setting in &self.settings {
            if setting.native_only && setting.kind != SettingKind::Toggle {
                bail!("native_only est réservé aux interrupteurs");
            }
            if !valid_key(&setting.key) {
                bail!("réglage {:?} : lettres, chiffres et « _ » seulement", setting.key);
            }
            if setting.accept(&setting.default).is_none() {
                bail!("réglage {:?} : « default » ne convient pas à son type", setting.key);
            }
        }
        for host in &self.hosts {
            let name = host.strip_prefix("*.").unwrap_or(host);
            if !name.contains('.') || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
                bail!("« hosts » : un nom de domaine est attendu, pas {host:?}");
            }
        }
        if let Some(filter) = self.filters.iter().find(|filter| filter.contains('\n')) {
            bail!("« filters » : une règle par élément ({filter:?})");
        }
        Ok(())
    }

    /// Valeurs de tous les réglages : celles de l'utilisateur, sinon celles par défaut.
    pub fn values(&self, saved: &Map<String, Value>) -> Map<String, Value> {
        self.settings
            .iter()
            .map(|setting| {
                let value = saved.get(&setting.key).and_then(|value| setting.accept(value));
                (setting.key.clone(), value.unwrap_or_else(|| setting.default.clone()))
            })
            .collect()
    }

    /// `titan.fetch` peut-il joindre ce domaine ?
    pub fn allows_host(&self, host: &str) -> bool {
        self.hosts.iter().any(|allowed| match allowed.strip_prefix("*.") {
            Some(base) => host == base || host.strip_suffix(base).is_some_and(|rest| rest.ends_with('.')),
            None => host == allowed,
        })
    }

    /// L'addon agit-il sur cette page ?
    pub fn runs_on(&self, url: &str) -> bool {
        self.pages.iter().any(|page| {
            page.matches.iter().any(|text| pattern::matches(text, url))
                && !page.exclude.iter().any(|text| pattern::matches(text, url))
        })
    }

    pub fn supports(&self, platform: &str) -> bool {
        self.platforms.is_empty() || self.platforms.iter().any(|name| name == platform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error(json: Value) -> String {
        format!("{:#}", Manifest::parse(&json.to_string()).unwrap_err())
    }

    #[test]
    fn mistakes_are_explained() {
        let base = json!({ "id": "essai", "name": "Essai", "version": "1" });
        assert!(Manifest::parse(&base.to_string()).is_ok());
        let with = |key: &str, value: Value| {
            let mut manifest = base.clone();
            manifest[key] = value;
            error(manifest)
        };
        assert!(with("id", json!("../x")).contains("« id »"));
        assert!(with("pagse", json!([])).contains("pagse"), "clé mal écrite signalée");
        assert!(with("pages", json!([{ "matches": ["exemple.fr"] }])).contains("exemple.fr"));
        assert!(with("pages", json!([{ "matches": ["https://a.fr/*"], "js": ["../../x.js"] }])).contains("chemin"));
        assert!(with("pages", json!([{ "matches": ["https://a.fr/*"], "when": "absent" }])).contains("when"));
        assert!(with("settings", json!([{ "key": "a", "type": "toggle", "label": "A", "default": 3 }])).contains("default"));
        assert!(with("hosts", json!(["https://a.fr"])).contains("domaine"));
    }

    #[test]
    fn saved_settings_are_checked() {
        let manifest = Manifest::parse(
            &json!({ "id": "essai", "name": "E", "version": "1", "settings": [
                { "key": "taille", "type": "number", "label": "T", "default": 10, "min": 5, "max": 20 },
                { "key": "style", "type": "choice", "label": "S", "default": "a", "options": [{ "value": "a", "label": "A" }] },
                { "key": "teinte", "type": "color", "label": "C", "default": "#ff0000" },
            ] })
            .to_string(),
        )
        .unwrap();
        let saved = json!({ "taille": 99, "style": "inconnu", "teinte": "#00FF00", "vieux": 1 });
        let values = manifest.values(saved.as_object().unwrap());
        assert_eq!(Value::Object(values), json!({ "taille": 20.0, "style": "a", "teinte": "#00FF00" }));
    }

    #[test]
    fn hosts_cover_subdomains_only_when_asked() {
        let manifest = Manifest::parse(r#"{"id":"essai","name":"E","version":"1","hosts":["*.a.fr","b.fr"]}"#).unwrap();
        for (host, allowed) in [("a.fr", true), ("x.a.fr", true), ("xa.fr", false), ("b.fr", true), ("x.b.fr", false)] {
            assert_eq!(manifest.allows_host(host), allowed, "{host}");
        }
    }
}
