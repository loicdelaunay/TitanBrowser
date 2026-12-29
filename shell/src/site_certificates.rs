//! Certificats refusés par le système, mais acceptés par l'utilisateur pour un
//! site (box, NAS, serveur personnel). L'accord vaut pour ce serveur et ce
//! certificat précis : un autre fait revenir l'avertissement. Gardé 30 jours
//! sur l'ordinateur, comme sur Android ; en navigation privée, jusqu'à la
//! fermeture de la fenêtre.
//!
//! WebView2 a son propre avertissement ; ce module sert à WebKit.

use std::collections::BTreeMap;
use std::path::PathBuf;

const KEEP_SECS: u64 = 30 * 24 * 3600;

/// `serveur` : « hôte:port » ; `empreinte` : SHA-256 du certificat, en hexadécimal.
pub fn key(server: &str, fingerprint: &str) -> String {
    format!("{} {fingerprint}", server.to_ascii_lowercase())
}

/// « hôte:port » d'une adresse en https.
pub fn server_of(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok().filter(|url| url.scheme() == "https")?;
    Some(format!("{}:{}", url.host_str()?.trim_matches(['[', ']']), url.port_or_known_default()?))
}

/// Accords donnés, avec leur date de fin.
#[derive(Default)]
pub struct Accepted {
    until: BTreeMap<String, u64>,
    /// `None` : rien n'est écrit (navigation privée).
    file: Option<PathBuf>,
}

impl Accepted {
    pub fn load(file: Option<PathBuf>, now: u64) -> Self {
        let saved = file.as_ref().and_then(|file| std::fs::read(file).ok());
        let mut until: BTreeMap<String, u64> = saved.and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default();
        until.retain(|_, end| *end > now);
        Self { until, file }
    }

    pub fn allows(&self, server: &str, fingerprint: &str, now: u64) -> bool {
        self.until.get(&key(server, fingerprint)).is_some_and(|end| *end > now)
    }

    /// Un certificat refusé a été accepté pour ce serveur ?
    pub fn covers(&self, server: &str, now: u64) -> bool {
        let start = key(server, "");
        self.until.iter().any(|(key, end)| *end > now && key.starts_with(&start))
    }

    pub fn accept(&mut self, server: &str, fingerprint: &str, now: u64) {
        self.until.insert(key(server, fingerprint), now + KEEP_SECS);
        self.save();
    }

    pub fn forget(&mut self, server: &str) {
        let start = key(server, "");
        self.until.retain(|key, _| !key.starts_with(&start));
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let written = serde_json::to_vec(&self.until).map_err(std::io::Error::other).and_then(|json| std::fs::write(file, json));
        if let Err(error) = written {
            log::warn!("certificats acceptés : {error}");
        }
    }
}

/// Ce qui ne va pas, d'après le code d'erreur de Foundation ; `None` : pas une
/// erreur de certificat, ou une que l'utilisateur ne peut pas accepter.
pub fn explain(code: isize) -> Option<&'static str> {
    Some(match code {
        -1201 => "Son certificat a expiré.",
        -1202 => "Son certificat n'est pas reconnu : il est au nom d'un autre site, ou signé par le serveur lui-même.",
        -1203 => "Son certificat n'est pas signé par une autorité reconnue, ce qui est courant pour une box ou un serveur personnel.",
        -1204 => "Son certificat n'est pas encore valable. Vérifiez la date de l'ordinateur.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agreement_is_for_one_server_and_one_certificate() {
        let file = std::env::temp_dir().join(format!("titanfox-certificats-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut accepted = Accepted::load(Some(file.clone()), 100);
        accepted.accept("NAS.local:5001", "abcd", 100);
        assert!(accepted.allows("nas.local:5001", "abcd", 100));
        assert!(!accepted.allows("nas.local:5001", "autre", 100), "autre certificat");
        assert!(!accepted.allows("nas.local:443", "abcd", 100), "autre port");
        assert!(accepted.covers("nas.local:5001", 100) && !accepted.covers("nas.local:50", 100));
        // Retenu d'un lancement à l'autre, pendant 30 jours.
        assert!(Accepted::load(Some(file.clone()), 200).allows("nas.local:5001", "abcd", 200));
        assert!(!Accepted::load(Some(file.clone()), 100 + KEEP_SECS).covers("nas.local:5001", 100 + KEEP_SECS));
        accepted.forget("nas.local:5001");
        assert!(!Accepted::load(Some(file.clone()), 200).covers("nas.local:5001", 200));
        // En navigation privée, rien n'est écrit.
        let _ = std::fs::remove_file(&file);
        let mut private = Accepted::load(None, 0);
        private.accept("nas.local:443", "abcd", 0);
        assert!(private.allows("nas.local:443", "abcd", 1) && !file.exists());
    }

    #[test]
    fn servers_and_errors_are_named() {
        assert_eq!(server_of("https://nas.local/a").as_deref(), Some("nas.local:443"));
        assert_eq!(server_of("https://[::1]:8443/").as_deref(), Some("::1:8443"));
        assert_eq!(server_of("http://nas.local/"), None);
        assert!(explain(-1203).is_some());
        // Pas de réseau, ou connexion chiffrée impossible : rien à accepter.
        assert!(explain(-1009).is_none() && explain(-1200).is_none());
    }
}
