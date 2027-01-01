//! Addons de TitanFox sur Android : le code de l'ordinateur
//! (`titanfox-addons`), avec les mêmes fichiers d'addons.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde_json::json;
use titanfox_addons::catalogue::Catalogue;
use titanfox_addons::userscript;
use titanfox_addons::{self as addons, Action, Addon, Context, MESSAGE_PREFIX, Registry, States, Storage};

use crate::CoreError;

/// Commande d'un addon, pour le menu.
#[derive(uniffi::Record)]
pub struct AddonCommand {
    pub addon: String,
    pub command: String,
    pub title: String,
}

/// Ce que l'application doit faire d'un message d'addon.
#[derive(uniffi::Enum)]
pub enum AddonAction {
    /// Script à exécuter dans la page.
    Run { script: String },
    /// Réglage à enregistrer (`value` : JSON).
    SaveSetting { addon: String, key: String, value: String },
    OpenTab { url: String },
    Toast { text: String },
    Nothing,
}

/// Script utilisateur prêt à être installé : ses bibliothèques sont déjà
/// téléchargées, ce que l'écran montre est ce qui sera installé.
#[derive(uniffi::Object)]
pub struct UserScriptDraft {
    draft: userscript::Draft,
    replaces: Option<String>,
}

/// Ce qu'il faut montrer avant d'accepter un script utilisateur.
#[derive(uniffi::Record)]
pub struct UserScriptInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    /// D'où il vient ; vide : un fichier.
    pub source: String,
    /// Version installée qu'il remplace.
    pub replaces: Option<String>,
    pub matches: Vec<String>,
    pub exclude: Vec<String>,
    pub all_sites: bool,
    /// Domaines qu'il pourra joindre (« *.api.fr » : sous-domaines compris).
    pub connect: Vec<String>,
    pub storage: bool,
    pub libraries: Vec<UserScriptLibrary>,
    pub warnings: Vec<String>,
    pub sha256: String,
    pub code: String,
}

#[derive(uniffi::Record)]
pub struct UserScriptLibrary {
    pub url: String,
    pub sha256: String,
}

#[uniffi::export]
impl UserScriptDraft {
    pub fn info(&self) -> UserScriptInfo {
        let draft = &self.draft;
        UserScriptInfo {
            name: draft.name.clone(),
            version: draft.version.clone(),
            description: draft.description.clone(),
            author: draft.author.clone(),
            source: draft.record.source.clone(),
            replaces: self.replaces.clone(),
            matches: draft.matches.clone(),
            exclude: draft.exclude.clone(),
            all_sites: draft.all_sites,
            connect: draft.connect.clone(),
            storage: draft.storage,
            libraries: draft.record.requires.iter().map(|l| UserScriptLibrary { url: l.url.clone(), sha256: l.sha256.clone() }).collect(),
            warnings: draft.warnings.clone(),
            sha256: draft.record.sha256.clone(),
            code: draft.code.clone(),
        }
    }
}

/// L'adresse est-elle celle d'un script utilisateur (`.user.js`) ?
#[uniffi::export]
pub fn is_user_script_url(url: String) -> bool {
    userscript::is_script_url(&url)
}

/// Le texte est-il un script utilisateur ?
#[uniffi::export]
pub fn is_user_script(text: String) -> bool {
    userscript::is_script(&text)
}

struct Loaded {
    list: Vec<Addon>,
    /// Dossiers illisibles, avec la raison.
    errors: Vec<(String, String)>,
    states: States,
    normal: Arc<Registry>,
    private: Arc<Registry>,
}

impl Loaded {
    fn new(data: &Path, states: States, previous: Option<&Self>) -> Self {
        let (list, errors) = addons::load(data);
        Self::with(list, errors, states, previous)
    }

    fn with(list: Vec<Addon>, errors: Vec<(String, String)>, states: States, previous: Option<&Self>) -> Self {
        let registry = |private, previous: Option<&Arc<Registry>>| {
            let context = Context { platform: PLATFORM.into(), app: false, private };
            Arc::new(Registry::new(&list, &states, context, previous.map(Arc::as_ref)))
        };
        let normal = registry(false, previous.map(|loaded| &loaded.normal));
        let private = registry(true, previous.map(|loaded| &loaded.private));
        Self { list, errors, states, normal, private }
    }
}

#[derive(uniffi::Object)]
pub struct Addons {
    data: PathBuf,
    storage: Storage,
    loaded: RwLock<Loaded>,
    /// Dernier catalogue lu.
    catalogue: RwLock<Option<Arc<Catalogue>>>,
}

const PLATFORM: &str = "android";

impl Addons {
    fn read<T>(&self, read: impl FnOnce(&Loaded) -> T) -> T {
        read(&self.loaded.read().unwrap_or_else(|p| p.into_inner()))
    }

    fn registry(&self, incognito: bool) -> Arc<Registry> {
        self.read(|loaded| if incognito { loaded.private.clone() } else { loaded.normal.clone() })
    }

    fn reload(&self) {
        let mut loaded = self.loaded.write().unwrap_or_else(|p| p.into_inner());
        *loaded = Loaded::new(&self.data, loaded.states.clone(), Some(&loaded));
    }
}

#[uniffi::export]
impl Addons {
    /// `data_dir` : dossier des addons installés et de leurs données.
    #[uniffi::constructor]
    pub fn new(data_dir: String) -> Arc<Self> {
        let data = PathBuf::from(data_dir);
        Arc::new(Self { storage: Storage::new(&data), loaded: RwLock::new(Loaded::new(&data, States::new(), None)), catalogue: RwLock::new(None), data })
    }

    /// Choix de l'utilisateur (JSON : le réglage `addons` de l'ordinateur) ;
    /// vrai si quelque chose a changé.
    pub fn configure(&self, states_json: String) -> bool {
        let states: States = serde_json::from_str(&states_json).unwrap_or_default();
        let mut loaded = self.loaded.write().unwrap_or_else(|p| p.into_inner());
        if loaded.states == states {
            return false;
        }
        *loaded = Loaded::with(loaded.list.clone(), loaded.errors.clone(), states, Some(&loaded));
        true
    }

    /// Addons et leurs réglages, pour l'écran des réglages (JSON).
    pub fn list(&self) -> String {
        self.read(|loaded| {
            let addons: Vec<_> = loaded
                .list
                .iter()
                .map(|addon| {
                    let manifest = &addon.manifest;
                    let values = addon.values(&loaded.states);
                    let settings: Vec<_> = manifest
                        .settings
                        .iter()
                        .map(|setting| {
                            json!({
                                "key": setting.key, "type": setting.kind.name(), "label": setting.label, "description": setting.description,
                                "group": setting.group, "value": values[&setting.key], "unit": setting.unit,
                                "min": setting.min.unwrap_or(0.), "max": setting.max.unwrap_or(100.), "step": setting.step.unwrap_or(1.),
                                "options": setting.options.iter().map(|o| json!({ "value": o.value, "label": o.label })).collect::<Vec<_>>(),
                            })
                        })
                        .collect();
                    json!({
                        "id": manifest.id, "name": manifest.name, "version": manifest.version, "description": manifest.description,
                        "author": manifest.author, "removable": addon.removable(), "enabled": addon.enabled(&loaded.states),
                        "supported": manifest.supports("android"), "settings": settings,
                        "script": userscript::record(addon).is_some(),
                        "sites": manifest.pages.iter().flat_map(|page| page.matches.iter()).collect::<Vec<_>>(),
                    })
                })
                .collect();
            json!({ "addons": addons, "errors": loaded.errors.iter().map(|(folder, error)| format!("{folder} : {error}")).collect::<Vec<_>>() })
                .to_string()
        })
    }

    pub fn scripts(&self, incognito: bool) -> Vec<String> {
        self.registry(incognito).scripts()
    }

    pub fn live_script(&self, incognito: bool) -> String {
        self.registry(incognito).live_script()
    }

    /// Règles pour le bloqueur, au format des listes.
    pub fn filters(&self) -> Vec<String> {
        self.registry(false).filters()
    }

    /// Sites où un addon coupe ou force le mode sombre de TitanFox.
    pub fn dark_mode_sites(&self) -> std::collections::HashMap<String, bool> {
        self.registry(false).dark_mode_sites().into_iter().collect()
    }

    pub fn keeps_awake(&self, url: String, incognito: bool) -> bool {
        self.registry(incognito).keeps_awake(&url)
    }

    pub fn commands(&self, url: String, incognito: bool) -> Vec<AddonCommand> {
        self.registry(incognito)
            .commands(&url)
            .into_iter()
            .map(|(addon, command, title, _)| AddonCommand { addon, command, title })
            .collect()
    }

    pub fn command_script(&self, addon: String, command: String, incognito: bool) -> Option<String> {
        self.registry(incognito).command_script(&addon, &command)
    }

    /// Message d'une page. Bloquant (`titan.fetch`) : hors du fil principal.
    pub fn handle(&self, url: String, message: String, incognito: bool) -> AddonAction {
        let Some(body) = message.strip_prefix(MESSAGE_PREFIX) else { return AddonAction::Nothing };
        match self.registry(incognito).handle(&url, body, &self.storage) {
            Action::Reply(script) => AddonAction::Run { script },
            Action::Fetch(request) => AddonAction::Run { script: request.run() },
            Action::SaveSetting { addon, key, value } => AddonAction::SaveSetting { addon, key, value: value.to_string() },
            Action::OpenTab(url) => AddonAction::OpenTab { url },
            Action::Toast(text) => AddonAction::Toast { text },
            Action::Status { .. } | Action::Live { .. } => AddonAction::Nothing,
            // yt-dlp et ffmpeg ne peuvent pas être lancés par une application Android.
            Action::Media { reply, .. } => AddonAction::Run { script: reply.script(Err("téléchargement de vidéos indisponible sur Android".into())) },
            Action::Ignore => AddonAction::Nothing,
        }
    }

    /// Lit le catalogue (vide : celui de TitanFox, sur GitHub) et, si
    /// `update`, met à jour les addons qui en viennent. Renvoie ceux qui ont
    /// changé. Bloquant. `titanfox` : version de l'application.
    pub fn read_catalogue(&self, url: String, titanfox: String, update: bool) -> Result<Vec<String>, CoreError> {
        let url = if url.trim().is_empty() { addons::catalogue::DEFAULT_URL.to_owned() } else { url };
        let mut catalogue = Catalogue::fetch(&url)?;
        // L'interface Android installe ensuite par identifiant seul.
        catalogue.addons = catalogue.available(&[], PLATFORM, &titanfox).into_iter().cloned().collect();
        let catalogue = Arc::new(catalogue);
        *self.catalogue.write().unwrap_or_else(|p| p.into_inner()) = Some(catalogue.clone());
        if !update {
            return Ok(Vec::new());
        }
        let installed = self.read(|loaded| loaded.list.clone());
        let mut done = Vec::new();
        for result in catalogue.update_all(&installed, &self.data, PLATFORM, &titanfox) {
            match result {
                Ok(addon) => done.push(format!("{} {}", addon.manifest.name, addon.manifest.version)),
                Err(error) => log::warn!("catalogue des addons : {error:#}"),
            }
        }
        if !done.is_empty() {
            self.reload();
        }
        Ok(done)
    }

    /// Addons du catalogue à installer, et mises à jour en attente (JSON) ;
    /// `null` si le catalogue n'a pas été lu.
    pub fn catalogue(&self, titanfox: String) -> String {
        let catalogue = self.catalogue.read().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(catalogue) = catalogue else { return "null".into() };
        self.read(|loaded| {
            json!({
                "available": catalogue.available(&loaded.list, PLATFORM, &titanfox),
                "updates": catalogue.updates(&loaded.list, PLATFORM, &titanfox),
            })
            .to_string()
        })
    }

    /// Installe (ou met à jour) l'addon `id` du catalogue. Bloquant.
    pub fn install_from_catalogue(&self, id: String) -> Result<String, CoreError> {
        let catalogue = self.catalogue.read().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(catalogue) = catalogue else { return Err(anyhow::anyhow!("catalogue pas encore lu").into()) };
        let Some(entry) = catalogue.addons.iter().find(|entry| entry.id == id) else {
            return Err(anyhow::anyhow!("addon absent du catalogue").into());
        };
        let addon = catalogue.install(entry, &self.data)?;
        self.reload();
        Ok(format!("{} {}", addon.manifest.name, addon.manifest.version))
    }

    /// Installe l'archive .zip `path` et renvoie le nom de l'addon.
    pub fn install(&self, path: String) -> Result<String, CoreError> {
        let addon = addons::install(&self.data, Path::new(&path))?;
        self.reload();
        Ok(format!("{} {}", addon.manifest.name, addon.manifest.version))
    }

    /// Prépare l'installation d'un script utilisateur déjà lu. Bloquant : ses
    /// bibliothèques sont téléchargées. Rien n'est installé.
    pub fn prepare_script(&self, code: String, source: String) -> Result<Arc<UserScriptDraft>, CoreError> {
        let draft = userscript::prepare(&code, &source)?;
        Ok(Arc::new(UserScriptDraft { replaces: draft.replaces(&self.data), draft }))
    }

    /// Même chose depuis son adresse ; `None` : c'est une page web (GitHub
    /// montre le code d'un script à une adresse qui finit pareil). Bloquant.
    pub fn download_script(&self, url: String) -> Result<Option<Arc<UserScriptDraft>>, CoreError> {
        let code = userscript::download(&url)?;
        if userscript::is_script(&code) { self.prepare_script(code, url).map(Some) } else { Ok(None) }
    }

    /// Installe un script que l'utilisateur vient d'accepter.
    pub fn install_script(&self, script: Arc<UserScriptDraft>) -> Result<String, CoreError> {
        let addon = script.draft.install(&self.data)?;
        self.reload();
        Ok(format!("{} {}", addon.manifest.name, addon.manifest.version))
    }

    pub fn remove(&self, id: String) -> Result<(), CoreError> {
        let addon = self.read(|loaded| loaded.list.iter().find(|addon| addon.id() == id).cloned());
        if let Some(addon) = addon {
            addons::remove(&self.data, &addon)?;
            self.storage.clear(&id);
            self.reload();
        }
        Ok(())
    }
}
