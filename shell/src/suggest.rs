//! Autocomplétion de la barre d'adresse : suggestions tirées de l'historique,
//! des marque-pages, des onglets ouverts et du moteur de recherche, et
//! complétion de l'adresse pendant la frappe.

use std::time::Duration;

use anyhow::{Context as _, Result};
use serde_json::Value;
use titanfox_ipc::TabId;

use crate::omnibox::{self, Destination};
use crate::search_engines::Engines;
use crate::store::{Bookmark, HistoryEntry};

/// Nombre de lignes affichées au plus.
pub const MAX_ROWS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Adresse saisie telle quelle.
    Url,
    /// Recherche de la saisie (ou d'une suggestion du moteur).
    Search,
    History,
    Bookmark,
    /// Onglet déjà ouvert : on y bascule.
    Tab(TabId),
    /// Application web installée : s'ouvre dans sa fenêtre.
    App(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Texte principal de la ligne.
    pub title: String,
    /// Adresse chargée si la ligne est choisie.
    pub url: String,
    /// Texte mis dans la barre d'adresse quand la ligne est survolée au clavier.
    pub fill: String,
}

/// Adresse sans schéma ni « www. », pour comparer avec la saisie.
fn strip(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.strip_prefix("www.").unwrap_or(rest)
}

/// Complétion pendant la frappe : si la saisie commence une adresse déjà
/// visitée, renvoie la suite à ajouter et l'adresse complète. On complète
/// jusqu'au nom de domaine (« you » → « youtube.com »), ou jusqu'à l'adresse
/// entière si la saisie va déjà au-delà.
pub fn inline_completion(typed: &str, history: &[HistoryEntry]) -> Option<(String, String)> {
    if typed.is_empty() || typed.contains(char::is_whitespace) || typed.contains("://") {
        return None;
    }
    let lower = typed.to_lowercase();
    let mut candidates: Vec<&HistoryEntry> = history.iter().collect();
    candidates.sort_by_key(|entry| std::cmp::Reverse((entry.visit_count, entry.last_visit)));
    for entry in candidates {
        let stripped = strip(&entry.url);
        // L'utilisateur peut taper « www. » lui-même.
        let bases = [stripped, entry.url.split_once("://").map_or(stripped, |(_, rest)| rest)];
        for base in bases {
            if !base.to_lowercase().starts_with(&lower) {
                continue;
            }
            let host_end = base.find('/').unwrap_or(base.len());
            let target = if typed.len() <= host_end { &base[..host_end] } else { base };
            let target = target.trim_end_matches('/');
            if target.len() <= typed.len() || !target.is_char_boundary(typed.len()) {
                continue;
            }
            let suffix = target[typed.len()..].to_owned();
            let url = if target.len() == base.trim_end_matches('/').len() {
                entry.url.clone()
            } else {
                // Racine du site visité (schéma et « www. » d'origine).
                let (scheme, rest) = entry.url.split_once("://").unwrap_or(("https", entry.url.as_str()));
                let host = rest.split('/').next().unwrap_or(rest);
                format!("{scheme}://{host}/")
            };
            return Some((suffix, url));
        }
    }
    None
}

/// Pertinence d'une page pour la saisie.
fn score(query: &str, title: &str, url: &str, visits: i64) -> i64 {
    let query = query.to_lowercase();
    let stripped = strip(url).to_lowercase();
    let title = title.to_lowercase();
    let mut score = 0;
    if stripped.starts_with(&query) {
        score += 400;
    } else if stripped.split(['.', '/', '-']).any(|part| part.starts_with(&query)) {
        score += 150;
    } else if stripped.contains(&query) {
        score += 60;
    }
    if title.split_whitespace().any(|word| word.starts_with(&query)) {
        score += 120;
    } else if title.contains(&query) {
        score += 40;
    }
    score + (visits.max(1) as f64).log2().round() as i64 * 20
}

/// L'application correspond-elle à la saisie : début d'un mot de son nom, ou
/// d'une partie de son domaine (« you », « music »).
fn app_matches(query: &str, name: &str, url: &str) -> bool {
    let query = query.to_lowercase();
    let name = name.to_lowercase();
    let host = strip(url).split('/').next().unwrap_or_default().to_lowercase();
    name.starts_with(&query)
        || name.split_whitespace().any(|word| word.starts_with(&query))
        || host.starts_with(&query)
        || host.split(['.', '-']).any(|part| part.starts_with(&query) && part.len() > 3)
}

pub struct Sources<'a> {
    /// Applications web installées : identifiant, nom, adresse.
    pub apps: &'a [(i64, String, String)],
    pub history: &'a [HistoryEntry],
    pub bookmarks: &'a [Bookmark],
    /// Onglets ouverts : identifiant, titre, adresse.
    pub tabs: &'a [(TabId, String, String)],
    /// Suggestions du moteur de recherche.
    pub remote: &'a [String],
}

/// Lignes proposées pour la saisie `typed`. `completed` : l'adresse
/// complétée pendant la frappe, s'il y en a une ; elle passe en premier.
pub fn build(
    typed: &str,
    completed: Option<(&str, &str)>,
    engines: &Engines,
    sources: Sources<'_>,
) -> Vec<Suggestion> {
    let query = typed.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let lower = query.to_lowercase();
    let mut rows: Vec<Suggestion> = Vec::new();
    // Avec un mot-clé (« @ddg gpui »), on cherche la suite avec son moteur.
    let search = engines.pick(query);
    let keyword = &query[..query.len() - search.text.len()];
    let search_url = |text: &str| search.engine.search_url(text);

    // Première ligne : ce que fait Entrée.
    match completed {
        Some((fill, url)) => rows.push(Suggestion {
            kind: Kind::History,
            title: fill.to_owned(),
            url: url.to_owned(),
            fill: fill.to_owned(),
        }),
        None => match omnibox::resolve(query, engines) {
            Some(Destination::Url(url)) if url != search_url(search.text) => rows.push(Suggestion {
                kind: Kind::Url,
                title: query.to_owned(),
                url,
                fill: query.to_owned(),
            }),
            _ => {},
        },
    }
    let search_row = Suggestion {
        kind: Kind::Search,
        title: search.text.to_owned(),
        url: search_url(search.text),
        fill: query.to_owned(),
    };
    if rows.is_empty() {
        rows.push(search_row.clone());
    }

    for (id, name, url) in sources.apps.iter().filter(|(_, name, url)| app_matches(query, name, url)).take(2) {
        rows.push(Suggestion { kind: Kind::App(*id), title: name.clone(), url: url.clone(), fill: name.clone() });
    }

    let matches = |title: &str, url: &str| {
        title.to_lowercase().contains(&lower) || strip(url).to_lowercase().contains(&lower)
    };
    for (id, title, url) in sources.tabs.iter().filter(|(_, title, url)| matches(title, url)).take(2) {
        rows.push(Suggestion { kind: Kind::Tab(*id), title: title.clone(), url: url.clone(), fill: url.clone() });
    }

    let mut bookmarks: Vec<&Bookmark> =
        sources.bookmarks.iter().filter(|b| matches(&b.title, &b.url)).collect();
    bookmarks.sort_by_key(|b| std::cmp::Reverse(score(query, &b.title, &b.url, 4)));
    for bookmark in bookmarks.into_iter().take(3) {
        rows.push(Suggestion {
            kind: Kind::Bookmark,
            title: if bookmark.title.is_empty() { bookmark.url.clone() } else { bookmark.title.clone() },
            url: bookmark.url.clone(),
            fill: bookmark.url.clone(),
        });
    }

    let mut history: Vec<&HistoryEntry> = sources.history.iter().filter(|h| matches(&h.title, &h.url)).collect();
    history.sort_by_key(|h| std::cmp::Reverse(score(query, &h.title, &h.url, h.visit_count)));
    for entry in history.into_iter().take(5) {
        rows.push(Suggestion {
            kind: Kind::History,
            title: if entry.title.is_empty() { entry.url.clone() } else { entry.title.clone() },
            url: entry.url.clone(),
            fill: entry.url.clone(),
        });
    }

    // Recherche de la saisie, si elle n'est pas déjà en tête.
    if rows.first().is_some_and(|row| row.kind != Kind::Search) {
        rows.push(search_row);
    }
    for remote in sources.remote.iter().filter(|r| !r.eq_ignore_ascii_case(search.text)).take(4) {
        rows.push(Suggestion { kind: Kind::Search, title: remote.clone(), url: search_url(remote), fill: format!("{keyword}{remote}") });
    }

    // Une adresse n'apparaît qu'une fois (la première ligne l'emporte). Une
    // application n'est pas un doublon de son site : elle s'ouvre à part.
    let mut seen = std::collections::HashSet::new();
    rows.retain(|row| matches!(row.kind, Kind::App(_)) || seen.insert(row.url.trim_end_matches('/').to_lowercase()));
    rows.truncate(MAX_ROWS);
    rows
}

/// Lit une réponse de suggestions : format OpenSearch
/// (`["requête", ["a", "b"]]`) ou objet de Qwant (`data.items[].value`).
pub fn parse_remote(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(body) else { return Vec::new() };
    let items: Vec<&Value> = match &value {
        Value::Array(parts) => parts.get(1).and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default(),
        Value::Object(_) => value
            .pointer("/data/items")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|item| item.get("value")).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    items.into_iter().filter_map(Value::as_str).map(str::to_owned).filter(|s| !s.trim().is_empty()).collect()
}

/// Suggestions du moteur de recherche (réseau : hors de l'interface), à
/// l'adresse `prefix` suivie de la recherche.
pub fn fetch_remote(prefix: &str, query: &str) -> Result<Vec<String>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let body = agent
        .get(&format!("{prefix}{encoded}"))
        .call()
        .context("suggestions indisponibles")?
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_to_string()?;
    Ok(parse_remote(&body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn engines() -> Engines {
        Settings::default().engines()
    }

    fn visit(url: &str, title: &str, visits: i64) -> HistoryEntry {
        HistoryEntry { id: 0, url: url.into(), title: title.into(), last_visit: 0, visit_count: visits }
    }

    #[test]
    fn completion_goes_to_the_domain_then_the_full_address() {
        let history = [visit("https://www.youtube.com/watch?v=1", "Vidéo", 3), visit("https://example.org/", "Ex", 1)];
        assert_eq!(
            inline_completion("you", &history),
            Some(("tube.com".to_owned(), "https://www.youtube.com/".to_owned()))
        );
        assert_eq!(
            inline_completion("www.you", &history),
            Some(("tube.com".to_owned(), "https://www.youtube.com/".to_owned()))
        );
        assert_eq!(
            inline_completion("youtube.com/w", &history),
            Some(("atch?v=1".to_owned(), "https://www.youtube.com/watch?v=1".to_owned()))
        );
        // Majuscules : la suite est complétée quand même.
        assert_eq!(inline_completion("EXA", &history).map(|c| c.0), Some("mple.org".to_owned()));
        // Domaine déjà complet : rien à ajouter tant qu'aucun « / » n'est tapé.
        assert_eq!(inline_completion("youtube.com", &history), None);
        assert_eq!(inline_completion("rust lang", &history), None);
        assert_eq!(inline_completion("zzz", &history), None);
    }

    #[test]
    fn the_most_visited_site_wins_the_completion() {
        let history = [visit("https://github.com/", "GitHub", 2), visit("https://gitlab.com/", "GitLab", 9)];
        assert_eq!(inline_completion("git", &history).map(|c| c.0), Some("lab.com".to_owned()));
    }

    #[test]
    fn installed_apps_come_right_after_the_enter_action() {
        let apps = [
            (3, "YouTube Music".to_owned(), "https://music.youtube.com/".to_owned()),
            (4, "Notes".to_owned(), "https://notes.test/".to_owned()),
        ];
        let history = [visit("https://music.youtube.com/", "YouTube Music", 5)];
        let rows = |query: &str| {
            let sources = Sources { apps: &apps, history: &history, bookmarks: &[], tabs: &[], remote: &[] };
            build(query, None, &engines(), sources)
        };
        for query in ["music", "you", "YouTube mu"] {
            let rows = rows(query);
            assert_eq!(rows[0].kind, Kind::Search, "{query} : Entrée ne change pas de sens");
            assert_eq!((rows[1].kind.clone(), rows[1].title.as_str()), (Kind::App(3), "YouTube Music"), "{query}");
        }
        // Le site reste proposé à côté de l'application.
        assert!(rows("music").iter().any(|row| row.kind == Kind::History));
        // Ni une lettre au milieu d'un mot, ni l'extension du domaine.
        assert!(rows("com").iter().all(|row| !matches!(row.kind, Kind::App(_))));
        assert!(rows("usic").iter().all(|row| !matches!(row.kind, Kind::App(_))));
    }

    #[test]
    fn rows_put_the_enter_action_first_and_deduplicate() {
        let history = [
            visit("https://www.rust-lang.org/", "Rust Programming Language", 5),
            visit("https://docs.rs/", "Docs.rs", 1),
        ];
        let bookmarks = [Bookmark {
            id: 1,
            url: "https://www.rust-lang.org/".into(),
            title: "Rust".into(),
            folder: String::new(),
            created: 0,
            position: 0,
        }];
        let tabs = [(7, "The Rust Book".to_owned(), "https://doc.rust-lang.org/book/".to_owned())];
        let remote = ["rust tutorial".to_owned(), "rust".to_owned()];
        let rows = build(
            "rust",
            None,
            &engines(),
            Sources { apps: &[], history: &history, bookmarks: &bookmarks, tabs: &tabs, remote: &remote },
        );
        assert_eq!(rows[0].kind, Kind::Search, "« rust » n'est pas une adresse : recherche");
        assert!(rows.iter().any(|r| r.kind == Kind::Tab(7)));
        assert_eq!(rows.iter().filter(|r| r.url == "https://www.rust-lang.org/").count(), 1);
        assert!(rows.iter().any(|r| r.title == "rust tutorial"));
        assert!(!rows.iter().skip(1).any(|r| r.kind == Kind::Search && r.title == "rust"), "pas de doublon");
        assert!(rows.len() <= MAX_ROWS);
    }

    #[test]
    fn completed_address_comes_first() {
        let rows = build(
            "you",
            Some(("youtube.com", "https://www.youtube.com/")),
            &engines(),
            Sources { apps: &[], history: &[], bookmarks: &[], tabs: &[], remote: &[] },
        );
        assert_eq!(rows[0].url, "https://www.youtube.com/");
        assert_eq!(rows[1].kind, Kind::Search);
    }

    #[test]
    fn typed_addresses_are_offered_as_is() {
        let rows = build("example.org", None, &engines(), Sources { apps: &[], history: &[], bookmarks: &[], tabs: &[], remote: &[] });
        assert_eq!(rows[0].kind, Kind::Url);
        assert_eq!(rows[0].url, "https://example.org/");
        assert_eq!(rows[1].kind, Kind::Search);
    }

    #[test]
    fn a_keyword_searches_with_its_engine() {
        let remote = ["rust book".to_owned()];
        let sources = || Sources { apps: &[], history: &[], bookmarks: &[], tabs: &[], remote: &remote };
        let rows = build("@google rust", None, &engines(), sources());
        assert_eq!((rows[0].title.as_str(), rows[0].url.as_str()), ("rust", "https://www.google.com/search?q=rust"));
        assert_eq!((rows[1].url.as_str(), rows[1].fill.as_str()), ("https://www.google.com/search?q=rust+book", "@google rust book"));
        // Le reste aurait l'air d'une adresse : c'est quand même une recherche.
        assert_eq!(build("@bing example.org", None, &engines(), sources())[0].kind, Kind::Search);
    }

    #[test]
    fn remote_formats() {
        assert_eq!(parse_remote(r#"["rust",["rust","rust game"]]"#), ["rust", "rust game"]);
        assert_eq!(parse_remote(r#"{"status":"success","data":{"items":[{"value":"météo"},{"value":""}]}}"#), ["météo"]);
        assert!(parse_remote("<html>").is_empty());
        assert!(parse_remote("[]").is_empty());
    }
}
