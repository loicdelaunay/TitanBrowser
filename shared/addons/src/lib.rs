//! Addons de TitanFox : de petits programmes qui modifient les sites et le
//! navigateur (dossier `addons/` du dépôt pour ceux d'origine, dossier
//! `addons` du profil pour ceux de l'utilisateur).
//!
//! Le même code sert sur Windows, macOS et Android : chaque plateforme
//! enregistre les scripts de [`Registry::scripts`] au début des documents,
//! confie les messages des pages à [`Registry::handle`] et exécute l'action
//! renvoyée.

mod builtin;
pub mod catalogue;
mod host;
mod install;
pub mod live;
pub mod manifest;
mod pattern;
pub mod userscript;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use host::{Action, FetchRequest, MESSAGE_PREFIX, MediaAsk, Reply, SESSION_ALWAYS, Storage};
pub use install::{install, pack_folder, remove};
pub use manifest::{Manifest, Setting, SettingKind};

const RUNTIME: &str = include_str!("../assets/runtime.js");
/// Taille maximale d'un fichier d'addon.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Choix de l'utilisateur pour un addon, gardé dans ses réglages.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// `None` : choix par défaut (actif pour un addon installé ou livré).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Value>,
}

pub type States = BTreeMap<String, State>;

/// D'où vient un addon.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    /// Livré avec TitanFox.
    Builtin,
    /// Installé ou mis à jour depuis le catalogue, tel quel.
    Catalogue,
    /// Installé à la main, ou modifié : jamais mis à jour tout seul.
    User,
}

#[derive(Clone, Debug)]
pub struct Addon {
    pub manifest: Manifest,
    pub origin: Origin,
    /// Un addon du même identifiant est livré avec TitanFox.
    pub bundled: bool,
    pub folder: Option<PathBuf>,
    files: HashMap<String, String>,
}

impl Addon {
    fn new(manifest: &str, origin: Origin, folder: Option<PathBuf>, read: impl Fn(&str) -> Result<String>) -> Result<Self> {
        let manifest = Manifest::parse(manifest)?;
        let mut files = HashMap::new();
        for name in manifest.pages.iter().flat_map(|page| page.js.iter().chain(&page.css))
            .chain(manifest.background.iter().map(|job| &job.js)).chain(manifest.follow.iter()) {
            if !files.contains_key(name) {
                files.insert(name.clone(), read(name).with_context(|| format!("fichier {name}"))?);
            }
        }
        Ok(Self { manifest, origin, bundled: origin == Origin::Builtin, folder, files })
    }

    /// Lit l'addon du dossier `folder`.
    pub fn read(folder: &Path) -> Result<Self> {
        let read = |name: &str| {
            let path = folder.join(name);
            let size = fs::metadata(&path).with_context(|| format!("{} introuvable", path.display()))?.len();
            if size > MAX_FILE_BYTES {
                bail!("trop volumineux ({size} octets)");
            }
            fs::read_to_string(&path).context("texte UTF-8 attendu")
        };
        let manifest = read("addon.json")?;
        let origin = if install::is_sealed(folder) { Origin::Catalogue } else { Origin::User };
        Self::new(&manifest, origin, Some(folder.to_owned()), read)
    }

    /// Peut-il être retiré ? Un addon livré se coupe seulement.
    pub fn removable(&self) -> bool {
        self.origin == Origin::User || (self.origin == Origin::Catalogue && !self.bundled)
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn enabled(&self, states: &States) -> bool {
        states.get(self.id()).and_then(|state| state.enabled).unwrap_or(true)
    }

    pub fn values(&self, states: &States) -> Map<String, Value> {
        let empty = Map::new();
        self.manifest.values(states.get(self.id()).map_or(&empty, |state| &state.settings))
    }
}

/// Dossier des addons de l'utilisateur, dans les données du profil.
pub fn user_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("addons")
}

/// Addons livrés, puis ceux du profil. Un addon du profil qui reprend
/// l'identifiant d'un addon livré le remplace (pour le modifier). Les dossiers
/// illisibles sont renvoyés à part, avec la raison.
pub fn load(data_dir: &Path) -> (Vec<Addon>, Vec<(String, String)>) {
    let mut addons = builtin::all();
    let mut errors = Vec::new();
    let mut folders: Vec<PathBuf> = fs::read_dir(user_dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')))
        .collect();
    folders.sort();
    for folder in folders {
        match Addon::read(&folder) {
            Ok(mut addon) => {
                if let Some(at) = addons.iter().position(|other| other.id() == addon.id()) {
                    // TitanFox mis à jour livre plus récent que la copie du catalogue.
                    let stale = addon.origin == Origin::Catalogue
                        && !catalogue::is_newer(&addon.manifest.version, &addons[at].manifest.version);
                    if stale {
                        continue;
                    }
                    addon.bundled = true;
                    addons.remove(at);
                }
                addons.push(addon);
            },
            Err(error) => {
                let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                errors.push((name, format!("{error:#}")));
            },
        }
    }
    (addons, errors)
}

/// Où les addons s'exécutent.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// `windows`, `macos`, `android` ou `linux`.
    pub platform: String,
    /// Fenêtre d'une application web installée.
    pub app: bool,
    pub private: bool,
}

/// Addons actifs d'une fenêtre, avec les secrets qui relient leurs pages au
/// navigateur.
pub struct Registry {
    active: Vec<Active>,
    context: Context,
}

struct Active {
    addon: Addon,
    values: Map<String, Value>,
    /// Joint par l'addon à ses messages : une page ne peut pas se faire passer pour lui.
    token: String,
    /// Nom, dans la page, de la fonction par laquelle le navigateur lui répond.
    door: String,
    /// Étiquette qui enferme son code (voir [`enclose`]), inconnue de lui.
    label: String,
}

fn secret() -> String {
    let mut bytes = [0u8; 16];
    // Sans hasard du système, aucun addon ne doit pouvoir parler au navigateur.
    if getrandom::fill(&mut bytes).is_err() {
        return String::new();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Fichier d'un addon, changé en fonction. Son code ne doit pas pouvoir en
/// sortir en fermant lui-même l'accolade (`} partout(); function x() {`) : il
/// tournerait alors sur tous les sites, sans regard pour ceux qu'il annonce.
/// Le `break` de la fin nomme donc un bloc ouvert au début, d'un nom tiré au
/// hasard : hors de ce bloc, c'est une erreur de syntaxe, et rien ne tourne.
fn enclose(label: &str, code: &str) -> String {
    let strict = if is_strict(code) { "'use strict';\n" } else { "" };
    format!("function (titan) {{\n{strict}{label}: {{\n{code}\nbreak {label};\n}}\n}}")
}

/// Le fichier commence-t-il par la directive « use strict » ? Dans un bloc,
/// elle n'aurait plus d'effet.
fn is_strict(code: &str) -> bool {
    let mut rest = code.trim_start_matches('\u{feff}').trim_start();
    loop {
        rest = if let Some(line) = rest.strip_prefix("//") {
            line.split_once('\n').map_or("", |(_, next)| next).trim_start()
        } else if let Some(block) = rest.strip_prefix("/*") {
            block.split_once("*/").map_or("", |(_, next)| next).trim_start()
        } else {
            return rest.starts_with("'use strict'") || rest.starts_with("\"use strict\"");
        };
    }
}

/// Texte JSON sans risque dans un script.
fn js(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into()).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

impl Registry {
    /// `previous` : ses secrets sont gardés, pour les pages déjà ouvertes.
    pub fn new(addons: &[Addon], states: &States, context: Context, previous: Option<&Self>) -> Self {
        let active = addons
            .iter()
            .filter(|addon| {
                addon.enabled(states)
                    && addon.manifest.supports(&context.platform)
                    && (!context.private || addon.manifest.private)
            })
            .map(|addon| {
                let known = previous.and_then(|registry| registry.find(addon.id()));
                Active {
                    values: addon.values(states),
                    token: known.map_or_else(secret, |known| known.token.clone()),
                    door: known.map_or_else(|| format!("__tfa_{}", secret()), |known| known.door.clone()),
                    label: known.map_or_else(|| format!("tf_{}", secret()), |known| known.label.clone()),
                    addon: addon.clone(),
                }
            })
            .collect();
        Self { active, context }
    }

    fn find(&self, id: &str) -> Option<&Active> {
        self.active.iter().find(|active| active.addon.id() == id)
    }

    /// Un script par addon actif, à exécuter au début de chaque document.
    /// Séparés : une erreur de syntaxe dans l'un n'arrête pas les autres.
    pub fn scripts(&self) -> Vec<String> {
        self.active.iter().filter(|active| !active.addon.manifest.pages.is_empty()).map(|active| self.script(active)).collect()
    }

    fn script(&self, active: &Active) -> String {
        let manifest = &active.addon.manifest;
        let text = |name: &String| active.addon.files.get(name).map(String::as_str).unwrap_or_default();
        let pages: Vec<Value> = manifest
            .pages
            .iter()
            .map(|page| {
                json!({
                    "matches": page.matches, "exclude": page.exclude, "run_at": page.run_at.name(), "frames": page.frames,
                    "window": match page.window {
                        manifest::WindowKind::Any => "any",
                        manifest::WindowKind::App => "app",
                        manifest::WindowKind::Tab => "tab",
                    },
                    "when": page.when, "css": page.css.iter().map(text).collect::<Vec<_>>().join("\n"),
                })
            })
            .collect();
        let settings: Vec<Value> = manifest
            .settings
            .iter()
            .filter(|s| !s.native_only && !manifest.background.iter().any(|job| job.when == s.key))
            .map(|setting| {
                json!({
                    "key": setting.key, "type": setting.kind.name(), "label": setting.label, "description": setting.description,
                    "group": setting.group, "default": setting.default, "min": setting.min, "max": setting.max,
                    "step": setting.step, "unit": setting.unit,
                    "options": setting.options.iter().map(|o| json!({ "value": o.value, "label": o.label })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let commands: Vec<Value> =
            manifest.commands.iter().map(|command| json!({ "id": command.id, "shortcut": command.shortcut })).collect();
        let data = json!({
            "id": manifest.id, "name": manifest.name, "version": manifest.version, "token": active.token, "door": active.door,
            "platform": self.context.platform, "app": self.context.app, "private": self.context.private,
            "media": manifest.permissions.contains(&manifest::Permission::Media) && self.context.platform != "android",
            "pages": pages, "settings": settings, "values": active.values, "commands": commands,
        });
        let code: Vec<String> = manifest
            .pages
            .iter()
            .map(|page| page.js.iter().map(|name| enclose(&active.label, text(name))).collect::<Vec<_>>().join(",\n"))
            .map(|functions| format!("[{functions}]"))
            .collect();
        let tools = if manifest.tools {
            include_str!("../assets/tools.js").replace("/* ISLAND */",include_str!("../assets/island.js"))
        } else { "null".to_owned() };
        format!("(() => {{\n{RUNTIME}\ntitanfoxAddon({}, [{}], {tools});\n}})();", js(&data), code.join(",\n"))
    }

    /// Script qui transmet les réglages aux pages déjà ouvertes.
    pub fn live_script(&self) -> String {
        self.active.iter().map(|active| call(&active.door, &json!({ "settings": active.values }))).collect::<Vec<_>>().join("\n")
    }

    /// Commandes des addons actifs sur la page `url` : identifiant de
    /// l'addon, commande, titre, raccourci. Celle des réglages en dernier.
    pub fn commands(&self, url: &str) -> Vec<(String, String, String, Option<String>)> {
        let mut commands = Vec::new();
        for active in self.active.iter().filter(|active| active.addon.manifest.runs_on(url)) {
            let manifest = &active.addon.manifest;
            for command in &manifest.commands {
                commands.push((manifest.id.clone(), command.id.clone(), command.title.clone(), command.shortcut.clone()));
            }
            if !manifest.settings.is_empty() {
                commands.push((manifest.id.clone(), "__settings".into(), format!("Réglages de « {} »…", manifest.name), None));
            }
        }
        commands
    }

    /// Script qui lance une commande dans la page affichée.
    pub fn command_script(&self, addon: &str, command: &str) -> Option<String> {
        self.find(addon).map(|active| call(&active.door, &json!({ "command": command })))
    }

    /// L'utilisateur a-t-il permis une fois pour toutes à cet addon de
    /// télécharger au nom de son compte ([`SESSION_ALWAYS`]) ?
    pub fn session_always(&self, addon: &str) -> bool {
        self.find(addon).is_some_and(|active| {
            active.addon.manifest.permissions.contains(&manifest::Permission::Media)
                && active.values.get(SESSION_ALWAYS) == Some(&Value::Bool(true))
        })
    }

    /// Cet addon propose-t-il de ne plus poser la question ?
    pub fn offers_session_always(&self, addon: &str) -> bool {
        self.find(addon).is_some_and(|active| active.values.contains_key(SESSION_ALWAYS))
    }

    /// Nom de l'addon actif `addon`.
    pub fn name(&self, addon: &str) -> Option<&str> {
        self.find(addon).map(|active| active.addon.manifest.name.as_str())
    }

    /// Règles de blocage des addons, au format des listes.
    pub fn filters(&self) -> Vec<String> {
        self.active.iter().flat_map(|active| active.addon.manifest.filters.iter().cloned()).collect()
    }

    /// Réglages du navigateur imposés par les addons (le dernier l'emporte).
    pub fn browser_overrides(&self) -> Map<String, Value> {
        self.active.iter().flat_map(|active| active.addon.manifest.browser.clone()).collect()
    }

    fn site_options(&self) -> impl Iterator<Item = &manifest::SiteOptions> {
        self.active.iter().flat_map(|active| &active.addon.manifest.sites)
    }

    /// Un addon demande-t-il que cette page ne soit jamais mise en veille ?
    pub fn keeps_awake(&self, url: &str) -> bool {
        self.site_options().any(|site| site.keep_awake && site.matches.iter().any(|text| pattern::matches(text, url)))
    }

    pub fn keeps_active(&self, id: &str) -> bool {
        self.find(id).is_some_and(|active| active.addon.manifest.keep_active)
    }

    /// Domaines où les addons décident du mode sombre de TitanFox.
    pub fn dark_mode_sites(&self) -> Vec<(String, bool)> {
        self.site_options()
            .filter_map(|site| Some((site, site.dark_mode?)))
            .flat_map(|(site, dark)| site.matches.iter().filter_map(move |text| Some((pattern::host_of(text)?, dark))))
            .collect()
    }
}

/// Appel de la fonction `door` d'un addon, s'il est présent dans la page.
fn call(door: &str, message: &Value) -> String {
    let door = js(&door);
    format!("window[{door}] && window[{door}]({});", js(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addon(json: Value, files: &[(&str, &str)]) -> Addon {
        Addon::new(&json.to_string(), Origin::User, None, |name| {
            files.iter().find(|(file, _)| *file == name).map(|(_, text)| (*text).to_owned()).context("absent")
        })
        .unwrap()
    }

    fn context(private: bool) -> Context {
        Context { platform: "windows".into(), app: false, private }
    }

    #[test]
    fn builtin_addons_are_valid() {
        let (addons, errors) = load(Path::new("/dossier/absent"));
        assert!(errors.is_empty());
        assert!(addons.iter().any(|addon| addon.id() == "youtube-music" && addon.origin == Origin::Builtin));
    }

    #[test]
    fn only_active_addons_reach_the_pages() {
        let base = json!({ "id": "essai", "name": "Essai", "version": "1", "platforms": ["windows"],
            "pages": [{ "matches": ["https://a.fr/*"], "js": ["a.js"], "css": ["a.css"] }], "filters": ["||pub.fr^"] });
        let addons = [addon(base, &[("a.js", "titan.log('bonjour')"), ("a.css", "b{color:red}")])];
        let registry = Registry::new(&addons, &States::new(), context(false), None);
        let scripts = registry.scripts();
        assert_eq!(scripts.len(), 1);
        assert!(scripts[0].contains("titan.log('bonjour')") && scripts[0].contains("b{color:red}"));
        assert_eq!(registry.filters(), ["||pub.fr^"]);

        // Le code est enfermé dans un bloc dont il ne connaît pas le nom.
        assert!(scripts[0].contains(&format!("break {};", registry.active[0].label)));
        assert!(is_strict("// a\n/* b */ 'use strict';\nx") && !is_strict("x; 'use strict'"));

        // Éteint, en navigation privée, ou prévu pour une autre plateforme : rien.
        let off = States::from([("essai".to_owned(), State { enabled: Some(false), ..State::default() })]);
        assert!(Registry::new(&addons, &off, context(false), None).scripts().is_empty());
        assert!(Registry::new(&addons, &States::new(), context(true), None).filters().is_empty());
        let android = Context { platform: "android".into(), ..Context::default() };
        assert!(Registry::new(&addons, &States::new(), android, None).scripts().is_empty());
    }

    #[test]
    fn tools_and_activity_sleep_protection_are_opt_in() {
        let addons = [
            addon(json!({ "id":"veille", "name":"Test", "version":"1", "tools":true, "keep_active":true,
                "pages":[{ "matches":["<all_urls>"] }] }), &[]),
            addon(json!({ "id":"simple", "name":"Test", "version":"1",
                "pages":[{ "matches":["<all_urls>"] }] }), &[]),
        ];
        let registry = Registry::new(&addons, &States::new(), context(false), None);
        assert!(registry.keeps_active("veille"));
        assert!(!registry.keeps_active("simple"));
        assert!(!registry.keeps_active("absent"));
        let scripts = registry.scripts();
        assert!(scripts[0].contains("function tools(titan)"));
        assert!(!scripts[1].contains("function tools(titan)"));
        let private = Registry::new(&addons, &States::new(), context(true), None);
        assert!(private.scripts().is_empty());
        assert!(!private.keeps_active("veille"));
    }

    #[test]
    fn secrets_survive_a_settings_change() {
        let addons = [addon(json!({ "id": "essai", "name": "E", "version": "1", "pages": [{ "matches": ["https://a.fr/*"] }] }), &[])];
        let first = Registry::new(&addons, &States::new(), context(false), None);
        let second = Registry::new(&addons, &States::new(), context(false), Some(&first));
        let other = Registry::new(&addons, &States::new(), context(false), None);
        assert_eq!(first.scripts(), second.scripts());
        assert_ne!(first.scripts(), other.scripts());
        assert_eq!(first.active[0].token.len(), 32);
    }

    #[test]
    fn site_options_are_found_by_page() {
        let addons = [addon(
            json!({ "id": "essai", "name": "E", "version": "1", "sites": [{ "matches": ["https://*.a.fr/*"], "dark_mode": false, "keep_awake": true }] }),
            &[],
        )];
        let registry = Registry::new(&addons, &States::new(), context(false), None);
        assert!(registry.keeps_awake("https://x.a.fr/1") && !registry.keeps_awake("https://b.fr/"));
        assert_eq!(registry.dark_mode_sites(), [("a.fr".to_owned(), false)]);
    }
}
