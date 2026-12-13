//! Interprétation de ce que l'utilisateur tape dans la barre d'adresse :
//! une adresse, une page interne ou une recherche.

use url::Url;

use crate::settings::SearchEngine;

/// Pages dessinées par le shell lui-même.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InternalPage {
    NewTab,
    History,
    Bookmarks,
    Settings,
    Updates,
    Downloads,
    Extensions,
    /// Onglets des autres appareils, instantanés et sessions (synchronisation).
    SyncedTabs,
}

impl InternalPage {
    pub fn url(self) -> &'static str {
        match self {
            Self::NewTab => "titanfox://newtab",
            Self::History => "titanfox://history",
            Self::Bookmarks => "titanfox://bookmarks",
            Self::Settings => "titanfox://settings",
            Self::Updates => "titanfox://updates",
            Self::Downloads => "titanfox://downloads",
            Self::Extensions => "titanfox://extensions",
            Self::SyncedTabs => "titanfox://synced-tabs",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::NewTab => "Nouvel onglet",
            Self::History => "Historique",
            Self::Bookmarks => "Marque-pages",
            Self::Settings => "Réglages",
            Self::Updates => "Mises à jour",
            Self::Downloads => "Téléchargements",
            Self::Extensions => "Extensions",
            Self::SyncedTabs => "Onglets synchronisés",
        }
    }

    pub fn from_url(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("titanfox://").or_else(|| url.strip_prefix("titanfox:"))?;
        match rest.trim_end_matches('/').to_ascii_lowercase().as_str() {
            "newtab" | "" => Some(Self::NewTab),
            "history" => Some(Self::History),
            "bookmarks" => Some(Self::Bookmarks),
            "settings" => Some(Self::Settings),
            "updates" => Some(Self::Updates),
            "downloads" => Some(Self::Downloads),
            "extensions" => Some(Self::Extensions),
            "synced-tabs" | "tabs" => Some(Self::SyncedTabs),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    /// Adresse à charger dans le moteur.
    Url(String),
    Internal(InternalPage),
}

/// Schémas qu'on laisse charger depuis la barre d'adresse. `javascript:` en
/// est absent : collé par mégarde, il s'exécuterait dans la page courante.
const ALLOWED_SCHEMES: [&str; 6] = ["http", "https", "file", "about", "data", "blob"];

/// `None` si la saisie est vide.
pub fn resolve(input: &str, engine: SearchEngine) -> Option<Destination> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(page) = InternalPage::from_url(input) {
        return Some(Destination::Internal(page));
    }

    let has_whitespace = input.contains(char::is_whitespace);
    if !has_whitespace {
        if let Some((scheme, rest)) = input.split_once(':') {
            let scheme = scheme.to_ascii_lowercase();
            // « localhost:8080 » : ce qui suit les deux-points est un port,
            // pas le corps d'une URL.
            let looks_like_port = rest.split(['/', '?', '#']).next().is_some_and(|port| {
                !port.is_empty() && port.chars().all(|c| c.is_ascii_digit())
            });
            if ALLOWED_SCHEMES.contains(&scheme.as_str())
                && !looks_like_port
                && let Ok(url) = Url::parse(input)
            {
                return Some(Destination::Url(url.into()));
            }
        }
        if looks_like_host(input) {
            let scheme = if is_local(input) { "http" } else { "https" };
            if let Ok(url) = Url::parse(&format!("{scheme}://{input}")) {
                return Some(Destination::Url(url.into()));
            }
        }
    }

    let query: String = url::form_urlencoded::byte_serialize(input.as_bytes()).collect();
    Some(Destination::Url(format!("{}{query}", engine.query_prefix())))
}

/// Partie « hôte » d'une saisie sans schéma : avant le premier `/`, `?` ou
/// `#`, et sans le port.
fn host_part(input: &str) -> &str {
    let authority = input.split(['/', '?', '#']).next().unwrap_or(input);
    if authority.starts_with('[') {
        // IPv6 entre crochets, éventuellement suivie d'un port.
        return authority.split_inclusive(']').next().unwrap_or(authority);
    }
    authority.rsplit_once(':').map_or(authority, |(host, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) { host } else { authority }
    })
}

fn is_local(input: &str) -> bool {
    let host = host_part(input);
    host.eq_ignore_ascii_case("localhost")
        || host.starts_with('[')
        || host.parse::<std::net::Ipv4Addr>().is_ok()
}

fn looks_like_host(input: &str) -> bool {
    let host = host_part(input);
    if host.is_empty() {
        return false;
    }
    if is_local(input) {
        return true;
    }
    // Un nom de domaine : au moins un point, des libellés non vides faits de
    // lettres, chiffres et tirets, et une extension d'au moins deux lettres.
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let valid_label = |label: &&str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_alphanumeric() || c == '-')
    };
    let tld = labels[labels.len() - 1];
    labels.iter().all(valid_label) && tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic)
}

/// Texte affiché dans la barre d'adresse pour une URL : vide pour la page
/// « Nouvel onglet », pour inviter à taper.
pub fn display_url(url: &str) -> &str {
    if url == InternalPage::NewTab.url() { "" } else { url }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(input: &str) -> String {
        match resolve(input, SearchEngine::DuckDuckGo) {
            Some(Destination::Url(url)) => url,
            other => panic!("{input:?} → {other:?}"),
        }
    }

    #[test]
    fn empty_input_is_ignored() {
        assert_eq!(resolve("   ", SearchEngine::DuckDuckGo), None);
    }

    #[test]
    fn full_urls_are_kept() {
        assert_eq!(url("https://example.org/a?b=1#c"), "https://example.org/a?b=1#c");
        assert_eq!(url("  http://example.org  "), "http://example.org/");
        assert_eq!(url("about:blank"), "about:blank");
        assert_eq!(url("file:///C:/tmp/page.html"), "file:///C:/tmp/page.html");
    }

    #[test]
    fn bare_hosts_get_a_scheme() {
        assert_eq!(url("example.org"), "https://example.org/");
        assert_eq!(url("fr.wikipedia.org/wiki/Rust_(langage)"), "https://fr.wikipedia.org/wiki/Rust_(langage)");
        assert_eq!(url("example.org:8443/x"), "https://example.org:8443/x");
        assert_eq!(url("localhost:3000"), "http://localhost:3000/");
        assert_eq!(url("localhost"), "http://localhost/");
        assert_eq!(url("192.168.1.10/admin"), "http://192.168.1.10/admin");
        assert_eq!(url("[::1]:8080"), "http://[::1]:8080/");
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(url("rust gpui"), "https://duckduckgo.com/?q=rust+gpui");
        assert_eq!(url("météo"), "https://duckduckgo.com/?q=m%C3%A9t%C3%A9o");
        assert_eq!(url("c++ & rust?"), "https://duckduckgo.com/?q=c%2B%2B+%26+rust%3F");
        // Pas un domaine : pas d'extension alphabétique, ou un seul libellé.
        assert_eq!(url("1.5"), "https://duckduckgo.com/?q=1.5");
        assert_eq!(url("readme"), "https://duckduckgo.com/?q=readme");
        assert_eq!(url("what is example.org"), "https://duckduckgo.com/?q=what+is+example.org");
    }

    #[test]
    fn script_urls_are_searched_not_run() {
        assert!(url("javascript:alert(1)").starts_with("https://duckduckgo.com/?q=javascript"));
    }

    #[test]
    fn search_engine_is_configurable() {
        assert_eq!(
            resolve("rust", SearchEngine::Qwant),
            Some(Destination::Url("https://www.qwant.com/?q=rust".into()))
        );
    }

    #[test]
    fn internal_pages() {
        let page = |input| resolve(input, SearchEngine::DuckDuckGo);
        assert_eq!(page("titanfox://settings"), Some(Destination::Internal(InternalPage::Settings)));
        assert_eq!(page("titanfox://history/"), Some(Destination::Internal(InternalPage::History)));
        assert_eq!(page("titanfox:newtab"), Some(Destination::Internal(InternalPage::NewTab)));
        // Une page interne inconnue n'ouvre rien d'interne : c'est une recherche.
        assert!(url("titanfox://inconnue").starts_with("https://duckduckgo.com/?q="));
        for p in [
            InternalPage::NewTab,
            InternalPage::History,
            InternalPage::Bookmarks,
            InternalPage::Settings,
            InternalPage::Updates,
            InternalPage::Downloads,
            InternalPage::Extensions,
        ] {
            assert_eq!(page(p.url()), Some(Destination::Internal(p)));
        }
    }

    #[test]
    fn new_tab_shows_an_empty_address() {
        assert_eq!(display_url("titanfox://newtab"), "");
        assert_eq!(display_url("https://example.org/"), "https://example.org/");
    }
}
