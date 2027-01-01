//! Serveurs protégés par mot de passe (« htaccess ») : ce que dit leur
//! demande, commun aux moteurs.

use titanfox_ipc::LoginChallenge;

/// Demande d'un serveur. `url` : ce qu'il protège ; `page` : adresse de la
/// page de l'onglet ; `header` : son en-tête `WWW-Authenticate`.
pub fn challenge(url: &str, page: &str, header: &str) -> LoginChallenge {
    let parsed = url::Url::parse(url).ok();
    let server = crate::passwords::web_origin(url).unwrap_or_else(|| url.to_owned());
    let host = |url: &url::Url| url.host_str().map(str::to_ascii_lowercase);
    // Une image ou un cadre d'un autre site n'est pas la page qu'on regarde.
    let own = parsed.as_ref().and_then(host).is_some_and(|server| url::Url::parse(page).ok().as_ref().and_then(host) == Some(server));
    LoginChallenge { server, realm: realm(header), own, proxy: false, refused: false }
}

/// Nom donné par le serveur à ce qu'il protège : `realm="…"`.
fn realm(header: &str) -> String {
    let lower = header.to_ascii_lowercase();
    let Some(start) = lower.match_indices("realm").map(|(at, name)| at + name.len()).find(|at| header[*at..].trim_start().starts_with('=')) else {
        return String::new();
    };
    let value = header[start..].trim_start().trim_start_matches('=').trim_start();
    match value.strip_prefix('"') {
        Some(quoted) => {
            let (mut text, mut escaped) = (String::new(), false);
            for c in quoted.chars() {
                match c {
                    _ if escaped => {
                        text.push(c);
                        escaped = false;
                    },
                    '\\' => escaped = true,
                    '"' => break,
                    _ => text.push(c),
                }
            }
            text
        },
        None => value.split([',', ' ']).next().unwrap_or_default().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_says_what_it_protects() {
        for (header, name) in [
            ("Basic realm=\"Coulisses\"", "Coulisses"),
            ("Basic realm=\"Le \\\"terrier\\\", privé\", charset=\"UTF-8\"", "Le \"terrier\", privé"),
            ("Digest qop=\"auth\", Realm = Archives, nonce=\"a\"", "Archives"),
            ("NTLM", ""),
            ("Basic realm=\"jamais fermé", "jamais fermé"),
        ] {
            assert_eq!(realm(header), name, "{header}");
        }
    }

    #[test]
    fn only_the_page_s_own_server_is_trusted() {
        let asked = challenge("https://exemple.fr/prive/a.html", "https://exemple.fr/prive/", "Basic realm=\"x\"");
        assert!(asked.own);
        assert_eq!(asked.server, "https://exemple.fr");
        let other = challenge("https://pistage.example/i.png", "https://exemple.fr/", "Basic realm=\"x\"");
        assert!(!other.own);
        assert!(!challenge("http://exemple.fr:8080/", "", "").own);
        assert_eq!(challenge("http://exemple.fr:8080/", "", "").server, "http://exemple.fr:8080");
    }
}
