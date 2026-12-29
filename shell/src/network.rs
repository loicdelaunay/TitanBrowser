//! DNS chiffré et proxy de l'utilisateur, par le relais local de
//! `titanfox-relay`. Le relais ne démarre que si l'un des deux est choisi ;
//! il est commun à toutes les fenêtres.
//!
//! Le moteur passe par lui dès qu'il redémarre avec son port. Les requêtes de
//! TitanFox lui-même (téléchargements, listes, mises à jour) le suivent par
//! les variables d'environnement habituelles, posées au lancement.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use titanfox_relay::{Config, DnsMode, Relay, Upstream, UpstreamKind};

/// Services de DNS chiffré proposés : nom, adresse, ce qui les distingue.
pub const PROVIDERS: &[(&str, &str, &str)] = &[
    ("Cloudflare", "https://cloudflare-dns.com/dns-query", "Rapide, ne garde pas les adresses."),
    ("Quad9", "https://dns.quad9.net/dns-query", "Association suisse ; bloque les sites malveillants connus."),
    ("FDN", "https://ns0.fdn.fr/dns-query", "Association française, sans filtrage."),
    ("AdGuard", "https://dns.adguard-dns.com/dns-query", "Bloque aussi des publicités et des pisteurs."),
    ("Google", "https://dns.google/dns-query", "Rapide ; garde des journaux temporaires."),
];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    System,
    Manual,
}

/// Réglages propres à cet ordinateur : ils ne sont pas synchronisés.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub dns: DnsMode,
    /// Adresse du service (voir [`PROVIDERS`]), ou celle de l'utilisateur.
    pub doh_url: String,
    pub proxy: ProxyMode,
    pub proxy_kind: UpstreamKind,
    /// « hôte:port ».
    pub proxy_address: String,
    /// Sites joints sans le proxy, séparés par des virgules ou des espaces.
    pub proxy_bypass: String,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            dns: DnsMode::Off,
            doh_url: PROVIDERS[0].1.to_owned(),
            proxy: ProxyMode::System,
            proxy_kind: UpstreamKind::Http,
            proxy_address: String::new(),
            proxy_bypass: String::new(),
        }
    }
}

impl NetworkSettings {
    /// Le moteur doit-il passer par le relais ? Un réglage incomplet n'a pas d'effet.
    pub fn active(&self) -> bool {
        (self.dns != DnsMode::Off && valid_doh(&self.doh_url)) || self.upstream().is_some()
    }

    fn upstream(&self) -> Option<Upstream> {
        (self.proxy == ProxyMode::Manual).then(|| parse_address(&self.proxy_address, self.proxy_kind)).flatten()
    }

    fn config(&self) -> Config {
        let dns = if valid_doh(&self.doh_url) { self.dns } else { DnsMode::Off };
        Config {
            dns,
            doh_url: self.doh_url.trim().to_owned(),
            // Sans cela, le DNS chiffré ferait oublier le proxy du système.
            upstream: if self.proxy == ProxyMode::Manual { self.upstream() } else { system_proxy() },
            bypass: self.proxy_bypass.split([',', ' ', ';', '\n']).filter(|word| !word.is_empty()).map(str::to_owned).collect(),
        }
    }
}

pub fn valid_doh(address: &str) -> bool {
    url::Url::parse(address.trim()).is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some())
}

/// « hôte:port », avec ou sans « http:// » devant.
pub fn parse_address(text: &str, kind: UpstreamKind) -> Option<Upstream> {
    let text = text.trim().trim_end_matches('/');
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let (host, port) = text.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let port = port.parse().ok().filter(|port| *port != 0)?;
    (!host.is_empty() && !host.contains(['/', '@', ' '])).then(|| Upstream { kind, host: host.to_owned(), port })
}

/// Option de démarrage du moteur, suivie du port : « relay=49152 ».
pub const ENGINE_FLAG: &str = "relay";

/// Options du moteur, avec le port du relais à la place de son nom.
pub fn engine_flags(settings: &crate::settings::Settings) -> String {
    let flags = settings.engine_flags_env();
    match port(&settings.network) {
        Some(port) => flags.replace(ENGINE_FLAG, &format!("{ENGINE_FLAG}={port}")),
        None => flags,
    }
}

static RELAY: Mutex<Option<Relay>> = Mutex::new(None);

/// Applique les réglages : démarre le relais s'il devient utile, ou lui donne
/// ses nouvelles consignes. Il reste en marche une fois inutile, pour les
/// moteurs qui ne se sont pas encore relancés.
pub fn apply(settings: &NetworkSettings) {
    let mut relay = RELAY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &*relay {
        Some(relay) => relay.configure(settings.config()),
        None if settings.active() => match Relay::start(settings.config()) {
            Ok(started) => {
                log::info!("relais réseau : 127.0.0.1:{}", started.port());
                *relay = Some(started);
            },
            Err(error) => log::error!("relais réseau : {error}"),
        },
        None => {},
    }
}

/// Port du relais pour le moteur, si les réglages l'emploient.
pub fn port(settings: &NetworkSettings) -> Option<u16> {
    settings.active().then(|| RELAY.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(Relay::port)).flatten()
}

/// Au lancement, avant tout autre fil : le relais, et les variables que
/// lisent les requêtes de TitanFox et ses outils (yt-dlp).
pub fn start(settings: &NetworkSettings) {
    apply(settings);
    if let Some(port) = port(settings) {
        let address = format!("http://127.0.0.1:{port}");
        // SAFETY: appelé au début de `main`, aucun autre fil ne lit
        // l'environnement (ceux du relais n'y touchent pas).
        unsafe {
            for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
                std::env::set_var(name, &address);
            }
            std::env::set_var("NO_PROXY", "localhost,127.0.0.1,::1");
        }
    }
}

/// Proxy réglé dans le système, s'il est simple (adresse fixe).
fn system_proxy() -> Option<Upstream> {
    #[cfg(windows)]
    {
        let key = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
        if key.get_u32("ProxyEnable").ok()? == 0 {
            return None;
        }
        windows_proxy(&key.get_string("ProxyServer").ok()?)
    }
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("/usr/sbin/scutil").arg("--proxy").output().ok()?;
        mac_proxy(&String::from_utf8_lossy(&output.stdout))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

/// « hôte:port », ou « http=…;https=…;socks=… ».
#[cfg(any(windows, test))]
fn windows_proxy(server: &str) -> Option<Upstream> {
    if !server.contains('=') {
        return parse_address(server, UpstreamKind::Http);
    }
    let of = |name: &str| server.split(';').find_map(|part| part.trim().strip_prefix(name)?.strip_prefix('='));
    of("https")
        .or_else(|| of("http"))
        .and_then(|address| parse_address(address, UpstreamKind::Http))
        .or_else(|| parse_address(of("socks")?, UpstreamKind::Socks5))
}

/// Sortie de `scutil --proxy`.
#[cfg(any(target_os = "macos", test))]
fn mac_proxy(text: &str) -> Option<Upstream> {
    let value = |name: &str| text.lines().find_map(|line| line.split_once(" : ").filter(|(key, _)| key.trim() == name).map(|(_, value)| value.trim()));
    [("HTTPS", UpstreamKind::Http), ("HTTP", UpstreamKind::Http), ("SOCKS", UpstreamKind::Socks5)].into_iter().find_map(|(name, kind)| {
        (value(&format!("{name}Enable")) == Some("1"))
            .then(|| parse_address(&format!("{}:{}", value(&format!("{name}Proxy"))?, value(&format!("{name}Port"))?), kind))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_setting_changes_nothing() {
        let mut settings = NetworkSettings::default();
        assert!(!settings.active());
        settings.proxy = ProxyMode::Manual;
        assert!(!settings.active(), "proxy sans adresse");
        settings.proxy_address = "http://proxy.exemple.fr:3128/".into();
        assert!(settings.active());
        assert_eq!(settings.upstream().unwrap().host, "proxy.exemple.fr");
        let mut settings = NetworkSettings { dns: DnsMode::Auto, ..NetworkSettings::default() };
        assert!(settings.active());
        settings.doh_url = "http://pas-chiffre.fr/".into();
        assert!(!settings.active());
        for bad in ["", "exemple.fr", "exemple.fr:0", "a b:1", "moi:secret@exemple.fr:80"] {
            assert_eq!(parse_address(bad, UpstreamKind::Http), None, "{bad}");
        }
        assert_eq!(parse_address("[::1]:8080", UpstreamKind::Http).unwrap().host, "::1");
    }

    #[test]
    fn the_system_proxy_is_read() {
        let http = |host: &str, port| Some(Upstream { kind: UpstreamKind::Http, host: host.into(), port });
        assert_eq!(windows_proxy("proxy:8080"), http("proxy", 8080));
        assert_eq!(windows_proxy("http=un:1;https=deux:2"), http("deux", 2));
        assert_eq!(windows_proxy("socks=trois:3").unwrap().kind, UpstreamKind::Socks5);
        let text = "<dictionary> {\n  HTTPSEnable : 1\n  HTTPSPort : 3128\n  HTTPSProxy : proxy.exemple.fr\n  SOCKSEnable : 0\n}\n";
        assert_eq!(mac_proxy(text), http("proxy.exemple.fr", 3128));
        assert_eq!(mac_proxy("<dictionary> {\n  HTTPEnable : 0\n}"), None);
    }
}
