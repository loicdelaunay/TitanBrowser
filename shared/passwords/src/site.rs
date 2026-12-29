//! À quel site va un identifiant : comparaison stricte des origines.
//!
//! Une origine est « schéma, hôte, port », écrite comme `location.origin`
//! dans les pages (hôte en minuscules et en punycode, port omis s'il est celui
//! du schéma). Celle de la page vient toujours du moteur.

use url::{Host, Url};

/// Rapport entre un identifiant enregistré et la page affichée.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fit {
    /// Même schéma, même hôte, même port.
    Exact,
    /// Autre adresse du même site (« compte.exemple.fr » et « exemple.fr ») :
    /// proposé à part, et signalé.
    Related,
    None,
}

/// Origine d'une adresse web.
pub fn origin_of(url: &str) -> Option<String> {
    titanfox_pages::passwords::web_origin(url)
}

/// Origine donnée par l'utilisateur ou un fichier : « exemple.fr » vaut
/// « https://exemple.fr ».
pub fn origin_from_input(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    let origin = if text.contains("://") { origin_of(text) } else { origin_of(&format!("https://{text}")) }?;
    // Un mot seul n'est pas un site, sauf s'il est de ce réseau.
    let host = host_of(&origin);
    let name = host.split(':').next().unwrap_or_default();
    (host.contains('.') || host.starts_with('[') || name == "localhost" || text.contains("://")).then_some(origin)
}

/// Hôte d'une origine, avec son port s'il est particulier : le nom affiché.
pub fn host_of(origin: &str) -> String {
    origin.split_once("://").map_or(origin, |(_, rest)| rest).to_owned()
}

/// Domaine enregistrable (« exemple.co.uk ») d'un hôte. `None` pour une
/// adresse IP, un nom local, ou un suffixe public (« github.io »).
fn registrable(host: &str) -> Option<String> {
    let domain = psl::domain(host.as_bytes())?;
    // Extension inconnue de la liste : on ne devine pas.
    domain.suffix().is_known().then(|| std::str::from_utf8(domain.as_bytes()).ok().map(str::to_owned))?
}

/// L'identifiant enregistré pour `saved` peut-il être proposé sur `page` ?
pub fn fit(saved: &str, page: &str) -> Fit {
    let (Some(saved), Some(page)) = (parse(saved), parse(page)) else { return Fit::None };
    if saved.origin() == page.origin() {
        return Fit::Exact;
    }
    // Entre deux adresses d'un même site : seulement en https des deux côtés,
    // et sur le même port (sur un port à part, c'est un autre service).
    if saved.scheme() != "https" || page.scheme() != "https" || saved.port_or_known_default() != page.port_or_known_default() {
        return Fit::None;
    }
    let (Some(Host::Domain(a)), Some(Host::Domain(b))) = (saved.host(), page.host()) else { return Fit::None };
    match (registrable(a), registrable(b)) {
        (Some(a), Some(b)) if a == b => Fit::Related,
        _ => Fit::None,
    }
}

/// Même site, au sens large : pour rapprocher les deux étapes d'une connexion.
pub fn same_site(a: &str, b: &str) -> bool {
    fit(a, b) != Fit::None
}

fn parse(origin: &str) -> Option<Url> {
    Url::parse(origin).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
}

/// Page sans chiffrement, hors de cet ordinateur : ce qu'on y tape se lit en chemin.
pub fn is_insecure(origin: &str) -> bool {
    let Some(url) = parse(origin) else { return true };
    let local = match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    url.scheme() == "http" && !local
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_origin_is_exact() {
        assert_eq!(fit("https://banque.fr", "https://banque.fr"), Fit::Exact);
        assert_eq!(fit("https://banque.fr", "https://banque.fr:443"), Fit::Exact);
        assert_eq!(fit("https://banque.fr", "https://BANQUE.fr"), Fit::Exact);
        assert_eq!(fit("http://localhost:3000", "http://localhost:3000"), Fit::Exact);
    }

    #[test]
    fn look_alikes_are_refused() {
        for page in [
            "https://banque.fr.pirate.net",
            "https://pirate.net/banque.fr",
            "https://banque.fr@pirate.net",
            "https://mabanque.fr",
            "https://banque-fr.com",
            "https://banque.fr.",
            "https://banque.com",
            "https://xn--bnque-9ta.fr",
            // Un « а » cyrillique.
            "https://b\u{430}nque.fr",
            "http://banque.fr",
            "https://banque.fr:8443",
            "file:///banque.fr",
            "about:blank",
            "",
        ] {
            assert_eq!(fit("https://banque.fr", page), Fit::None, "{page}");
        }
    }

    #[test]
    fn an_https_login_never_goes_to_http() {
        assert_eq!(fit("https://exemple.fr", "http://exemple.fr"), Fit::None);
        assert_eq!(fit("https://exemple.fr", "http://compte.exemple.fr"), Fit::None);
        // Ni un sous-domaine en http avec un autre, ni l'inverse.
        assert_eq!(fit("http://exemple.fr", "http://compte.exemple.fr"), Fit::None);
        assert_eq!(fit("http://exemple.fr", "https://exemple.fr"), Fit::None);
    }

    #[test]
    fn subdomains_are_related_within_one_registrable_domain() {
        assert_eq!(fit("https://exemple.fr", "https://compte.exemple.fr"), Fit::Related);
        assert_eq!(fit("https://www.exemple.co.uk", "https://login.exemple.co.uk"), Fit::Related);
        assert_eq!(fit("https://compte.exemple.fr", "https://compte.exemple.fr:8443"), Fit::None);
        // Suffixes publics : chacun chez soi.
        assert_eq!(fit("https://alice.github.io", "https://mallory.github.io"), Fit::None);
        assert_eq!(fit("https://a.co.uk", "https://b.co.uk"), Fit::None);
        assert_eq!(fit("https://github.io", "https://alice.github.io"), Fit::None);
        // Adresses IP et noms locaux : pas de « domaine ».
        assert_eq!(fit("https://192.168.1.10", "https://192.168.1.11"), Fit::None);
        assert_eq!(fit("https://10.1.1.1", "https://1.1.1.1"), Fit::None);
        assert_eq!(fit("https://nas", "https://pirate.nas"), Fit::None);
        assert_eq!(fit("https://a.intranet", "https://b.intranet"), Fit::None);
    }

    #[test]
    fn punycode_names_are_the_same_site() {
        assert_eq!(fit("https://bücher.example", "https://xn--bcher-kva.example"), Fit::Exact);
        assert_eq!(fit("https://xn--85x722f.xn--55qx5d.cn", "https://www.xn--85x722f.xn--55qx5d.cn"), Fit::Related);
        assert_eq!(fit("https://a.xn--55qx5d.cn", "https://b.xn--55qx5d.cn"), Fit::None);
    }

    #[test]
    fn typed_sites_become_origins() {
        assert_eq!(origin_from_input(" exemple.fr ").as_deref(), Some("https://exemple.fr"));
        assert_eq!(origin_from_input("exemple.fr/connexion").as_deref(), Some("https://exemple.fr"));
        assert_eq!(origin_from_input("http://routeur/").as_deref(), Some("http://routeur"));
        assert_eq!(origin_from_input("localhost:8080").as_deref(), Some("https://localhost:8080"));
        for text in ["", "exemple", "deux mots.fr", "android://abc@com.exemple/", "javascript:alert(1)"] {
            assert_eq!(origin_from_input(text), None, "{text}");
        }
    }

    #[test]
    fn plain_http_is_insecure_except_here() {
        assert!(is_insecure("http://exemple.fr"));
        assert!(is_insecure("http://192.168.1.1"));
        assert!(!is_insecure("https://exemple.fr"));
        assert!(!is_insecure("http://localhost:3000"));
        assert!(!is_insecure("http://127.0.0.1"));
        assert!(!is_insecure("http://[::1]:8080"));
    }
}
