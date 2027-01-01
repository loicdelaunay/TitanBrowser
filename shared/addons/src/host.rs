//! Côté navigateur : messages envoyés par les addons depuis leurs pages.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::Url;

use crate::manifest::{Manifest, Permission};
use crate::{Registry, call};

/// Début des messages des addons, parmi ceux des pages.
pub const MESSAGE_PREFIX: &str = "__tf_addon:";

const MAX_STORAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// Ce que le navigateur doit faire d'un message.
#[derive(Debug)]
pub enum Action {
    /// Script à exécuter dans la page (réponse à l'addon).
    Reply(String),
    /// Requête à faire hors du fil d'interface : [`FetchRequest::run`] donne le script de réponse.
    Fetch(Box<FetchRequest>),
    /// Réglage changé depuis la page : à enregistrer.
    SaveSetting { addon: String, key: String, value: Value },
    OpenTab(String),
    Toast(String),
    /// État temporaire dans la barre d'outils. Texte vide pour le retirer.
    Status { addon: String, text: String, step: u8 },
    Live { addon: String, card: Option<Box<crate::live::Card>> },
    /// Vidéos des sites (`titan.media`) : le navigateur répond avec [`Reply::script`].
    /// `addon` : celui qui demande.
    Media { addon: String, ask: MediaAsk, reply: Reply },
    /// Message refusé ou sans suite.
    Ignore,
}

/// Demande de `titan.media`. L'adresse est celle d'un site de l'addon.
#[derive(Debug, PartialEq)]
pub enum MediaAsk {
    /// Outils prêts ? Avancement de leur installation.
    Status,
    /// Qualités proposées. `session` : au nom du compte de l'utilisateur, si
    /// celui-ci l'accepte (au navigateur de le lui demander).
    Info { url: String, session: bool },
    /// `value` : la demande, à vérifier par le gestionnaire de téléchargements ;
    /// `value.session` comme ci-dessus.
    Download { url: String, value: Value },
}

/// Réglage (`toggle`) par lequel un addon qui a la permission `media` peut
/// utiliser le compte de l'utilisateur sans le redemander à chaque vidéo. Une
/// page ne peut que le couper : l'activer se fait dans l'interface de TitanFox.
pub const SESSION_ALWAYS: &str = "session_always";

/// De quoi répondre plus tard à la page.
#[derive(Clone, Debug)]
pub struct Reply {
    door: String,
    n: u64,
}

impl Reply {
    pub fn script(&self, result: Result<Value, String>) -> String {
        answer(&self.door, self.n, result.map_err(anyhow::Error::msg))
    }

    /// Refus que l'addon peut reconnaître à son `code` (`error.code`).
    pub fn refusal(&self, reason: &str, code: &str) -> String {
        call(&self.door, &json!({ "n": self.n, "error": reason, "code": code }))
    }
}

#[derive(Deserialize)]
struct Message {
    a: String,
    t: String,
    m: String,
    #[serde(default)]
    n: u64,
    #[serde(default)]
    key: String,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    url: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    body: Option<String>,
}

fn answer(door: &str, n: u64, result: Result<Value>) -> String {
    let message = match result {
        Ok(value) => json!({ "n": n, "value": value }),
        Err(error) => json!({ "n": n, "error": format!("{error:#}") }),
    };
    call(door, &message)
}

impl Registry {
    /// Message `body` (après [`MESSAGE_PREFIX`]) de la page `page_url`.
    /// Refusé si le secret n'est pas le bon ou si l'addon n'agit pas sur cette page.
    pub fn handle(&self, page_url: &str, body: &str, storage: &Storage) -> Action {
        let Ok(message) = serde_json::from_str::<Message>(body) else { return Action::Ignore };
        let Some(active) = self.find(&message.a) else { return Action::Ignore };
        if active.token.is_empty() || message.t != active.token || !active.addon.manifest.runs_on(page_url) {
            return Action::Ignore;
        }
        let manifest = &active.addon.manifest;
        let reply = |result| Action::Reply(answer(&active.door, message.n, result));
        match message.m.as_str() {
            "get" => reply(Ok(storage.get(&message.a, &message.key))),
            "all" => reply(Ok(Value::Object(storage.all(&message.a)))),
            // Navigation privée : rien n'est écrit.
            "set" if self.context.private => reply(Ok(Value::Null)),
            "set" => reply(storage.set(&message.a, &message.key, message.value).map(|()| Value::Null)),
            "setting" => {
                let known = manifest.settings.iter().find(|setting| setting.key == message.key);
                if manifest.background.iter().any(|job| job.when == message.key)
                    || known.is_some_and(|s| s.native_only)
                    || (message.key == SESSION_ALWAYS && message.value != Value::Bool(false)) {
                    return Action::Ignore;
                }
                match known.and_then(|setting| setting.accept(&message.value)) {
                    Some(value) => Action::SaveSetting { addon: message.a, key: message.key, value },
                    None => Action::Ignore,
                }
            },
            "fetch" => Action::Fetch(Box::new(FetchRequest {
                manifest: manifest.clone(),
                door: active.door.clone(),
                n: message.n,
                url: message.url,
                method: message.method,
                headers: message.headers,
                body: message.body,
            })),
            "tab" if message.url.starts_with("https://") || message.url.starts_with("http://") => Action::OpenTab(message.url),
            "toast" => Action::Toast(message.text.chars().take(200).collect()),
            "live" if !self.context.app && self.context.platform != "android" && !self.context.private => {
                let Ok(card) = crate::live::parse(message.value, page_url) else { return Action::Ignore };
                Action::Live { addon: message.a, card }
            }
            "status" if !self.context.app && self.context.platform != "android" => {
                let Some(step @ 0..=4) = message.value.as_u64() else { return Action::Ignore };
                let text: String = message.text.chars()
                    .filter(|c| c.is_alphanumeric() || " .,:’'-–·/%€£$".contains(*c))
                    .take(32).collect();
                Action::Status { addon: message.a, text: text.trim().to_owned(), step: step as u8 }
            },
            "media_status" | "media_info" | "media_download" => {
                if !manifest.permissions.contains(&Permission::Media) {
                    return reply(Err(anyhow::anyhow!("« permissions » de addon.json ne contient pas « media »")));
                }
                let ask = match message.m.as_str() {
                    "media_status" => MediaAsk::Status,
                    // Un addon ne télécharge que sur les sites où il agit.
                    _ if !manifest.runs_on(&message.url) => return reply(Err(anyhow::anyhow!("adresse hors des sites de l'addon"))),
                    "media_info" => MediaAsk::Info { url: message.url, session: message.value["session"] == true },
                    _ => MediaAsk::Download { url: message.url, value: message.value },
                };
                Action::Media { addon: message.a, ask, reply: Reply { door: active.door.clone(), n: message.n } }
            },
            _ => Action::Ignore,
        }
    }
}

/// Requête demandée par `titan.fetch`.
#[derive(Debug)]
pub struct FetchRequest {
    manifest: Manifest,
    door: String,
    n: u64,
    url: String,
    method: String,
    headers: HashMap<String, String>,
    body: Option<String>,
}

impl FetchRequest {
    /// Fait la requête (bloquant) et renvoie le script de réponse.
    pub fn run(self) -> String {
        let result = self.send();
        answer(&self.door, self.n, result)
    }

    fn check(&self, url: &Url) -> Result<()> {
        let host = url.host_str().unwrap_or_default();
        if url.scheme() != "https" {
            bail!("https obligatoire");
        }
        if !self.manifest.allows_host(host) {
            bail!("{host} n'est pas dans « hosts » de addon.json");
        }
        Ok(())
    }

    fn send(&self) -> Result<Value> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            // Suivies ici, pour vérifier chaque domaine.
            .max_redirects(0)
            .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut url = Url::parse(&self.url).context("adresse illisible")?;
        let mut method = self.method.to_ascii_uppercase();
        if !matches!(method.as_str(), "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE") {
            bail!("méthode {method:?} refusée");
        }
        let mut body = self.body.clone().unwrap_or_default();
        for _ in 0..=MAX_REDIRECTS {
            self.check(&url)?;
            let mut request = ureq::http::Request::builder().method(method.as_str()).uri(url.as_str());
            for (name, value) in &self.headers {
                if !matches!(name.to_ascii_lowercase().as_str(), "host" | "content-length" | "connection" | "cookie") {
                    request = request.header(name, value);
                }
            }
            let mut response = agent.run(request.body(body.clone()).context("requête mal formée")?).context("requête sans réponse")?;
            let status = response.status().as_u16();
            let location = response.headers().get("location").and_then(|value| value.to_str().ok()).map(str::to_owned);
            if let Some(next) = location.filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308)) {
                url = url.join(&next).context("redirection illisible")?;
                if !matches!(status, 307 | 308) {
                    method = "GET".into();
                    body.clear();
                }
                continue;
            }
            let text = response.body_mut().with_config().limit(MAX_RESPONSE_BYTES).lossy_utf8(true).read_to_string().context("réponse illisible")?;
            return Ok(json!({ "status": status, "url": url.as_str(), "body": text }));
        }
        bail!("trop de redirections")
    }
}

/// Données gardées par les addons (`titan.storage`) : un fichier JSON par addon.
pub struct Storage {
    dir: PathBuf,
    loaded: Mutex<HashMap<String, Map<String, Value>>>,
}

impl Storage {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("addons-data"), loaded: Mutex::default() }
    }

    fn path(&self, addon: &str) -> PathBuf {
        self.dir.join(format!("{addon}.json"))
    }

    fn with<T>(&self, addon: &str, read: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
        let mut loaded = self.loaded.lock().unwrap_or_else(|p| p.into_inner());
        let data = loaded.entry(addon.to_owned()).or_insert_with(|| {
            fs::read_to_string(self.path(addon)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
        });
        read(data)
    }

    pub fn get(&self, addon: &str, key: &str) -> Value {
        self.with(addon, |data| data.get(key).cloned().unwrap_or_default())
    }

    pub fn all(&self, addon: &str) -> Map<String, Value> {
        self.with(addon, |data| data.clone())
    }

    /// `null` retire la clé.
    pub fn set(&self, addon: &str, key: &str, value: Value) -> Result<()> {
        if key.is_empty() || key.len() > 512 {
            bail!("clé vide ou trop longue");
        }
        self.with(addon, |data| {
            let before = match value {
                Value::Null => data.remove(key),
                value => data.insert(key.to_owned(), value),
            };
            let text = serde_json::to_string(data)?;
            if text.len() > MAX_STORAGE_BYTES {
                // Refusé : la valeur d'avant revient.
                match before {
                    Some(value) => data.insert(key.to_owned(), value),
                    None => data.remove(key),
                };
                bail!("stockage plein ({} Mo au plus)", MAX_STORAGE_BYTES / 1024 / 1024);
            }
            fs::create_dir_all(&self.dir)?;
            let path = self.path(addon);
            let tmp = path.with_extension("json.tmp");
            fs::write(&tmp, text)?;
            fs::rename(&tmp, &path)?;
            Ok(())
        })
    }

    /// Oublie les données d'un addon retiré.
    pub fn clear(&self, addon: &str) {
        self.loaded.lock().unwrap_or_else(|p| p.into_inner()).remove(addon);
        let _ = fs::remove_file(self.path(addon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Addon, Context, States};

    fn setup(private: bool) -> (Registry, Storage, PathBuf) {
        let manifest = json!({ "id": "essai", "name": "E", "version": "1", "private": true, "hosts": ["api.a.fr"],
            "pages": [{ "matches": ["https://a.fr/*"] }],
            "settings": [{ "key": "force", "type": "number", "label": "F", "default": 1, "max": 5 }] });
        let addon = Addon::new(&manifest.to_string(), crate::Origin::User, None, |_| bail!("absent")).unwrap();
        let context = Context { platform: "windows".into(), app: false, private };
        let dir = std::env::temp_dir().join(format!("titanfox-addons-{}", crate::secret()));
        (Registry::new(&[addon], &States::new(), context, None), Storage::new(&dir), dir)
    }

    fn message(registry: &Registry, extra: Value) -> String {
        let mut message = json!({ "a": "essai", "t": registry.active[0].token, "n": 7 });
        message.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        message.to_string()
    }

    #[test]
    fn values_are_kept_and_answered() {
        let (registry, storage, dir) = setup(false);
        let page = "https://a.fr/x";
        let set = message(&registry, json!({ "m": "set", "key": "k", "value": { "v": [1, 2] } }));
        assert!(matches!(registry.handle(page, &set, &storage), Action::Reply(_)));
        // Relu depuis le disque.
        let Action::Reply(script) = registry.handle(page, &message(&registry, json!({ "m": "get", "key": "k" })), &Storage::new(&dir)) else {
            panic!("réponse attendue")
        };
        assert!(script.contains(r#""n":7"#) && script.contains(r#"{"v":[1,2]}"#) && script.contains(&registry.active[0].door), "{script}");
        storage.clear("essai");
        assert_eq!(Storage::new(&dir).get("essai", "k"), Value::Null);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_page_cannot_grant_background_or_reveal_messages() {
        let addon = Addon::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/gmail-plus")).unwrap();
        let registry = Registry::new(&[addon], &States::new(), Context { platform:"windows".into(), app:false, private:false }, None);
        let storage = Storage::new(&std::env::temp_dir());
        for key in ["account0","account1","account2","details"] {
            let body = message(&registry, json!({"a":"gmail-plus","m":"setting","key":key,"value":true}));
            assert!(matches!(registry.handle("https://mail.google.com/", &body, &storage), Action::Ignore));
        }
    }

    #[test]
    fn toolbar_status_is_scoped_and_bounded() {
        let (registry, storage, _) = setup(false);
        let body = message(&registry, json!({"m":"status","text":"En\nroute 🚲","value":2}));
        assert!(matches!(registry.handle("https://a.fr/", &body, &storage),
            Action::Status { addon, text, step: 2 } if addon == "essai" && text == "Enroute"));
        assert!(matches!(registry.handle("https://b.fr/", &body, &storage), Action::Ignore));
        let invalid = message(&registry, json!({"m":"status","text":"test","value":5}));
        assert!(matches!(registry.handle("https://a.fr/", &invalid, &storage), Action::Ignore));
    }

    #[test]
    fn forged_messages_are_ignored() {
        let (registry, storage, _) = setup(false);
        let good = message(&registry, json!({ "m": "toast", "text": "ok" }));
        assert!(matches!(registry.handle("https://a.fr/", &good, &storage), Action::Toast(_)));
        // Mauvais secret, autre site, addon inconnu, message illisible.
        assert!(matches!(registry.handle("https://a.fr/", &good.replace(&registry.active[0].token, "0"), &storage), Action::Ignore));
        assert!(matches!(registry.handle("https://pirate.net/", &good, &storage), Action::Ignore));
        assert!(matches!(registry.handle("https://a.fr/", &good.replace("essai", "autre"), &storage), Action::Ignore));
        assert!(matches!(registry.handle("https://a.fr/", "{", &storage), Action::Ignore));
        // Un addon n'ouvre que des adresses du web.
        let file = message(&registry, json!({ "m": "tab", "url": "file:///C:/x" }));
        assert!(matches!(registry.handle("https://a.fr/", &file, &storage), Action::Ignore));
    }

    #[test]
    fn media_needs_a_permission_and_the_addon_site() {
        let make = |permissions: Value| {
            let manifest = json!({ "id": "essai", "name": "E", "version": "1", "permissions": permissions, "pages": [{ "matches": ["https://a.fr/*"] }] });
            let addon = Addon::new(&manifest.to_string(), crate::Origin::User, None, |_| bail!("absent")).unwrap();
            Registry::new(&[addon], &States::new(), Context { platform: "windows".into(), app: false, private: false }, None)
        };
        let storage = Storage::new(Path::new("absent"));
        let ask = |registry: &Registry, url: &str| {
            registry.handle("https://a.fr/", &message(registry, json!({ "m": "media_download", "url": url, "value": { "x": 1 } })), &storage)
        };
        let allowed = make(json!(["media"]));
        let Action::Media { ask: MediaAsk::Download { url, value }, reply, .. } = ask(&allowed, "https://a.fr/v") else { panic!("demande attendue") };
        assert_eq!((url.as_str(), value), ("https://a.fr/v", json!({ "x": 1 })));
        assert!(reply.script(Err("raison".into())).contains("raison"));
        assert!(reply.refusal("raison", "account").contains(r#""code":"account""#));
        assert!(matches!(ask(&allowed, "https://ailleurs.fr/v"), Action::Reply(script) if script.contains("hors des sites")));
        assert!(matches!(ask(&make(json!([])), "https://a.fr/v"), Action::Reply(script) if script.contains("permissions")));
    }

    #[test]
    fn a_page_cannot_allow_the_session_for_good() {
        let manifest = json!({ "id": "essai", "name": "E", "version": "1", "permissions": ["media"], "pages": [{ "matches": ["https://a.fr/*"] }],
            "settings": [{ "key": SESSION_ALWAYS, "type": "toggle", "label": "Toujours", "default": false }] });
        let addon = Addon::new(&manifest.to_string(), crate::Origin::User, None, |_| bail!("absent")).unwrap();
        let mut states = States::new();
        let context = || Context { platform: "windows".into(), app: false, private: false };
        let registry = Registry::new(std::slice::from_ref(&addon), &states, context(), None);
        let storage = Storage::new(Path::new("absent"));
        let send = |extra: Value| registry.handle("https://a.fr/", &message(&registry, extra), &storage);
        for value in [json!(true), json!("true"), json!(1)] {
            assert!(matches!(send(json!({ "m": "setting", "key": SESSION_ALWAYS, "value": value })), Action::Ignore));
        }
        assert!(matches!(send(json!({ "m": "setting", "key": SESSION_ALWAYS, "value": false })), Action::SaveSetting { .. }));
        // Demandée vidéo par vidéo, elle est signalée au navigateur, qui décide.
        let ask = |value: Value| match send(json!({ "m": "media_info", "url": "https://a.fr/v", "value": value })) {
            Action::Media { addon, ask: MediaAsk::Info { session, .. }, .. } => (addon, session),
            other => panic!("{other:?}"),
        };
        assert_eq!(ask(json!({ "session": true })), ("essai".to_owned(), true));
        assert_eq!(ask(Value::Null), ("essai".to_owned(), false));

        assert!(!registry.session_always("essai"));
        states.entry("essai".into()).or_default().settings.insert(SESSION_ALWAYS.into(), json!(true));
        let registry = Registry::new(&[addon], &states, context(), None);
        assert!(registry.session_always("essai") && !registry.session_always("autre"));
    }

    #[test]
    fn settings_are_checked_before_being_saved() {
        let (registry, storage, _) = setup(false);
        let save = |value: Value| registry.handle("https://a.fr/", &message(&registry, json!({ "m": "setting", "key": "force", "value": value })), &storage);
        assert!(matches!(save(json!(9)), Action::SaveSetting { value, .. } if value == json!(5.0)));
        assert!(matches!(save(json!("x")), Action::Ignore));
    }

    #[test]
    fn private_windows_write_nothing() {
        let (registry, storage, dir) = setup(true);
        let set = message(&registry, json!({ "m": "set", "key": "k", "value": 1 }));
        assert!(matches!(registry.handle("https://a.fr/", &set, &storage), Action::Reply(_)));
        assert!(!dir.exists());
    }

    #[test]
    fn requests_stay_on_declared_hosts() {
        let (registry, storage, _) = setup(false);
        for (url, reason) in [("https://pirate.net/", "hosts"), ("http://api.a.fr/", "https"), ("n'importe", "illisible")] {
            let body = message(&registry, json!({ "m": "fetch", "url": url, "method": "GET" }));
            let Action::Fetch(request) = registry.handle("https://a.fr/", &body, &storage) else { panic!("requête attendue") };
            let script = request.run();
            assert!(script.contains("error") && script.contains(reason), "{url} : {script}");
        }
    }
}
