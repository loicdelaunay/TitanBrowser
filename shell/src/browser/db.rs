//! Base SQLite hors du fil d'interface.
//!
//! Le fil d'interface garde sa connexion (`Browser::store`) pour les
//! lectures et les écritures rares (marque-pages, autorisations…). Deux
//! fils de fond par fenêtre ont chacun la leur, ouverts à la première
//! utilisation :
//! - **écriture** : visites, titres, icônes, session toutes les 5 secondes
//!   et purge de l'historique, exécutés dans leur ordre d'arrivée. Une
//!   écriture qui attend le verrou de la base (moteur, synchronisation :
//!   jusqu'à 5 secondes) ne fige plus l'interface. Avant une écriture
//!   directe qui doit passer après elles (fermeture de fenêtre, effacement
//!   de l'historique), `flush_writes` attend que la file soit vide ;
//! - **recherche** : historique et marque-pages proposés par la barre
//!   d'adresse. Une recherche dépassée par une frappe plus récente est
//!   abandonnée sans être faite.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::time::{Duration, Instant};

use futures::channel::oneshot;

use super::Browser;
use crate::store::{Bookmark, HistoryEntry, Store};

/// Opération confiée au fil d'écriture.
type Job = Box<dyn FnOnce(&mut Store) + Send>;

/// Attente maximale de la file d'écriture avant une écriture directe : une
/// écriture peut elle-même attendre le verrou de la base jusqu'à 5 s.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// Purge de l'historique : au plus une fois par jour et par fenêtre principale.
const PURGE_EVERY: Duration = Duration::from_secs(24 * 3600);

/// Lignes d'historique et de marque-pages demandées pour la barre d'adresse.
const HISTORY_ROWS: usize = 40;
const BOOKMARK_ROWS: usize = 10;

/// Résultats d'une recherche de la barre d'adresse.
#[derive(Clone, Debug, Default)]
pub(super) struct Matches {
    pub history: Vec<HistoryEntry>,
    pub bookmarks: Vec<Bookmark>,
}

impl Matches {
    pub fn find(store: &Store, text: &str) -> Self {
        let text = text.trim();
        Self {
            history: store.history_matches(text, HISTORY_ROWS).unwrap_or_default(),
            bookmarks: store.bookmarks(text, BOOKMARK_ROWS).unwrap_or_default(),
        }
    }

    /// Résultats d'une saisie précédente encore valables pour `text` (même
    /// critère que la base : « contient », casse ASCII ignorée). Affichés
    /// pendant que la nouvelle recherche tourne.
    pub fn still_matching(&self, text: &str) -> Self {
        let query = text.trim().to_ascii_lowercase();
        let contains = |value: &str| value.to_ascii_lowercase().contains(&query);
        Self {
            history: self.history.iter().filter(|e| contains(&e.url) || contains(&e.title)).cloned().collect(),
            bookmarks: self
                .bookmarks
                .iter()
                .filter(|b| contains(&b.url) || contains(&b.title) || contains(&b.folder))
                .cloned()
                .collect(),
        }
    }
}

/// Recherche demandée au fil de recherche.
struct Query {
    generation: u64,
    text: String,
    reply: oneshot::Sender<Matches>,
}

/// Fils de fond de la base d'une fenêtre.
pub(super) struct Db {
    path: PathBuf,
    writer: OnceCell<Option<Sender<Job>>>,
    searcher: OnceCell<Option<Sender<Query>>>,
    /// Numéro de la dernière recherche demandée : les précédentes sont périmées.
    latest: Arc<AtomicU64>,
    last_purge: std::cell::Cell<Option<Instant>>,
}

impl Db {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            writer: OnceCell::new(),
            searcher: OnceCell::new(),
            latest: Arc::default(),
            last_purge: std::cell::Cell::new(None),
        }
    }

    fn writer(&self) -> Option<&Sender<Job>> {
        self.writer
            .get_or_init(|| {
                let path = self.path.clone();
                let (sender, jobs) = mpsc::channel::<Job>();
                std::thread::Builder::new()
                    .name("titanfox-db-ecriture".into())
                    .spawn(move || run_writer(&path, jobs))
                    .inspect_err(|error| log::error!("fil d'écriture de la base : {error}"))
                    .ok()
                    .map(|_| sender)
            })
            .as_ref()
    }

    fn searcher(&self) -> Option<&Sender<Query>> {
        self.searcher
            .get_or_init(|| {
                let path = self.path.clone();
                let latest = self.latest.clone();
                let (sender, queries) = mpsc::channel::<Query>();
                std::thread::Builder::new()
                    .name("titanfox-db-recherche".into())
                    .spawn(move || run_searcher(&path, &queries, &latest))
                    .inspect_err(|error| log::error!("fil de recherche de la base : {error}"))
                    .ok()
                    .map(|_| sender)
            })
            .as_ref()
    }

    /// Met une écriture en file. Fil indisponible : elle est rendue, pour
    /// être faite tout de suite sur la connexion du fil d'interface.
    fn write(&self, job: Job) -> Option<Job> {
        match self.writer() {
            Some(writer) => writer.send(job).err().map(|SendError(job)| job),
            None => Some(job),
        }
    }

    /// Attend que les écritures en file soient faites. `false` : délai dépassé
    /// (base verrouillée longtemps) ou fil arrêté.
    pub fn flush(&self) -> bool {
        let Some(writer) = self.writer.get().and_then(Option::as_ref) else { return true };
        let (done, wait) = mpsc::channel();
        if writer.send(Box::new(move |_| {
            let _ = done.send(());
        }))
        .is_err()
        {
            return false;
        }
        wait.recv_timeout(FLUSH_TIMEOUT).is_ok()
    }

    /// Lance une recherche ; la précédente, si elle n'a pas commencé, est
    /// abandonnée (son récepteur reçoit `Canceled`). Renvoie son numéro.
    pub fn search(&self, text: String) -> Option<(u64, oneshot::Receiver<Matches>)> {
        let generation = self.latest.fetch_add(1, Ordering::AcqRel) + 1;
        let (reply, receiver) = oneshot::channel();
        self.searcher()?.send(Query { generation, text, reply }).ok()?;
        Some((generation, receiver))
    }

    /// Numéro de la dernière recherche lancée.
    pub fn latest_search(&self) -> u64 {
        self.latest.load(Ordering::Acquire)
    }
}

/// Fil d'écriture : une connexion, les opérations dans l'ordre d'arrivée.
fn run_writer(path: &Path, jobs: Receiver<Job>) {
    let mut store = match Store::open(path) {
        Ok(store) => store,
        Err(error) => {
            // Les opérations en attente sont perdues ; les suivantes, rendues
            // par `send`, passent par la connexion du fil d'interface.
            log::error!("base de données (fil d'écriture) : {error:#}");
            return;
        },
    };
    for job in jobs {
        job(&mut store);
    }
}

/// Fil de recherche : toujours la recherche la plus récente.
fn run_searcher(path: &Path, queries: &Receiver<Query>, latest: &AtomicU64) {
    let store = match Store::open(path) {
        Ok(store) => store,
        Err(error) => {
            log::error!("base de données (fil de recherche) : {error:#}");
            return;
        },
    };
    while let Some(query) = next_query(queries, latest) {
        let _ = query.reply.send(Matches::find(&store, &query.text));
    }
}

/// Prochaine recherche à faire : la plus récente. Celles qui attendaient
/// derrière elle, ou qu'une frappe plus récente a déjà dépassées, sont
/// abandonnées. `None` : la fenêtre est fermée.
fn next_query(queries: &Receiver<Query>, latest: &AtomicU64) -> Option<Query> {
    loop {
        let mut query = queries.recv().ok()?;
        while let Ok(newer) = queries.try_recv() {
            query = newer;
        }
        // Numéro déjà dépassé : la recherche suivante arrive.
        if query.generation >= latest.load(Ordering::Acquire) {
            return Some(query);
        }
    }
}

impl Browser {
    /// Écriture sur le fil de la base, après celles déjà en file. Une erreur
    /// est consignée, pas fatale.
    pub(super) fn write_later(&mut self, what: &'static str, operation: impl FnOnce(&mut Store) -> anyhow::Result<()> + Send + 'static) {
        let job: Job = Box::new(move |store| {
            if let Err(error) = operation(store) {
                log::error!("base de données ({what}) : {error:#}");
            }
        });
        if let Some(job) = self.db.write(job)
            && let Some(store) = self.store.as_mut()
        {
            job(store);
        }
    }

    /// Attend la fin des écritures en file, avant une écriture directe qui
    /// doit passer après elles.
    pub(super) fn flush_writes(&self) {
        if !self.db.flush() {
            log::warn!("base de données : écritures en file non terminées");
        }
    }

    /// Opération sur la connexion du fil d'interface, après les écritures en
    /// file (effacement de l'historique : une visite en file ne doit pas
    /// réapparaître ensuite).
    pub(super) fn with_store_after_writes(&self, operation: impl FnOnce(&Store) -> anyhow::Result<()>) {
        self.flush_writes();
        self.with_store(operation);
    }

    /// Purge l'historique plus ancien que la durée réglée, au lancement puis
    /// une fois par jour (fenêtre principale seulement).
    pub(super) fn purge_history_if_due(&mut self) {
        if self.mode != super::Mode::Main {
            return;
        }
        if self.db.last_purge.get().is_some_and(|last| last.elapsed() < PURGE_EVERY) {
            return;
        }
        self.db.last_purge.set(Some(Instant::now()));
        let Some(before) = crate::store::history_cutoff(super::now(), self.settings().history_retention_days) else {
            return;
        };
        self.write_later("purge de l'historique", move |store| {
            let purged = store.purge_history(before)?;
            if purged > 0 {
                log::info!("historique : {purged} pages de plus de la durée de conservation oubliées");
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titanfox-test-db-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("titanfox.db")
    }

    #[test]
    fn only_the_latest_query_is_run() {
        let (sender, queries) = mpsc::channel();
        let latest = AtomicU64::new(3);
        let mut receivers = Vec::new();
        for generation in 1..=3 {
            let (reply, receiver) = oneshot::channel();
            sender.send(Query { generation, text: format!("q{generation}"), reply }).unwrap();
            receivers.push(receiver);
        }
        let query = next_query(&queries, &latest).unwrap();
        assert_eq!((query.generation, query.text.as_str()), (3, "q3"));
        drop(query);
        // Les recherches dépassées sont abandonnées : leur demandeur le sait.
        for mut receiver in receivers {
            assert!(matches!(receiver.try_recv(), Err(oneshot::Canceled)));
        }
        // Seule en file mais déjà dépassée (la 5 est demandée, pas encore
        // arrivée) : sautée, on attend la suivante.
        latest.store(5, Ordering::Release);
        let (reply, mut skipped) = oneshot::channel();
        sender.send(Query { generation: 4, text: String::new(), reply }).unwrap();
        let later = sender.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let (reply, _receiver) = oneshot::channel();
            later.send(Query { generation: 5, text: String::new(), reply }).unwrap();
        });
        assert_eq!(next_query(&queries, &latest).unwrap().generation, 5);
        assert!(matches!(skipped.try_recv(), Err(oneshot::Canceled)));
        thread.join().unwrap();
        drop(sender);
        assert!(next_query(&queries, &latest).is_none());
    }

    #[test]
    fn previous_matches_are_filtered_for_the_new_text() {
        let entry = |url: &str, title: &str| HistoryEntry { id: 0, url: url.into(), title: title.into(), last_visit: 0, visit_count: 1 };
        let matches = Matches {
            history: vec![entry("https://youtube.com/", "YouTube"), entry("https://yahoo.fr/", "Yahoo")],
            bookmarks: Vec::new(),
        };
        let kept = matches.still_matching(" YOU ");
        assert_eq!(kept.history.len(), 1);
        assert_eq!(kept.history[0].url, "https://youtube.com/");
    }

    #[test]
    fn writes_keep_their_order_and_searches_see_them() {
        let path = temp_db("ordre");
        Store::open(&path).unwrap();
        let db = Db::new(&path);
        for (index, url) in ["https://a.test/", "https://b.test/"].into_iter().enumerate() {
            assert!(db.write(Box::new(move |store| store.record_visit(url, "", index as i64).unwrap())).is_none());
            // Le titre arrive après la visite : il doit être écrit après elle.
            assert!(db.write(Box::new(move |store| store.set_history_title(url, "Titre").unwrap())).is_none());
        }
        assert!(db.flush());
        let store = Store::open(&path).unwrap();
        assert!(store.history("", 10).unwrap().iter().all(|entry| entry.title == "Titre"));

        let (first, _) = db.search("a.test".into()).unwrap();
        let (second, receiver) = db.search("b.test".into()).unwrap();
        assert!(second > first);
        assert_eq!(db.latest_search(), second);
        let matches = futures::executor::block_on(receiver).unwrap();
        assert_eq!(matches.history.len(), 1);
        assert_eq!(matches.history[0].url, "https://b.test/");
        drop(db);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
