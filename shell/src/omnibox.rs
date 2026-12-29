//! Interprétation de ce que l'utilisateur tape dans la barre d'adresse :
//! une adresse, une page interne ou une recherche.

use url::Url;

use crate::search_engines::Engines;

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
    /// Mots de passe enregistrés.
    Passwords,
    /// Adresses et cartes bancaires enregistrées.
    Autofill,
    /// Pages gardées pour plus tard.
    ReadingList,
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
            Self::Passwords => "titanfox://passwords",
            Self::Autofill => "titanfox://autofill",
            Self::ReadingList => "titanfox://reading-list",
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
            Self::Passwords => "Mots de passe",
            Self::Autofill => "Adresses et cartes",
            Self::ReadingList => "Liste de lecture",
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
            "passwords" => Some(Self::Passwords),
            "autofill" => Some(Self::Autofill),
            "reading-list" => Some(Self::ReadingList),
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

/// La saisie commence-t-elle par `http://` ou `https://` ?
fn is_web_address(input: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| input.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// Adresse coupée en plusieurs lignes, recollée : un terminal étroit coupe
/// ainsi les longues adresses de connexion (`gcloud auth login`). `None` si le
/// texte n'est pas une seule adresse sur plusieurs lignes.
pub fn joined_address(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split(['\r', '\n']).map(str::trim).filter(|line| !line.is_empty()).collect();
    let (first, rest) = lines.split_first()?;
    let one = is_web_address(first)
        && !rest.is_empty()
        && lines.iter().all(|line| !line.contains(char::is_whitespace))
        && !rest.iter().any(|line| is_web_address(line));
    one.then(|| lines.concat())
}

/// Espaces d'une adresse web : ceux d'un terminal (plusieurs de suite, ou au
/// milieu d'une très longue adresse) n'en font pas partie ; un seul, tapé dans
/// un chemin, en fait partie et sera encodé.
fn without_terminal_spaces(input: &str) -> String {
    let parts: Vec<&str> = input.split_whitespace().collect();
    if input.len() > 200 || parts.join(" ") != input { parts.concat() } else { input.to_owned() }
}

/// `None` si la saisie est vide.
pub fn resolve(input: &str, engines: &Engines) -> Option<Destination> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(page) = InternalPage::from_url(input) {
        return Some(Destination::Internal(page));
    }
    let search = engines.pick(input);
    if search.by_keyword {
        return Some(Destination::Url(search.engine.search_url(search.text)));
    }

    if let Some(url) = local_file(input, cfg!(windows)) {
        return Some(Destination::Url(url));
    }

    // Une adresse complète s'ouvre toujours : partie en recherche, elle
    // livrerait au moteur les codes de connexion qu'elle contient.
    if is_web_address(input)
        && input.contains(char::is_whitespace)
        && let Ok(url) = Url::parse(&without_terminal_spaces(input))
    {
        return Some(Destination::Url(url.into()));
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

    Some(Destination::Url(search.engine.search_url(search.text)))
}

/// Chemin d'un fichier ou d'un dossier de l'ordinateur, tapé ou collé (avec
/// les guillemets de « Copier en tant que chemin »), ou adresse `file:`.
/// `windows` : la forme des chemins à reconnaître.
fn local_file(input: &str, windows: bool) -> Option<String> {
    let input = input.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(input).trim();
    if input.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:")) {
        return Url::parse(input).ok().map(Url::into);
    }
    let bytes = input.as_bytes();
    if windows {
        // C:\dossier\page.html, C:/dossier, C:
        if bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(1) == Some(&b':')
            && matches!(bytes.get(2), None | Some(b'\\' | b'/'))
        {
            let path = input[2..].replace('\\', "/");
            return file_url(None, &format!("/{}{}", &input[..2], if path.is_empty() { "/" } else { &path }));
        }
        // \\serveur\partage\page.html
        if let Some(rest) = input.strip_prefix("\\\\") {
            let rest = rest.replace('\\', "/");
            let (server, path) = rest.split_once('/')?;
            return (!server.is_empty() && !matches!(server, "?" | ".")).then(|| file_url(Some(server), &format!("/{path}")))?;
        }
        return None;
    }
    if input == "~" || input.starts_with("~/") {
        let home = std::env::var("HOME").ok()?;
        return file_url(None, &format!("{home}{}", &input[1..]));
    }
    (input.starts_with('/') && !input.starts_with("//")).then(|| file_url(None, input))?
}

/// Adresse `file:` d'un chemin absolu à barres obliques, encodé (`#`, `?` et
/// `%` font partie du nom du fichier).
fn file_url(server: Option<&str>, path: &str) -> Option<String> {
    let mut url = Url::parse("file:///").ok()?;
    if server.is_some() {
        url.set_host(server).ok()?;
    }
    url.path_segments_mut().ok()?.clear().extend(path.strip_prefix('/')?.split('/'));
    Some(url.into())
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
    use crate::search_engines::SearchSettings;
    use crate::settings::SearchEngine;

    fn resolve(input: &str, engine: SearchEngine) -> Option<Destination> {
        super::resolve(input, &Engines::new(engine, &SearchSettings::default()))
    }

    fn url(input: &str) -> String {
        match resolve(input, SearchEngine::DuckDuckGo) {
            Some(Destination::Url(url)) => url,
            other => panic!("{input:?} → {other:?}"),
        }
    }

    #[test]
    fn a_long_address_cut_by_a_terminal_still_opens() {
        let address = "https://accounts.google.com/o/oauth2/auth?response_type=code&client_id=32555940559.apps.googleusercontent.com&redirect_uri=http%3A%2F%2Flocalhost%3A8085%2F&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email&state=ENa7&access_type=offline&code_challenge=wLuo";
        let opened = Some(Destination::Url(address.into()));
        let (a, rest) = address.split_at(80);
        let (b, c) = rest.split_at(80);
        for text in [format!("{a}\n{b}\n{c}"), format!("    {a}\r\n    {b}\r\n    {c}\r\n")] {
            assert_eq!(joined_address(&text).as_deref(), Some(address));
        }
        // Coupures déjà changées en espaces.
        for text in [format!("{a} {b} {c}"), format!("{a}    {b}    {c}")] {
            assert_eq!(resolve(&text, SearchEngine::Google), opened);
        }
        // Deux adresses, ou du texte autour : rien n'est recollé.
        for text in ["https://a.fr/\nhttps://b.fr/", "https://a.fr/x\nle lien promis", "bonjour\nhttps://a.fr/", "https://a.fr/"] {
            assert_eq!(joined_address(text), None, "{text}");
        }
        assert_eq!(resolve("https://a.fr/mon fichier.pdf", SearchEngine::Google), Some(Destination::Url("https://a.fr/mon%20fichier.pdf".into())));
        // Pas une adresse : recherche, comme avant.
        assert!(matches!(resolve("https://a b", SearchEngine::Google), Some(Destination::Url(url)) if url.contains("google")));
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
    fn local_paths_open_the_file() {
        let windows = |input| local_file(input, true);
        let page = Some("file:///C:/Users/Moi/Mes%20pages/page.html".to_owned());
        assert_eq!(windows(r"C:\Users\Moi\Mes pages\page.html"), page);
        assert_eq!(windows(r#""C:\Users\Moi\Mes pages\page.html""#), page, "copié en tant que chemin");
        assert_eq!(windows("C:/Users/Moi/Mes pages/page.html"), page);
        assert_eq!(windows(r"file:///C:\Users\Moi\Mes pages\page.html"), page);
        assert_eq!(windows(r"d:\notes #1 100%.txt").as_deref(), Some("file:///d:/notes%20%231%20100%25.txt"));
        assert_eq!(windows("E:").as_deref(), Some("file:///E:/"));
        assert_eq!(windows(r"E:\Projects\").as_deref(), Some("file:///E:/Projects/"));
        assert_eq!(windows(r"\\nas\films\liste.html").as_deref(), Some("file://nas/films/liste.html"));
        for search in ["c: drive plein", "a:b", "/r/rust", "c++", r"\\?\C:\x"] {
            assert_eq!(windows(search), None, "{search}");
        }

        let unix = |input| local_file(input, false);
        assert_eq!(unix("/Users/moi/page.html").as_deref(), Some("file:///Users/moi/page.html"));
        assert_eq!(unix("//exemple.test/x"), None);
        assert_eq!(unix(r"C:\page.html"), None);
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
        assert_eq!(url("@google example.org"), "https://www.google.com/search?q=example.org", "mot-clé : une recherche, même d'une adresse");
        assert_eq!(url("titanfox://inconnue @bing"), "https://duckduckgo.com/?q=titanfox%3A%2F%2Finconnue+%40bing");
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
            InternalPage::Passwords,
            InternalPage::ReadingList,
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
