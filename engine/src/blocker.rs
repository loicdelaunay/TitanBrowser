//! Bloqueur de publicités : filtrage réseau avec adblock-rust (le moteur de
//! Brave), alimenté par des listes au format Adblock Plus.
//!
//! Les listes téléchargées sont conservées dans la base de TitanFox (table
//! `filter_lists`), à côté du cache HTTP de Servo.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use adblock::request::Request;
use winit::event_loop::EventLoopProxy;

use crate::UserEvent;

const BUILTIN_FILTERS: &str = include_str!("../assets/builtin-filters.txt");
/// Durée pendant laquelle une liste en cache est considérée à jour.
const LIST_MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);
const LIST_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// État du bloqueur, côté thread principal.
#[derive(Default)]
pub struct Blocker {
    enabled: bool,
    engine: Option<Engine>,
    /// Incrémenté à chaque changement de configuration : un moteur construit
    /// pour une configuration dépassée est ignoré.
    generation: u64,
}

impl Blocker {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Applique une nouvelle configuration et renvoie sa génération.
    pub fn configure(&mut self, enabled: bool) -> u64 {
        self.enabled = enabled;
        self.generation += 1;
        if !enabled {
            self.engine = None;
        }
        self.generation
    }

    /// Installe un moteur construit par [`spawn_loader`]. Renvoie `false` s'il
    /// correspond à une configuration dépassée.
    pub fn install(&mut self, engine: Engine, generation: u64) -> bool {
        if generation != self.generation || !self.enabled {
            return false;
        }
        self.engine = Some(engine);
        true
    }

    /// `source_url` : URL de la page qui émet la requête ; `kind` : type de
    /// ressource au sens des listes de filtres (voir [`request_type`]).
    pub fn should_block(&self, url: &str, source_url: &str, kind: &str, method: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(engine) = &self.engine else { return false };
        match Request::new(url, source_url, kind, method) {
            Ok(request) => engine.check_network_request(&request).should_block(),
            Err(_) => false,
        }
    }
}

/// Traduit la destination Fetch d'une requête Servo en type de ressource des
/// listes de filtres.
///
/// Servo expose la destination (`content_security_policy::Destination`) sans
/// réexporter son type : on passe par son nom (`{:?}`), qui suit la
/// spécification Fetch. Une destination inconnue devient « other ».
pub fn request_type(destination: &str) -> &'static str {
    match destination {
        "Document" => "document",
        "Frame" | "IFrame" => "subdocument",
        "Script" | "Worker" | "SharedWorker" | "ServiceWorker" | "AudioWorklet"
        | "PaintWorklet" => "script",
        "Style" | "Xslt" => "stylesheet",
        "Image" => "image",
        "Font" => "font",
        "Audio" | "Video" | "Track" => "media",
        "Object" | "Embed" => "object",
        "Report" => "csp_report",
        // Fetch et XMLHttpRequest ont une destination vide.
        "None" | "Json" => "xmlhttprequest",
        _ => "other",
    }
}

/// Nombre de règles réseau d'une liste (hors commentaires, en-têtes et règles
/// cosmétiques).
pub fn count_network_rules(list: &str) -> u32 {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('!') && !line.starts_with('['))
        .filter(|line| !["##", "#@#", "#?#", "#$#", "#%#"].iter().any(|m| line.contains(m)))
        .count() as u32
}

/// Construit le moteur de filtrage hors du thread principal, puis l'envoie
/// par [`UserEvent::AdblockReady`].
///
/// Deux passes : d'abord les règles intégrées et les listes déjà en cache
/// (résultat immédiat), puis, si des listes manquent ou sont périmées, un
/// téléchargement suivi d'une reconstruction. Sans base, les listes sont
/// téléchargées à chaque démarrage.
pub fn spawn_loader(
    database: Option<PathBuf>,
    list_urls: Vec<String>,
    generation: u64,
    proxy: EventLoopProxy<UserEvent>,
) {
    let spawned = thread::Builder::new().name("titanfox-adblock".into()).spawn(move || {
        let cache = database.and_then(|path| match ListCache::open(&path) {
            Ok(cache) => Some(cache),
            Err(error) => {
                eprintln!("titanfox-engine : cache des listes indisponible : {error}");
                None
            },
        });

        let now = unix_now();
        let mut lists: Vec<Option<String>> = Vec::new();
        let mut stale: Vec<usize> = Vec::new();
        for (index, url) in list_urls.iter().enumerate() {
            let cached = cache.as_ref().and_then(|cache| cache.get(url));
            let fresh = cached.as_ref().is_some_and(|(_, fetched_at)| {
                now.saturating_sub(*fetched_at) < LIST_MAX_AGE.as_secs() as i64
            });
            if !fresh {
                stale.push(index);
            }
            lists.push(cached.map(|(body, _)| body));
        }
        send(&proxy, &lists, generation);

        if stale.is_empty() {
            return;
        }
        let mut changed = false;
        for index in stale {
            let url = &list_urls[index];
            match download(url) {
                Ok(text) => {
                    if let Some(cache) = &cache
                        && let Err(error) = cache.put(url, &text, unix_now())
                    {
                        eprintln!("titanfox-engine : liste {url} non mise en cache : {error}");
                    }
                    lists[index] = Some(text);
                    changed = true;
                },
                Err(error) => {
                    eprintln!("titanfox-engine : liste {url} non téléchargée : {error}");
                },
            }
        }
        if changed {
            send(&proxy, &lists, generation);
        }
    });
    if let Err(error) = spawned {
        eprintln!("titanfox-engine : thread du bloqueur non démarré : {error}");
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Listes de filtres conservées dans la base.
pub struct ListCache {
    conn: Connection,
}

impl ListCache {
    pub fn open(path: &std::path::Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::with_connection(conn)
    }

    fn with_connection(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS filter_lists (
                 url TEXT PRIMARY KEY,
                 fetched_at INTEGER NOT NULL,
                 body TEXT NOT NULL
             )",
        )?;
        Ok(Self { conn })
    }

    /// Texte de la liste et date du téléchargement.
    pub fn get(&self, url: &str) -> Option<(String, i64)> {
        self.conn
            .query_row(
                "SELECT body, fetched_at FROM filter_lists WHERE url = ?1",
                params![url],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn put(&self, url: &str, body: &str, fetched_at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO filter_lists (url, fetched_at, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(url) DO UPDATE SET fetched_at = excluded.fetched_at, body = excluded.body",
            params![url, fetched_at, body],
        )?;
        Ok(())
    }
}

fn send(proxy: &EventLoopProxy<UserEvent>, lists: &[Option<String>], generation: u64) {
    let (engine, rules) = build(lists.iter().flatten().map(String::as_str));
    let _ = proxy.send_event(UserEvent::AdblockReady { engine: Box::new(engine), rules, generation });
}

/// Compile les règles intégrées et les listes données.
pub fn build<'a>(lists: impl Iterator<Item = &'a str>) -> (Engine, u32) {
    let options = ParseOptions { rule_types: RuleTypes::NetworkOnly, ..ParseOptions::default() };
    let mut set = FilterSet::new(false);
    let mut rules = count_network_rules(BUILTIN_FILTERS);
    set.add_filter_list(BUILTIN_FILTERS.to_owned(), options);
    for list in lists {
        rules += count_network_rules(list);
        set.add_filter_list(list.to_owned(), options);
    }
    (Engine::new_with_filter_set(set), rules)
}

fn download(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("seules les URL https sont acceptées".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(45)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let text = response
        .body_mut()
        .with_config()
        .limit(LIST_MAX_BYTES)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    // Une page d'erreur HTML ou un fichier vide ne doit pas remplacer le cache.
    if count_network_rules(&text) == 0 || text.trim_start().starts_with('<') {
        return Err("la réponse n'est pas une liste de filtres".into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocker(lists: &[&str]) -> Blocker {
        let mut blocker = Blocker::default();
        let generation = blocker.configure(true);
        let (engine, _) = build(lists.iter().copied());
        assert!(blocker.install(engine, generation));
        blocker
    }

    #[test]
    fn builtin_rules_block_known_ad_hosts() {
        let b = blocker(&[]);
        assert!(b.should_block(
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://example.org/",
            "script",
            "GET",
        ));
        assert!(!b.should_block(
            "https://example.org/app.js",
            "https://example.org/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn third_party_option_is_respected() {
        let b = blocker(&[]);
        let url = "https://www.taboola.com/widget.js";
        assert!(b.should_block(url, "https://news.example/", "script", "GET"));
        assert!(!b.should_block(url, "https://www.taboola.com/", "script", "GET"));
    }

    #[test]
    fn extra_lists_and_exceptions() {
        let b = blocker(&["||ads.example^\n@@||ads.example/allowed.js\nexample.org##.banner\n"]);
        assert!(b.should_block("https://ads.example/a.js", "https://site.test/", "script", "GET"));
        assert!(!b.should_block(
            "https://ads.example/allowed.js",
            "https://site.test/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn disabled_or_outdated_engine_blocks_nothing() {
        let mut b = blocker(&[]);
        let url = "https://doubleclick.net/x.js";
        b.configure(false);
        assert!(!b.should_block(url, "https://example.org/", "script", "GET"));

        let stale_generation = b.configure(true);
        b.configure(true);
        let (engine, _) = build(std::iter::empty());
        assert!(!b.install(engine, stale_generation));
        assert!(!b.should_block(url, "https://example.org/", "script", "GET"));
    }

    #[test]
    fn counts_only_network_rules() {
        let list = "[Adblock Plus 2.0]\n! comment\n\n||a.test^\nexample.org##.ad\n@@||b.test^\n";
        assert_eq!(count_network_rules(list), 2);
    }

    #[test]
    fn destinations_map_to_filter_types() {
        assert_eq!(request_type("Script"), "script");
        assert_eq!(request_type("IFrame"), "subdocument");
        assert_eq!(request_type("None"), "xmlhttprequest");
        assert_eq!(request_type("SomethingNew"), "other");
    }

    #[test]
    fn lists_are_cached_in_the_database() {
        let cache = ListCache::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        assert_eq!(cache.get("https://lists.test/a.txt"), None);
        cache.put("https://lists.test/a.txt", "||a.test^", 100).unwrap();
        cache.put("https://lists.test/a.txt", "||b.test^", 200).unwrap();
        assert_eq!(cache.get("https://lists.test/a.txt"), Some(("||b.test^".into(), 200)));
        // La table peut déjà exister (créée par un lancement précédent).
        ListCache::with_connection(cache.conn).unwrap();
    }
}
