//! DNS sur HTTPS (RFC 8484).

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::dns::{self, Answer};

/// Adresses des services proposés : les trouver ne doit pas passer par le DNS
/// du système, justement évité.
const KNOWN: &[(&str, &[&str])] = &[
    ("cloudflare-dns.com", &["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111"]),
    ("security.cloudflare-dns.com", &["1.1.1.2", "1.0.0.2"]),
    ("dns.quad9.net", &["9.9.9.9", "149.112.112.112", "2620:fe::fe"]),
    ("dns.adguard-dns.com", &["94.140.14.14", "94.140.15.15"]),
    ("dns.google", &["8.8.8.8", "8.8.4.4", "2001:4860:4860::8888"]),
    ("ns0.fdn.fr", &["80.67.169.12", "2001:910:800::12"]),
];

#[derive(Debug, Default)]
struct Bootstrap(DefaultResolver);

impl Resolver for Bootstrap {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let known = KNOWN.iter().find(|(name, _)| uri.host() == Some(name)).map(|(_, addresses)| *addresses);
        let Some(addresses) = known else { return self.0.resolve(uri, config, timeout) };
        let port = uri.port_u16().unwrap_or(443);
        let mut out = self.empty();
        for address in addresses.iter().filter_map(|text| text.parse::<IpAddr>().ok()) {
            out.push(SocketAddr::new(address, port));
        }
        Ok(out)
    }
}

/// Demande les adresses d'un nom à un service. Les connexions restent
/// ouvertes d'une demande à l'autre.
pub fn lookup() -> impl Fn(&str, &str) -> io::Result<Answer> + Send + Sync {
    // `proxy(None)` : le relais est lui-même le proxy annoncé au reste de TitanFox.
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        // Autorités du système : celle d'une entreprise ou d'un antivirus qui
        // inspecte les connexions y figure.
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Bootstrap::default());
    // Une panne ne doit pas coûter 5 secondes à chaque nom de la page.
    let failed: Mutex<Option<std::time::Instant>> = Mutex::default();
    move |url, name| {
        if dns::query(name, dns::A).is_none() {
            return Err(io::Error::other("nom impossible"));
        }
        let pause = || failed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if pause().is_some_and(|since| since.elapsed() < Duration::from_secs(10)) {
            return Err(io::Error::other("service injoignable il y a un instant"));
        }
        let ask = |kind| -> io::Result<Answer> {
            let question = dns::query(name, kind).ok_or_else(|| io::Error::other("nom impossible"))?;
            let mut reply = agent
                .post(url)
                .header("Content-Type", "application/dns-message")
                .header("Accept", "application/dns-message")
                .send(&question[..])
                .map_err(io::Error::other)?;
            let body = reply.body_mut().with_config().limit(64 * 1024).read_to_vec().map_err(io::Error::other)?;
            dns::parse(&body).ok_or_else(|| io::Error::other("réponse illisible"))
        };
        // Les deux familles en même temps ; une seule suffit.
        let (four, six) = std::thread::scope(|scope| {
            let six = scope.spawn(|| ask(dns::AAAA));
            (ask(dns::A), six.join().unwrap_or_else(|_| Err(io::Error::other("demande interrompue"))))
        });
        match (four, six) {
            (Ok(mut four), Ok(six)) => {
                if !six.addresses.is_empty() {
                    four.ttl = if four.addresses.is_empty() { six.ttl } else { four.ttl.min(six.ttl) };
                    four.missing = false;
                    four.addresses.extend(six.addresses);
                }
                *pause() = None;
                Ok(four)
            },
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
            (Err(error), Err(_)) => {
                *pause() = Some(std::time::Instant::now());
                Err(error)
            },
        }
    }
}
