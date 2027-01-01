//! Ce que voit un outil : le navigateur, l'état gardé pour chaque page et les
//! droits de la clé employée.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};

use crate::keys::Access;
use crate::tools;

/// Identifiant d'une page (onglet), unique parmi toutes les fenêtres.
pub type PageId = u64;

/// Attente par défaut d'une réponse du moteur.
pub const CDP_TIMEOUT: Duration = Duration::from_secs(15);

/// Page ouverte dans le navigateur.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PageInfo {
    pub id: PageId,
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// Page affichée au premier plan de sa fenêtre.
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub loading: bool,
    /// Page web (sinon, page interne de TitanFox : ses outils sont refusés).
    #[serde(default)]
    pub web: bool,
}

/// Le navigateur piloté. Les appels bloquent le thread de la connexion, jamais
/// celui de l'interface.
pub trait Backend: Send + Sync + 'static {
    /// Commande traitée par le navigateur lui-même. Commandes attendues :
    /// - `pages` → `[PageInfo]` ;
    /// - `new_page` `{url, background, private}` → `PageInfo` ;
    /// - `close_page` `{id}`, `select_page` `{id, front}` ;
    /// - `wake_page` `{id}` : charge une page en veille et l'y laisse ;
    /// - `navigate` `{id, url}`, `reload` `{id}`, `back` `{id}`, `forward` `{id}` ;
    /// - `resize_page` `{id, width, height}` : taille voulue de la page, en
    ///   pixels CSS ; la fenêtre suit ;
    /// - `open_devtools` `{id}` ;
    /// - `eval` `{id, script}` → valeur JSON (sans protocole DevTools) ;
    /// - `screenshot` `{id}` → `{image_png}` (idem) ;
    /// - `ffmpeg` `{}` → chemin de ffmpeg ou `null` ;
    /// - et les outils propres à TitanFox ([`Backend::own_tools`]).
    fn browser(&self, command: &str, args: Value, timeout: Duration) -> Result<Value, String>;

    /// Envoie une commande du protocole DevTools à la page. `session` : cadre
    /// d'un autre site, attaché par `Target.setAutoAttach` (mode « flatten »).
    fn cdp(&self, page: PageId, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String>;

    /// Demande la remise de ces événements DevTools à [`Sessions::on_event`].
    /// Les noms s'ajoutent à ceux déjà demandés pour la page.
    fn watch(&self, page: PageId, events: &[&str]) -> Result<(), String>;

    /// Le moteur connaît-il le protocole DevTools ?
    fn has_cdp(&self) -> bool;

    /// Outils propres au navigateur, au format de `tools/list` ; ils sont
    /// exécutés par [`Backend::browser`]. `annotations.readOnlyHint` dit s'ils
    /// sont permis à une clé en lecture seule ; `hidden` : accepté sans être
    /// annoncé (ancien nom).
    fn own_tools(&self) -> Vec<Value> {
        Vec::new()
    }
}

/// Résultat d'un outil.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub text: String,
    /// Images jointes : type MIME et contenu en base64.
    pub images: Vec<(String, String)>,
}

impl Output {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), images: Vec::new() }
    }

    pub fn json(value: &Value) -> Self {
        Self::text(serde_json::to_string_pretty(value).unwrap_or_default())
    }

    pub fn image(mime: impl Into<String>, base64: impl Into<String>) -> Self {
        Self { text: String::new(), images: vec![(mime.into(), base64.into())] }
    }

    /// Ajoute un paragraphe.
    pub fn push(&mut self, text: impl AsRef<str>) {
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(text.as_ref());
    }
}

/// État gardé pour une page entre deux appels ; chaque famille d'outils a le sien.
#[derive(Default)]
pub struct PageState {
    /// Un outil à la fois par page.
    pub busy: Mutex<()>,
    pub interact: Mutex<tools::interact::State>,
    pub collect: Mutex<tools::collect::State>,
    pub measure: Mutex<tools::measure::State>,
}

/// État de toutes les pages pilotées, commun aux clients.
#[derive(Default)]
pub struct Sessions {
    pages: Mutex<HashMap<PageId, Arc<PageState>>>,
}

/// Verrou, même après la panique d'un autre outil.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Sessions {
    pub fn page(&self, page: PageId) -> Arc<PageState> {
        lock(&self.pages).entry(page).or_default().clone()
    }

    /// Événement DevTools d'une page suivie. Appelé par le navigateur, dans
    /// l'ordre ; ne doit pas bloquer (aucun appel au navigateur d'ici).
    pub fn on_event(&self, page: PageId, session: Option<&str>, method: &str, params: &Value) {
        let Some(state) = lock(&self.pages).get(&page).cloned() else { return };
        tools::interact::on_event(&state, session, method, params);
        tools::collect::on_event(&state, session, method, params);
        tools::measure::on_event(&state, session, method, params);
    }

    /// Page fermée, ou moteur relancé : son état ne vaut plus rien.
    pub fn forget(&self, page: PageId) {
        lock(&self.pages).remove(&page);
    }

    pub fn forget_all(&self) {
        lock(&self.pages).clear();
    }
}

/// Contexte d'un appel d'outil.
pub struct Ctx<'a> {
    /// Partagé : un outil qui dure (enregistrement vidéo), ou une commande qu'un
    /// dialogue bloque, en garde un clone dans son propre thread.
    pub backend: &'a Arc<dyn Backend>,
    pub sessions: &'a Sessions,
    pub access: Access,
}

impl Ctx<'_> {
    /// Commande DevTools adressée au document principal de la page.
    pub fn cdp(&self, page: PageId, method: &str, params: Value) -> Result<Value, String> {
        self.backend.cdp(page, None, method, params, CDP_TIMEOUT)
    }

    /// Commande adressée à un cadre attaché, avec un délai choisi.
    pub fn cdp_in(&self, page: PageId, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.backend.cdp(page, session, method, params, timeout)
    }

    pub fn browser(&self, command: &str, args: Value) -> Result<Value, String> {
        self.backend.browser(command, args, CDP_TIMEOUT)
    }

    pub fn pages(&self) -> Result<Vec<PageInfo>, String> {
        serde_json::from_value(self.browser("pages", json!({}))?).map_err(|error| error.to_string())
    }

    /// Page visée par l'argument `pageId` ; sans lui, la page sélectionnée.
    pub fn page(&self, args: &Value) -> Result<PageInfo, String> {
        let pages = self.pages()?;
        let page = match args.get("pageId") {
            None | Some(Value::Null) => pages.into_iter().find(|page| page.selected).ok_or("aucune page sélectionnée")?,
            Some(id) => {
                let id = number(id).ok_or("« pageId » doit être un nombre")?;
                pages
                    .into_iter()
                    .find(|page| page.id == id)
                    .ok_or_else(|| format!("page {id} introuvable : voir list_pages"))?
            },
        };
        Ok(page)
    }

    /// Comme [`Ctx::page`], pour agir dans la page : refuse les pages internes
    /// et réveille celles en veille.
    pub fn web_page(&self, args: &Value) -> Result<PageInfo, String> {
        let page = self.page(args)?;
        if !page.web {
            return Err(format!("la page {} est une page interne de TitanFox, pas une page web", page.id));
        }
        self.browser("wake_page", json!({ "id": page.id }))?;
        Ok(page)
    }

    /// Chemin d'un fichier de cet ordinateur donné par l'assistant, à lire ou
    /// à écrire : réservé aux clés qui ont accès aux fichiers.
    pub fn file(&self, path: &str) -> Result<PathBuf, String> {
        if !self.access.files {
            return Err("cette clé n'a pas accès aux fichiers de l'ordinateur (Réglages › TitanFox › Développeurs › Pilotage par MCP)".into());
        }
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("donnez un chemin absolu".into());
        }
        Ok(path)
    }
}

/// Nombre entier, même écrit en texte ou avec une virgule nulle.
pub fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_f64().filter(|n| n.fract() == 0. && *n >= 0.).map(|n| n as u64))
        .or_else(|| value.as_str()?.trim().parse().ok())
}

/// Argument texte obligatoire.
pub fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name).and_then(Value::as_str).ok_or_else(|| format!("paramètre « {name} » manquant"))
}

pub fn flag(args: &Value, name: &str) -> Option<bool> {
    args.get(name).and_then(|value| value.as_bool().or_else(|| value.as_str()?.parse().ok()))
}
