//! Bloqueur intégré au moteur : TitanFox écrit une extension
//! `declarativeNetRequest` (voir `titanfox_pages::dnr`), l'installe dans le
//! profil WebView2 et lui confie le blocage des ressources des pages.
//!
//! Sans elle, WebView2 envoie chaque requête de chaque onglet au thread
//! unique de ce processus et attend la réponse de `Shared::on_request` : une
//! page lourde (des centaines de ressources) fait attendre les requêtes des
//! autres onglets, et même les changements d'onglet. Avec elle, Chromium
//! décide seul, dans son processus réseau ; ce processus ne voit plus que les
//! pages elles-mêmes (sites bloqués par « Bloquer ce site », en-têtes).
//!
//! Étapes, reprises par [`Engine::native_advance`] à chaque nouvelle :
//! 1. profil WebView2 connu (premier onglet) et extensions du profil lues ;
//! 2. réglages reçus du shell (bloqueur, sites autorisés, confidentialité) ;
//! 3. extension installée et à jour, sinon installation (TitanFox filtre
//!    lui-même le temps qu'elle se fasse) ;
//! 4. règles dynamiques à jour (sites autorisés, protections, listes actives
//!    ou non), sinon page invisible de l'extension qui les applique ;
//! 5. Chromium filtre seul : les onglets ne passent plus par TitanFox que
//!    pour leurs pages (et l'onglet que regarde l'inspecteur réseau).
//!
//! Le moindre échec rend la main au bloqueur de TitanFox, et retire
//! l'extension du profil, jusqu'au redémarrage du moteur.
//!
//! Compteur du bouclier : Chromium ne dit pas à l'application hôte ce qu'il
//! bloque. Le script de l'extension écoute `onRuleMatchedDebug` (permis aux
//! extensions décompressées) et le signale, par lots, au script de contenu de
//! l'onglet, qui le transmet à la page puis à TitanFox (`__tf_blocked:`).
//! Si WebView2 ne fournit pas ces événements ou l'onglet d'une requête, le
//! compteur ne voit plus que les pages et fenêtres refusées par TitanFox.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use titanfox_pages::dnr;
use webview2_com::BrowserExtensionEnableCompletedHandler;

use super::*;

/// Délai maximal de la page qui applique les règles dynamiques.
const SYNC_TIMEOUT: Duration = Duration::from_secs(15);
/// Règles dynamiques déjà à jour : réappliquées par précaution, mais après
/// le démarrage (cela ouvre une WebView de plus).
const VERIFY_DELAY: Duration = Duration::from_secs(20);
/// Installation repoussée (une page charge) : nouvel essai après ce délai.
const RETRY_DELAY: Duration = Duration::from_millis(500);
/// Délai laissé à une page pour répondre après une installation.
const RESCUE_DELAY: Duration = Duration::from_secs(4);
/// Une ancienne version de l'extension est supprimée passé ce délai : une
/// autre fenêtre du même profil peut encore être en train de l'installer.
const OLD_VERSION_AGE: Duration = Duration::from_secs(3600);

/// Nouvelles du bloqueur intégré, postées dans la boucle d'événements.
pub(crate) enum NativeEvent {
    /// Extension écrite par le thread du bloqueur (dossier, empreinte).
    Written { generation: u64, result: Result<(PathBuf, String), String>, stats: dnr::Stats },
    /// Extensions du profil lues : la nôtre y est-elle ?
    Profile { present: bool },
    /// Fin de l'installation de la version `hash`.
    Installed { hash: String, result: Result<(), String> },
    /// L'installation attendait un moment de calme : nouvel essai.
    Retry,
    /// Peu après une installation : des pages demandées avant `moment` sont-elles perdues ?
    Rescue { moment: Instant },
    /// Démarrage passé : les règles dynamiques peuvent être réappliquées.
    Verify,
    /// Fin de la synchronisation des règles dynamiques numéro `serial`.
    Synced { serial: u64, result: Result<(), String> },
}

/// Ce que contient le profil WebView2, enregistré à côté des versions de
/// l'extension (un fichier par dossier de données WebView2).
#[derive(Default, Deserialize, Serialize)]
struct Stamp {
    /// Empreinte de la version installée.
    installe: Option<String>,
    /// Empreinte des réglages dynamiques appliqués.
    synchronise: Option<String>,
}

/// Page invisible de l'extension qui applique les règles dynamiques.
struct SyncView {
    _view: WebView,
    serial: u64,
    hash: String,
}

pub(super) struct NativeBlocker {
    /// Réglage « intégré au moteur », hors fenêtre privée (WebView2 ne
    /// charge pas d'extension en navigation InPrivate).
    pub(super) wanted: bool,
    /// Dossier des versions de l'extension.
    base: PathBuf,
    stamp_path: Option<PathBuf>,
    stamp: Stamp,
    profile: Option<ICoreWebView2Profile7>,
    /// L'extension est-elle dans le profil (`None` : pas encore lu) ?
    present: Option<bool>,
    /// Version écrite d'après les listes actuelles (dossier, empreinte).
    written: Option<(PathBuf, String)>,
    /// Génération du bloqueur (`Blocker::configure`) des listes attendues.
    generation: u64,
    installing: bool,
    sync: Option<SyncView>,
    serial: u64,
    /// Règles dynamiques appliquées depuis le démarrage du moteur.
    synced_this_run: bool,
    /// Vérification programmée, puis due (voir [`VERIFY_DELAY`]).
    verify_scheduled: bool,
    verify_due: bool,
    /// Un nouvel essai d'installation est programmé.
    retry_scheduled: bool,
    /// Réglages reçus du shell : bloqueur actif, sites autorisés, protections.
    adblock: Option<bool>,
    exceptions: Option<Vec<String>>,
    privacy_known: bool,
    /// Onglet que regarde l'inspecteur réseau : toutes ses requêtes passent par TitanFox.
    capture: Option<TabId>,
    /// Rechargements en attente des nouvelles règles.
    deferred_reloads: Vec<TabId>,
    failed: bool,
}

impl NativeBlocker {
    pub(super) fn new(config: &Config) -> Self {
        Self {
            // Fenêtre privée : seulement avec un dossier jetable (pas en InPrivate,
            // où WebView2 ne charge pas d'extension).
            wanted: config.adblock_native && !(config.private && config.webview_folder.is_none()),
            base: config.profile_dir.join("bloqueur-integre"),
            stamp_path: None,
            stamp: Stamp::default(),
            profile: None,
            present: None,
            written: None,
            generation: 0,
            installing: false,
            sync: None,
            serial: 0,
            synced_this_run: false,
            verify_scheduled: false,
            verify_due: false,
            retry_scheduled: false,
            adblock: None,
            exceptions: None,
            privacy_known: false,
            capture: None,
            deferred_reloads: Vec::new(),
            failed: false,
        }
    }

    /// Dossier où écrire l'extension, si le bloqueur intégré est voulu.
    pub(super) fn base_for_lists(&self) -> Option<PathBuf> {
        (self.wanted && !self.failed).then(|| self.base.clone())
    }

    /// Nouvelle configuration du bloqueur (message `SetAdblock`).
    pub(super) fn set_adblock(&mut self, enabled: bool, generation: u64) {
        self.adblock = Some(enabled);
        self.generation = generation;
        self.written = None;
    }

    pub(super) fn set_exceptions(&mut self, hosts: &[String]) {
        self.exceptions = Some(hosts.to_vec());
    }

    pub(super) fn privacy_changed(&mut self) {
        self.privacy_known = true;
    }

    fn save_stamp(&self) {
        let Some(path) = &self.stamp_path else { return };
        let written = fs::create_dir_all(&self.base)
            .and_then(|()| fs::write(path, serde_json::to_string(&self.stamp).unwrap_or_default()));
        if let Err(error) = written {
            eprintln!("titanfox-webview : état du bloqueur intégré non enregistré : {error}");
        }
    }
}

/// Convertit les listes chargées en extension (thread du bloqueur). Les
/// filtres de l'utilisateur, derniers de `texts`, passent en premier : ils
/// sont gardés si les règles dépassent la limite de Chromium.
pub(super) fn prepare(base: &std::path::Path, generation: u64, texts: &[&str]) -> NativeEvent {
    let (user, lists) = texts.split_last().map_or((None, texts), |(user, lists)| (Some(*user), lists));
    let ordered: Vec<&str> = user.into_iter().chain(lists.iter().copied()).collect();
    match dnr::convert_and_write(base, &build_id(), &ordered) {
        Ok((folder, hash, stats)) => NativeEvent::Written { generation, result: Ok((folder, hash)), stats },
        Err(error) => NativeEvent::Written { generation, result: Err(error.to_string()), stats: dnr::Stats::default() },
    }
}

/// Identifie ce programme (taille et date) : une nouvelle version de TitanFox
/// peut convertir autrement les mêmes listes.
fn build_id() -> String {
    let metadata = std::env::current_exe().and_then(fs::metadata);
    let modified = metadata.as_ref().ok().and_then(|meta| meta.modified().ok());
    let seconds = modified.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |age| age.as_secs());
    format!("{}-{seconds}", metadata.map_or(0, |meta| meta.len()))
}

/// Filtre des requêtes que WebView2 soumet à `Shared::on_request` :
/// `ALL` (bloqueur de TitanFox) ou `DOCUMENT` (pages et cadres seulement,
/// bloqueur intégré). Seules les requêtes des documents sont visées, pas
/// celles des Service Workers (blocage connu de WebView2 au démarrage).
pub(super) fn add_request_filter(core: &ICoreWebView2, context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> windows::core::Result<()> {
    let filter = HSTRING::from("*");
    // SAFETY: appels COM sur une WebView vivante.
    unsafe {
        match core.cast::<ICoreWebView2_22>() {
            Ok(core22) => core22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                &filter,
                context,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
            ),
            Err(_) => core.AddWebResourceRequestedFilter(&filter, context),
        }
    }
}

pub(super) fn remove_request_filter(core: &ICoreWebView2, context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) {
    let filter = HSTRING::from("*");
    // SAFETY: idem.
    let _ = unsafe {
        match core.cast::<ICoreWebView2_22>() {
            Ok(core22) => core22.RemoveWebResourceRequestedFilterWithRequestSourceKinds(
                &filter,
                context,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
            ),
            Err(_) => core.RemoveWebResourceRequestedFilter(&filter, context),
        }
    };
}

/// Contexte de filtre d'une nouvelle WebView.
pub(super) fn filter_context(fast: bool) -> COREWEBVIEW2_WEB_RESOURCE_CONTEXT {
    if fast { COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT } else { COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL }
}

/// Passe une WebView d'un mode de filtrage à l'autre. L'onglet inspecté
/// garde le filtre `ALL` dans les deux modes.
fn switch_filters(core: &ICoreWebView2, fast: bool, captured: bool) {
    if fast {
        let _ = add_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT);
        if !captured {
            remove_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
    } else {
        if !captured {
            let _ = add_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
        remove_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT);
    }
}

/// Identifiant et état d'une extension du profil.
fn extension_state(extension: &ICoreWebView2BrowserExtension) -> (String, bool) {
    let mut id = PWSTR::null();
    let mut enabled = BOOL::default();
    // SAFETY: appels COM sur une extension vivante ; `take_pwstr` libère la chaîne.
    unsafe {
        let _ = extension.Id(&mut id);
        let _ = extension.IsEnabled(&mut enabled);
        (take_pwstr(id), enabled.as_bool())
    }
}

/// Réactive une extension de l'utilisateur désactivée par [`Engine::native_start`].
pub(super) fn enable_if_disabled(extension: &ICoreWebView2BrowserExtension) {
    if !extension_state(extension).1 {
        set_extension_enabled(extension, true);
    }
}

fn set_extension_enabled(extension: &ICoreWebView2BrowserExtension, enabled: bool) {
    // SAFETY: appel COM sur une extension vivante.
    let _ = unsafe { extension.Enable(enabled, &BrowserExtensionEnableCompletedHandler::create(Box::new(|_| Ok(())))) };
}

/// Retire l'extension du bloqueur intégré du profil.
fn remove_extension(profile: &ICoreWebView2Profile7) {
    // SAFETY: appels COM sur un profil vivant, rappel sur ce thread.
    let _ = unsafe {
        profile.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(|result, list| {
            let (Ok(()), Some(list)) = (result, list) else { return Ok(()) };
            let mut count = 0u32;
            list.Count(&mut count)?;
            for index in 0..count {
                if let Ok(extension) = list.GetValueAtIndex(index)
                    && extension_state(&extension).0 == dnr::EXTENSION_ID
                {
                    let _ = extension.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(()))));
                }
            }
            Ok(())
        })))
    };
}

impl Shared {
    /// Requêtes bloquées par l'extension, signalées par la page de l'onglet
    /// (noms d'hôte séparés par des espaces).
    pub(super) fn count_native_blocked(&self, id: TabId, hosts: &str) {
        if !self.native_wanted {
            return;
        }
        for host in hosts.split(' ').filter(|host| !host.is_empty()).take(500) {
            let count = {
                let mut blocked = self.blocked.borrow_mut();
                let count = blocked.entry(id).or_default();
                *count += 1;
                *count
            };
            self.send(&EngineMsg::BlockedCount { id, count, host: Some(host.to_owned()) });
        }
    }
}

impl Engine {
    /// Premier onglet : lit les extensions du profil WebView2. Notre
    /// extension y est gardée (et réactivée) si le bloqueur intégré est
    /// voulu, retirée sinon. La prise en charge des extensions est active
    /// pour tous les moteurs d'un profil (WebView2 refuse deux options
    /// différentes sur un même dossier) : si l'utilisateur a coupé les
    /// siennes, elles sont désactivées ici.
    pub(super) fn native_start(&mut self, core: &ICoreWebView2) {
        if self.shared.incognito || self.native.profile.is_some() {
            return;
        }
        let wanted = self.native.wanted;
        let stamp_path = self.native.base.join(format!("etat-{}.json", self.webview_folder()));
        if wanted {
            self.native.stamp =
                fs::read_to_string(&stamp_path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        } else {
            let _ = fs::remove_file(&stamp_path);
        }
        self.native.stamp_path = Some(stamp_path);
        // SAFETY: appels COM sur une WebView vivante.
        let profile = unsafe {
            core.cast::<ICoreWebView2_13>().and_then(|core| core.Profile()).and_then(|profile| profile.cast::<ICoreWebView2Profile7>())
        };
        let Ok(profile) = profile else {
            if wanted {
                self.native_fail("ce WebView2 ne prend pas en charge les extensions");
            }
            return;
        };
        let proxy = self.proxy.clone();
        let user_extensions = self.config.extensions;
        // SAFETY: rappel appelé sur ce thread, objets COM vivants pendant le rappel.
        let started = unsafe {
            profile.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
                let mut present = false;
                if let (Ok(()), Some(list)) = (result, list) {
                    let mut count = 0u32;
                    let _ = list.Count(&mut count);
                    for index in 0..count {
                        let Ok(extension) = list.GetValueAtIndex(index) else { continue };
                        let (id, enabled) = extension_state(&extension);
                        if id == dnr::EXTENSION_ID {
                            if wanted {
                                present = true;
                                if !enabled {
                                    set_extension_enabled(&extension, true);
                                }
                            } else {
                                let _ = extension.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(()))));
                            }
                        } else if !user_extensions && enabled {
                            set_extension_enabled(&extension, false);
                        }
                    }
                }
                let _ = proxy.send_event(UserEvent::Native(NativeEvent::Profile { present }));
                Ok(())
            })))
        };
        if started.is_err() {
            if wanted {
                self.native_fail("extensions du profil illisibles");
            }
            return;
        }
        self.native.profile = Some(profile);
    }

    pub(super) fn on_native_event(&mut self, event: NativeEvent) {
        // Abandonné : TitanFox filtre seul jusqu'au redémarrage du moteur.
        if self.native.failed {
            return;
        }
        match event {
            NativeEvent::Written { generation, result, stats } => {
                if generation != self.native.generation || self.native.adblock != Some(true) {
                    return;
                }
                match result {
                    Ok(written) => {
                        eprintln!(
                            "titanfox-webview : bloqueur intégré : {} règles converties, {} laissées à TitanFox \
                             (pages, fenêtres), {} non prises en charge, {} au-delà de la limite de Chromium.",
                            stats.converted, stats.host_only, stats.unsupported, stats.truncated
                        );
                        self.native.written = Some(written);
                    },
                    Err(error) => return self.native_fail(&format!("extension non écrite : {error}")),
                }
            },
            NativeEvent::Verify => self.native.verify_due = true,
            NativeEvent::Retry => self.native.retry_scheduled = false,
            NativeEvent::Rescue { moment } => return self.rescue_stuck_pages(moment),
            NativeEvent::Profile { present } => self.native.present = Some(present),
            NativeEvent::Installed { hash, result } => {
                self.native.installing = false;
                self.native_later(RESCUE_DELAY, NativeEvent::Rescue { moment: Instant::now() });
                if let Err(error) = result {
                    return self.native_fail(&format!("installation : {error}"));
                }
                self.native.present = Some(true);
                self.native.stamp.installe = Some(hash.clone());
                // Une nouvelle installation repart des règles du manifeste.
                self.native.stamp.synchronise = None;
                self.native.save_stamp();
                dnr::remove_old_versions(&self.native.base, &hash, OLD_VERSION_AGE);
            },
            NativeEvent::Synced { serial, result } => {
                if self.native.sync.as_ref().is_none_or(|sync| sync.serial != serial) {
                    return;
                }
                let Some(sync) = self.native.sync.take() else { return };
                if let Err(error) = result {
                    return self.native_fail(&format!("règles dynamiques : {error}"));
                }
                self.native.stamp.synchronise = Some(sync.hash);
                self.native.synced_this_run = true;
                self.native.save_stamp();
            },
        }
        self.native_advance();
    }

    /// Réglage reçu du shell ou nouvelle étape franchie : passe à la suivante.
    pub(super) fn native_advance(&mut self) {
        if !self.native_step() {
            self.run_deferred_reloads();
        }
    }

    /// Lance l'étape suivante ; `true` si une étape est en cours.
    fn native_step(&mut self) -> bool {
        let native = &self.native;
        if !native.wanted || native.failed {
            return false;
        }
        if native.installing || native.sync.is_some() {
            return true;
        }
        let (Some(profile), Some(present), Some(adblock), Some(exceptions)) =
            (native.profile.clone(), native.present, native.adblock, native.exceptions.clone())
        else {
            return false;
        };
        if !native.privacy_known {
            return false;
        }
        // Installation : absente, jamais faite par TitanFox, dossier disparu,
        // ou listes changées.
        let installed = native.stamp.installe.as_ref().filter(|hash| native.base.join(hash).join("manifest.json").is_file());
        let outdated = match (&native.written, installed) {
            (Some((_, hash)), Some(installed)) => adblock && hash != installed,
            // Bloqueur réactivé : la version sans liste ne bloquerait rien ;
            // TitanFox filtre en attendant la conversion des listes.
            (None, Some(installed)) if adblock && *installed == dnr::empty_extension_fingerprint() => {
                self.set_native_fast(false);
                return false;
            },
            _ => false,
        };
        if !present || installed.is_none() || outdated {
            let written = match native.written.clone() {
                Some(written) => written,
                // Bloqueur coupé : l'extension ne porte que les protections.
                None if !adblock => match dnr::write_extension(&native.base, &dnr::Conversion::default()) {
                    Ok(written) => written,
                    Err(error) => {
                        self.native_fail(&format!("extension non écrite : {error}"));
                        return false;
                    },
                },
                // Les listes sont en cours de conversion.
                None => return false,
            };
            // Une page en chargement serait perdue : TitanFox filtre lui-même
            // en attendant.
            if !self.shared.loads.borrow().quiet(Instant::now()) {
                if !std::mem::replace(&mut self.native.retry_scheduled, true) {
                    self.native_later(RETRY_DELAY, NativeEvent::Retry);
                }
                return false;
            }
            self.native_install(&profile, written);
            return self.native.installing;
        }
        // Règles dynamiques.
        let rules = dnr::dynamic_rules(&exceptions, &self.shared.privacy.borrow());
        let payload = dnr::payload(&rules, adblock);
        let hash = dnr::fingerprint([payload.as_bytes()]);
        let up_to_date = self.native.stamp.synchronise.as_deref() == Some(hash.as_str());
        if up_to_date {
            // Tout est à jour : Chromium filtre seul. Il garde les règles
            // dynamiques d'une session à l'autre ; elles sont tout de même
            // réappliquées une fois par démarrage, par prudence.
            self.set_native_fast(true);
            if !self.native.synced_this_run && !self.native.verify_scheduled {
                self.native.verify_scheduled = true;
                self.native_later(VERIFY_DELAY, NativeEvent::Verify);
            }
        }
        if !up_to_date || (self.native.verify_due && !self.native.synced_this_run) {
            self.native_sync(&payload, hash);
            return self.native.sync.is_some();
        }
        false
    }

    /// Poste `event` dans la boucle d'événements après `delay`.
    fn native_later(&self, delay: Duration, event: NativeEvent) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let _ = proxy.send_event(UserEvent::Native(event));
        });
    }

    /// Filet de sécurité : une page demandée juste avant ou pendant
    /// l'installation de l'extension, et toujours sans réponse, est redemandée.
    fn rescue_stuck_pages(&self, moment: Instant) {
        let stuck = self.shared.loads.borrow().stuck(moment);
        for (page, url) in stuck {
            let core = match page {
                Page::Tab(id) => self.tabs.get(&id).map(|tab| &tab.core),
                Page::Panel(id) => self.side_panels.get(&id).map(|panel| &panel.core),
            };
            if let Some(core) = core {
                eprintln!("titanfox-webview : page sans réponse après l'installation du bloqueur, redemandée");
                // SAFETY: appel COM sur une WebView vivante.
                let _ = unsafe { core.Navigate(&HSTRING::from(url.as_str())) };
            }
        }
    }

    fn native_install(&mut self, profile: &ICoreWebView2Profile7, (folder, hash): (PathBuf, String)) {
        self.native.installing = true;
        // Pendant l'installation, TitanFox filtre lui-même.
        self.set_native_fast(false);
        let proxy = self.proxy.clone();
        let installed = hash.clone();
        // SAFETY: appel COM sur un profil vivant, rappel sur ce thread.
        let started = unsafe {
            profile.AddBrowserExtension(
                &HSTRING::from(folder.as_os_str()),
                &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, extension| {
                    let result = match (result, extension) {
                        (Ok(()), Some(extension)) => {
                            let (id, enabled) = extension_state(&extension);
                            if id != dnr::EXTENSION_ID {
                                Err(format!("identifiant inattendu {id}"))
                            } else {
                                if !enabled {
                                    set_extension_enabled(&extension, true);
                                }
                                Ok(())
                            }
                        },
                        (Ok(()), None) => Err("aucune extension installée".to_owned()),
                        (Err(error), _) => Err(error.message()),
                    };
                    let _ = proxy.send_event(UserEvent::Native(NativeEvent::Installed { hash: installed.clone(), result }));
                    Ok(())
                })),
            )
        };
        if let Err(error) = started {
            self.native.installing = false;
            self.native_fail(&format!("installation : {}", error.message()));
        }
    }

    /// Ouvre, invisible, la page de l'extension qui applique les règles
    /// dynamiques ; elle annonce le résultat dans son titre.
    fn native_sync(&mut self, payload: &str, hash: String) {
        if let Err(error) = self.ensure_context() {
            return self.native_fail(&error);
        }
        self.native.serial += 1;
        let serial = self.native.serial;
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        let proxy = self.proxy.clone();
        let title_proxy = self.proxy.clone();
        let Some(context) = self.context.as_mut() else { return self.native_fail("contexte WebView2 absent") };
        let built = WebViewBuilder::new_with_web_context(context)
            .with_url(dnr::sync_url(payload))
            .with_bounds(wry::Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: PhysicalSize::new(1, 1).into(),
            })
            .with_visible(false)
            .with_focused(false)
            .with_browser_extensions_enabled(true)
            .with_additional_browser_args(args)
            .with_document_title_changed_handler(move |title| {
                let result = if title == dnr::SYNC_OK {
                    Ok(())
                } else if let Some(error) = title.strip_prefix(dnr::SYNC_ERROR_PREFIX) {
                    Err(error.to_owned())
                } else {
                    return;
                };
                let _ = title_proxy.send_event(UserEvent::Native(NativeEvent::Synced { serial, result }));
            })
            .build_as_child(&*self.window);
        match built {
            Ok(view) => {
                self.native.sync = Some(SyncView { _view: view, serial, hash });
                std::thread::spawn(move || {
                    std::thread::sleep(SYNC_TIMEOUT);
                    let result = Err("délai dépassé".to_owned());
                    let _ = proxy.send_event(UserEvent::Native(NativeEvent::Synced { serial, result }));
                });
            },
            Err(error) => self.native_fail(&format!("page de synchronisation : {error}")),
        }
    }

    /// Rend la main au bloqueur de TitanFox jusqu'au redémarrage du moteur.
    fn native_fail(&mut self, reason: &str) {
        eprintln!("titanfox-webview : bloqueur intégré au moteur indisponible ({reason}) : TitanFox filtre lui-même.");
        self.native.failed = true;
        self.native.installing = false;
        self.native.sync = None;
        self.set_native_fast(false);
        self.run_deferred_reloads();
        // Retirée, l'extension ne contredit plus les décisions de TitanFox
        // (sites autorisés, notamment).
        if let Some(path) = &self.native.stamp_path {
            let _ = fs::remove_file(path);
        }
        self.native.stamp = Stamp::default();
        if let Some(profile) = &self.native.profile {
            remove_extension(profile);
        }
    }

    /// Change le filtre des requêtes de toutes les WebView.
    fn set_native_fast(&mut self, fast: bool) {
        if self.shared.native_fast.get() == fast {
            return;
        }
        self.shared.native_fast.set(fast);
        chrono(if fast { "bloqueur intégré actif" } else { "bloqueur intégré en attente" });
        let capture = self.native.capture;
        for (id, tab) in &self.tabs {
            switch_filters(&tab.core, fast, capture == Some(*id));
        }
        for panel in self.side_panels.values() {
            switch_filters(&panel.core, fast, false);
        }
    }

    /// L'inspecteur réseau regarde un autre onglet (ou plus aucun) : avec le
    /// bloqueur intégré, seul cet onglet soumet toutes ses requêtes à TitanFox.
    pub(super) fn native_capture_changed(&mut self, id: Option<TabId>) {
        let old = std::mem::replace(&mut self.native.capture, id);
        if old == id || !self.shared.native_fast.get() {
            return;
        }
        if let Some(tab) = old.and_then(|old| self.tabs.get(&old)) {
            remove_request_filter(&tab.core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
        if let Some(tab) = id.and_then(|id| self.tabs.get(&id)) {
            let _ = add_request_filter(&tab.core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
        }
    }

    /// Rechargement demandé pendant que l'extension reçoit de nouvelles
    /// règles (site autorisé ou plus) : la page attend qu'elles s'appliquent.
    pub(super) fn native_defers_reload(&mut self, id: TabId) -> bool {
        if self.native.sync.is_none() && !self.native.installing {
            return false;
        }
        if !self.native.deferred_reloads.contains(&id) {
            self.native.deferred_reloads.push(id);
        }
        true
    }

    fn run_deferred_reloads(&mut self) {
        for id in std::mem::take(&mut self.native.deferred_reloads) {
            if let Some(tab) = self.tabs.get(&id) {
                // SAFETY: appel COM sur une WebView vivante.
                let _ = unsafe { tab.core.Reload() };
            }
        }
    }
}
