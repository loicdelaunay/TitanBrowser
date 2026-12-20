//! Bloqueur intégré à WebKit : les listes de filtres, converties en listes
//! de règles de blocage de contenu (`titanfox_pages::content_rules`), sont
//! compilées par WebKit et ajoutées à chaque page. WebKit bloque alors seul
//! les ressources, dans les processus des pages, sans demander à TitanFox.
//!
//! Étapes :
//! 1. `SetAdblock` : un thread lit les listes (cache de la base de TitanFox,
//!    téléchargement si besoin, comme le moteur WebView2), construit le
//!    bloqueur de TitanFox (pages et fenêtres) et convertit les listes ;
//! 2. chaque liste, et celle des protections (`SetPrivacy` : scripts tiers,
//!    éléments masqués), est cherchée dans le magasin de WebKit (déjà
//!    compilée à un lancement précédent : son identifiant découle de son
//!    contenu), sinon compilée (quelques secondes, hors du fil principal) ;
//! 3. une fois toutes prêtes, elles remplacent les précédentes dans chaque
//!    page ; les rechargements demandés entre-temps partent alors (« Bloquer
//!    ce site » : la page se recharge avec le nouveau bloqueur).
//!
//! Sites autorisés (`SetAdblockExceptions`) : leurs pages n'ont aucune liste
//! de TitanFox (rien n'y est bloqué ni masqué). Les listes sont retirées ou
//! remises à chaque navigation de la page principale, avant qu'elle ne
//! charge quoi que ce soit (décision de navigation, redirections), ce qui
//! évite de recompiler les listes à chaque site autorisé.
//!
//! Les listes compilées sont partagées par les fenêtres du processus ; celles
//! qu'aucune n'utilise plus sont retirées du magasin.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSError, NSString};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore, WKUserContentController};
use rusqlite::{Connection, OptionalExtension, params};
use titanfox_ipc::{EngineMsg, TabId};
use titanfox_pages::blocker::{self, Engine, ListStore};
use titanfox_pages::content_rules::{self, Encoded};
use wry::WebViewExtMacOS;

use super::{ENGINES, Shared, State, after, later, page_url, run};

/// Attente maximale d'un rechargement de page pendant la mise à jour du bloqueur.
const RELOAD_DELAY: Duration = Duration::from_secs(5);

/// Liste de règles compilée, avec son identifiant.
pub(super) type RuleList = (String, Retained<WKContentRuleList>);

/// Listes de règles d'un moteur.
#[derive(Default)]
pub(super) struct Rules {
    /// Listes du bloqueur converties ; `None` : bloqueur coupé (ou listes
    /// pas encore lues).
    encoded: Option<Arc<Encoded>>,
    /// Liste des protections (scripts tiers, éléments masqués) : identifiant et JSON.
    privacy: Option<(String, String)>,
    /// Génération du bloqueur dont les listes sont en cours de lecture.
    loading: Option<u64>,
    /// Numéro de la dernière configuration demandée.
    serial: u64,
    /// Listes voulues par cette configuration (numéro, identifiants), en
    /// attente de compilation.
    wanted: Option<(u64, Vec<String>)>,
    /// Numéro de la configuration installée dans les pages.
    installed_serial: u64,
    /// Rechargements de pages en attente des nouvelles règles.
    deferred_reloads: Vec<TabId>,
}

impl Shared {
    /// Nouvelle page : ses listes de règles, retirées ensuite si elle
    /// s'ouvre sur un site autorisé.
    pub(super) fn attach_rules(&self, id: TabId, controller: Retained<WKUserContentController>) {
        for (_, list) in self.rule_lists.borrow().iter() {
            // SAFETY: contrôleur de la page, sur le fil principal.
            unsafe { controller.addContentRuleList(list) };
        }
        self.controllers.borrow_mut().insert(id, controller);
        self.unruled.borrow_mut().remove(&id);
    }

    pub(super) fn detach_rules(&self, id: TabId) {
        self.controllers.borrow_mut().remove(&id);
        self.unruled.borrow_mut().remove(&id);
    }

    /// Listes de la page selon le site qu'elle affiche (`url`) : aucune sur
    /// un site autorisé.
    pub(super) fn sync_rules(&self, id: TabId, url: &str) {
        let excepted = self.blocker.try_borrow().is_ok_and(|blocker| blocker.is_excepted(url));
        if excepted == self.unruled.borrow().contains(&id) {
            return;
        }
        let Some(controller) = self.controllers.borrow().get(&id).cloned() else { return };
        for (_, list) in self.rule_lists.borrow().iter() {
            // SAFETY: contrôleur de la page, sur le fil principal.
            unsafe {
                if excepted {
                    controller.removeContentRuleList(list);
                } else {
                    controller.addContentRuleList(list);
                }
            }
        }
        if excepted {
            self.unruled.borrow_mut().insert(id);
        } else {
            self.unruled.borrow_mut().remove(&id);
        }
    }

    /// Nouvelles listes à la place des précédentes, dans les pages qui en ont.
    fn replace_rules(&self, lists: Vec<RuleList>) {
        let old = self.rule_lists.replace(lists);
        let new = self.rule_lists.borrow();
        let unruled = self.unruled.borrow();
        for (id, controller) in self.controllers.borrow().iter() {
            if unruled.contains(id) {
                continue;
            }
            // SAFETY: contrôleur de la page, sur le fil principal.
            unsafe {
                for (name, list) in &old {
                    if !new.iter().any(|(kept, _)| kept == name) {
                        controller.removeContentRuleList(list);
                    }
                }
                for (name, list) in new.iter() {
                    if !old.iter().any(|(known, _)| known == name) {
                        controller.addContentRuleList(list);
                    }
                }
            }
        }
    }
}

/// Cache des listes de filtres dans la base de TitanFox (table
/// `filter_lists`, la même que pour les autres moteurs).
struct SqliteLists(Connection);

impl SqliteLists {
    fn open(path: &Path) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS filter_lists (
                 url TEXT PRIMARY KEY,
                 fetched_at INTEGER NOT NULL,
                 body TEXT NOT NULL
             )",
        )?;
        Ok(Self(connection))
    }
}

impl ListStore for SqliteLists {
    fn get(&self, url: &str) -> Option<(String, i64)> {
        self.0
            .query_row("SELECT body, fetched_at FROM filter_lists WHERE url = ?1", params![url], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .ok()
            .flatten()
    }

    fn put(&self, url: &str, body: &str, fetched_at: i64) -> Result<(), String> {
        self.0
            .execute(
                "INSERT INTO filter_lists (url, fetched_at, body) VALUES (?1, ?2, ?3)
                 ON CONFLICT(url) DO UPDATE SET fetched_at = excluded.fetched_at, body = excluded.body",
                params![url, fetched_at, body],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

impl State {
    /// Active ou coupe le bloqueur. Activé, les listes sont lues sur un
    /// thread ; les règles en place restent jusqu'à ce que les nouvelles
    /// soient prêtes.
    pub(super) fn set_adblock(&mut self, enabled: bool, lists: Vec<String>, user_filters: String) {
        let generation = self.shared.blocker.borrow_mut().configure(enabled);
        if !enabled {
            self.rules.loading = None;
            self.rules.encoded = None;
            self.emit(EngineMsg::AdblockStatus { enabled: false, rules: 0 });
            self.rebuild_rules();
            return;
        }
        self.rules.loading = Some(generation);
        let key = self.shared.key;
        let database = self.database.clone();
        blocker::spawn_loader_with_lists(
            move || {
                database.and_then(|path| {
                    SqliteLists::open(&path)
                        .inspect_err(|error| log::warn!("cache des listes du bloqueur indisponible : {error}"))
                        .ok()
                })
            },
            lists,
            user_filters,
            move |engine, rules, texts| {
                let started = Instant::now();
                let encoded = content_rules::convert(texts.iter().copied()).encode();
                log::info!(
                    "bloqueur WebKit : {} filtres réseau, {} convertis, {} laissés à TitanFox, {} non pris en charge, \
                     {} écartés ({} listes, {:?})",
                    encoded.stats.filters,
                    encoded.stats.converted,
                    encoded.stats.host_only,
                    encoded.stats.unsupported,
                    encoded.stats.truncated,
                    encoded.len(),
                    started.elapsed(),
                );
                later(key, move |state| state.filters_ready(generation, engine, rules, encoded));
            },
        );
    }

    /// Listes lues et converties (thread du bloqueur).
    fn filters_ready(&mut self, generation: u64, engine: Engine, rules: u32, encoded: Encoded) {
        if !self.shared.blocker.borrow_mut().install(engine, generation) {
            // Configuration dépassée entre-temps.
            return;
        }
        self.emit(EngineMsg::AdblockStatus { enabled: true, rules });
        if self.rules.loading == Some(generation) {
            self.rules.loading = None;
        }
        self.rules.encoded = Some(Arc::new(encoded));
        self.rebuild_rules();
    }

    /// Sites autorisés : chaque page suit tout de suite (sans recompiler).
    pub(super) fn set_adblock_exceptions(&mut self, hosts: Vec<String>) {
        self.shared.blocker.borrow_mut().set_exceptions(hosts);
        for (id, page) in &self.pages {
            self.shared.sync_rules(*id, &page_url(&page.view.webview()));
        }
    }

    /// Réglages de confidentialité changés : la liste des protections suit.
    pub(super) fn privacy_changed(&mut self) {
        let privacy = content_rules::privacy_list(&self.privacy);
        if privacy != self.rules.privacy {
            self.rules.privacy = privacy;
            self.rebuild_rules();
        }
    }

    /// Nouvelle configuration : listes cherchées ou compilées, puis installées.
    fn rebuild_rules(&mut self) {
        self.rules.serial += 1;
        let encoded = self.rules.encoded.clone();
        let lists: Vec<&(String, String)> =
            encoded.iter().flat_map(|encoded| encoded.lists()).chain(self.rules.privacy.as_ref()).collect();
        self.rules.wanted = Some((self.rules.serial, lists.iter().map(|(id, _)| id.clone()).collect()));
        request(&lists, self.shared.key);
        self.try_install_rules();
    }

    /// Installe les listes voulues dès qu'elles sont toutes compilées (ou
    /// refusées par WebKit : la page garde alors les autres).
    pub(super) fn try_install_rules(&mut self) {
        let Some((serial, ids)) = &self.rules.wanted else { return };
        let lists = STORE.with(|store| {
            let store = store.borrow();
            if !ids.iter().all(|id| store.compiled.contains_key(id) || store.failed.contains(id)) {
                return None;
            }
            Some(
                ids.iter()
                    .filter_map(|id| store.compiled.get(id).map(|list| (id.clone(), list.clone())))
                    .collect::<Vec<_>>(),
            )
        });
        let Some(lists) = lists else { return };
        self.rules.installed_serial = *serial;
        self.rules.wanted = None;
        self.shared.replace_rules(lists);
        if !self.rules_pending() {
            self.run_deferred_reloads();
        }
        prune(self);
    }

    /// Bloqueur en cours de mise à jour (listes en lecture, règles en compilation) ?
    pub(super) fn rules_pending(&self) -> bool {
        self.rules.loading.is_some() || self.rules.installed_serial != self.rules.serial
    }

    /// Rechargement remis à la fin de la mise à jour du bloqueur (au plus
    /// [`RELOAD_DELAY`]).
    pub(super) fn defer_reload(&mut self, id: TabId) {
        if self.rules.deferred_reloads.is_empty() {
            let key = self.shared.key;
            after(RELOAD_DELAY, move || run(key, |state| state.run_deferred_reloads()));
        }
        if !self.rules.deferred_reloads.contains(&id) {
            self.rules.deferred_reloads.push(id);
        }
    }

    fn run_deferred_reloads(&mut self) {
        for id in std::mem::take(&mut self.rules.deferred_reloads) {
            // SAFETY (fermeture) : WKWebView vivante, sur le fil principal.
            self.native(id, |webview| unsafe { drop(webview.reload()) });
        }
    }

    /// Listes utilisées ou attendues par ce moteur.
    fn rules_in_use(&self) -> Vec<String> {
        let installed = self.shared.rule_lists.borrow();
        installed
            .iter()
            .map(|(id, _)| id.clone())
            .chain(self.rules.wanted.iter().flat_map(|(_, ids)| ids.iter().cloned()))
            .collect()
    }
}

// --- Listes compilées, partagées par les fenêtres -----------------------------------

thread_local! {
    static STORE: std::cell::RefCell<Store> = std::cell::RefCell::new(Store::default());
}

#[derive(Default)]
struct Store {
    compiled: HashMap<String, Retained<WKContentRuleList>>,
    /// Listes refusées par WebKit (inutile de réessayer le même contenu).
    failed: HashSet<String>,
    /// Listes en cours de recherche ou de compilation : moteurs à prévenir.
    waiting: HashMap<String, Vec<u64>>,
}

/// Demande les listes `lists` (identifiant, JSON) pour le moteur `key`.
fn request(lists: &[&(String, String)], key: u64) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let mut missing = Vec::new();
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        for (id, json) in lists.iter().copied() {
            if store.compiled.contains_key(id) || store.failed.contains(id) {
                continue;
            }
            match store.waiting.get_mut(id) {
                Some(keys) => {
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                },
                None => {
                    store.waiting.insert(id.clone(), vec![key]);
                    missing.push((id.clone(), json.clone()));
                },
            }
        }
    });
    for (id, json) in missing {
        look_up(id, json, mtm);
    }
}

/// Liste déjà compilée à un lancement précédent ? Sinon, compilée.
fn look_up(id: String, json: String, mtm: MainThreadMarker) {
    // SAFETY: magasin par défaut de WebKit, sur le fil principal.
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
        resolve(id, None);
        return;
    };
    let name = NSString::from_str(&id);
    let pending = Cell::new(Some((id, json)));
    let done = RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
        let Some((id, json)) = pending.take() else { return };
        // SAFETY: liste passée par WebKit (ou nulle), retenue ici.
        match unsafe { Retained::retain(list) } {
            Some(list) => resolve(id, Some(list)),
            None => compile(id, json),
        }
    });
    // SAFETY: arguments valides ; le rappel arrive sur le fil principal.
    unsafe { store.lookUpContentRuleListForIdentifier_completionHandler(Some(&name), Some(&done)) };
}

fn compile(id: String, json: String) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: magasin par défaut de WebKit, sur le fil principal.
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
        resolve(id, None);
        return;
    };
    let name = NSString::from_str(&id);
    let source = NSString::from_str(&json);
    drop(json);
    let started = Instant::now();
    let pending = Cell::new(Some(id));
    let done = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        let Some(id) = pending.take() else { return };
        // SAFETY: liste ou erreur passées par WebKit, vivantes pendant le rappel.
        let list = unsafe { Retained::retain(list) };
        match &list {
            Some(_) => log::info!("bloqueur WebKit : liste {id} compilée en {:?}", started.elapsed()),
            None => {
                let reason = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
                log::warn!("bloqueur WebKit : liste {id} refusée : {}", reason.unwrap_or_default());
            },
        }
        resolve(id, list);
    });
    // SAFETY: arguments valides ; WebKit compile hors du fil principal et
    // rappelle sur celui-ci.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&name),
            Some(&source),
            Some(&done),
        );
    }
}

/// Liste `id` prête (ou refusée) : les moteurs qui l'attendaient l'installent.
fn resolve(id: String, list: Option<Retained<WKContentRuleList>>) {
    let keys = STORE.with(|store| {
        let mut store = store.borrow_mut();
        match list {
            Some(list) => {
                store.compiled.insert(id.clone(), list);
            },
            None => {
                store.failed.insert(id.clone());
            },
        }
        store.waiting.remove(&id).unwrap_or_default()
    });
    for key in keys {
        run(key, |state| state.try_install_rules());
    }
}

/// Retire les listes qu'aucun moteur n'utilise plus : de la mémoire, puis du
/// magasin de WebKit (les autres listes du magasin ne sont pas touchées).
/// `current` : le moteur qui vient d'installer les siennes (déjà emprunté).
fn prune(current: &State) {
    let mut in_use: HashSet<String> = current.rules_in_use().into_iter().collect();
    let others = ENGINES.with(|engines| engines.borrow().values().filter_map(|engine| engine.upgrade()).collect::<Vec<_>>());
    for engine in others {
        if std::ptr::eq(engine.as_ptr(), current) {
            continue;
        }
        // Un autre moteur occupé : on ne sait pas ce qu'il utilise, rien n'est retiré.
        let Ok(state) = engine.try_borrow() else { return };
        in_use.extend(state.rules_in_use());
    }
    STORE.with(|store| {
        let mut store = store.borrow_mut();
        let waiting: Vec<String> = store.waiting.keys().cloned().collect();
        in_use.extend(waiting);
        store.compiled.retain(|id, _| in_use.contains(id));
        store.failed.retain(|id| in_use.contains(id));
    });
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: magasin par défaut de WebKit, sur le fil principal.
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else { return };
    let kept = store.clone();
    let done = RcBlock::new(move |identifiers: *mut NSArray<NSString>| {
        // SAFETY: tableau passé par WebKit, vivant pendant le rappel.
        let Some(identifiers) = (unsafe { identifiers.as_ref() }) else { return };
        // Listes demandées depuis (autre fenêtre, nouveaux réglages) : gardées.
        let busy = STORE.with(|store| {
            let store = store.borrow();
            store.compiled.keys().chain(store.waiting.keys()).cloned().collect::<HashSet<_>>()
        });
        for identifier in identifiers.iter() {
            let id = identifier.to_string();
            if id.starts_with(content_rules::IDENTIFIER_PREFIX) && !in_use.contains(&id) && !busy.contains(&id) {
                let removed = RcBlock::new(|_error: *mut NSError| {});
                // SAFETY: identifiant lu dans le magasin, sur le fil principal.
                unsafe { kept.removeContentRuleListForIdentifier_completionHandler(Some(&identifier), Some(&removed)) };
            }
        }
    });
    // SAFETY: le rappel arrive sur le fil principal.
    unsafe { store.getAvailableContentRuleListIdentifiers(Some(&done)) };
}
