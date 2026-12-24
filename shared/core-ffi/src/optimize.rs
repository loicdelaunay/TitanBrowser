//! Optimisation réseau pour Android, avec le client de l'ordinateur
//! (`titanfox-optimize`) : images réduites par le serveur de synchronisation
//! de l'utilisateur. Les pages elles-mêmes se chargent toujours en direct :
//! la WebView interdit de lui rendre une redirection.

use std::path::PathBuf;
use std::sync::Arc;

use titanfox_optimize::{Cache, Config, Kind, Optimizer, Request, Trouble};

use crate::{Result, credentials};

/// Pourquoi l'optimisation est à l'arrêt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OptimizeTrouble {
    /// Le serveur ne répond pas : nouvel essai dans une minute.
    Unreachable,
    /// Serveur trop ancien.
    Unsupported,
    /// Fonction coupée par l'administrateur.
    Disabled,
    /// Volume du jour atteint.
    Quota,
    /// Compte déconnecté.
    SignedOut,
}

/// Image rendue par le serveur.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct OptimizedImage {
    /// Type annoncé, sans ses paramètres (« image/webp »).
    pub mime: String,
    pub body: Vec<u8>,
}

/// Octets que les sites auraient envoyés, et octets reçus.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct OptimizeSavings {
    pub original: u64,
    pub received: u64,
}

/// Client de l'optimisation : appelé depuis les fils réseau de la WebView.
#[derive(uniffi::Object)]
pub struct ImageOptimizer {
    optimizer: Arc<Optimizer>,
    cache: PathBuf,
}

#[uniffi::export]
impl ImageOptimizer {
    /// `cache_dir` : dossier des images déjà reçues.
    #[uniffi::constructor]
    pub fn new(cache_dir: String) -> Arc<Self> {
        let cache = PathBuf::from(cache_dir);
        Arc::new(Self { optimizer: Optimizer::new(Some(cache.clone())), cache })
    }

    /// Active l'optimisation avec le compte de synchronisation, ou la coupe
    /// (`None`). `quality` : 10 à 90 ; `max_width` : largeur au-delà de
    /// laquelle une image est réduite (0 : jamais).
    pub fn configure(&self, credentials_json: Option<String>, quality: u8, max_width: u32) -> Result<()> {
        let account = credentials_json.as_deref().map(credentials).transpose().inspect_err(|_| self.optimizer.configure(None))?;
        self.optimizer.configure(account.map(|account| Config {
            server: account.server.trim_end_matches('/').to_owned(),
            token: account.token,
            quality,
            max_width,
            documents: false,
        }));
        Ok(())
    }

    /// Cette image vaut-elle d'être demandée au serveur ? Réponse immédiate.
    pub fn wants(&self, url: String) -> bool {
        self.optimizer.wants(&url, Kind::Image)
    }

    /// Demande l'image et attend la réponse ; `None` : à charger en direct.
    pub fn fetch(&self, url: String, user_agent: String, accept_language: String, referer: Option<String>) -> Option<OptimizedImage> {
        let request = Request { url, user_agent, accept_language, referer, origin: None };
        let reply = self.optimizer.fetch(Kind::Image, &request)?;
        let mime = reply.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map_or("", |(_, value)| value);
        let mime = mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        Some(OptimizedImage { mime, body: reply.body })
    }

    /// Pourquoi rien n'est demandé au serveur en ce moment (`None` : tout va bien).
    pub fn trouble(&self) -> Option<OptimizeTrouble> {
        self.optimizer.trouble().map(|trouble| match trouble {
            Trouble::Unreachable => OptimizeTrouble::Unreachable,
            Trouble::Unsupported => OptimizeTrouble::Unsupported,
            Trouble::Disabled => OptimizeTrouble::Disabled,
            Trouble::Quota => OptimizeTrouble::Quota,
            Trouble::SignedOut => OptimizeTrouble::SignedOut,
        })
    }

    /// Économies depuis le dernier appel.
    pub fn take_savings(&self) -> OptimizeSavings {
        let savings = self.optimizer.take_savings();
        OptimizeSavings { original: savings.original, received: savings.received }
    }

    /// Oublie les images gardées (« Effacer les données des sites »).
    pub fn clear_cache(&self) {
        Cache::new(self.cache.clone()).clear();
    }
}

/// Ces deux hôtes sont-ils du même site (« img.exemple.fr » et
/// « www.exemple.fr », mais pas « a.github.io » et « b.github.io ») ? Une
/// image d'un autre site est tierce : ses cookies suivent d'autres règles.
#[uniffi::export]
pub fn same_site(first: String, second: String) -> bool {
    let (first, second) = (first.to_ascii_lowercase(), second.to_ascii_lowercase());
    let named = |host: &str| !host.contains(':') && host.parse::<std::net::IpAddr>().is_err();
    first == second || (named(&first) && named(&second) && psl::domain_str(&first).is_some_and(|site| psl::domain_str(&second) == Some(site)))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// Serveur d'essai : rend tour à tour les réponses données.
    fn server(replies: Vec<(u16, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (status, body) in replies {
                let Ok((mut stream, _)) = listener.accept() else { return };
                // La demande tient en un ou deux paquets : lue jusqu'à la fin de son JSON.
                let (mut seen, mut chunk) = (Vec::new(), [0; 4096]);
                while !seen.ends_with(b"}") {
                    let read = stream.read(&mut chunk).unwrap();
                    seen.extend_from_slice(&chunk[..read]);
                }
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/vnd.titanfox.optimized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(&[head.as_bytes(), &body].concat()).unwrap();
            }
        });
        address
    }

    fn account(server: &str) -> Option<String> {
        Some(format!(r#"{{"server":"{server}/","login":"moi","accountId":"a","deviceId":"d","token":"jeton","master":""}}"#))
    }

    fn fetch(optimizer: &ImageOptimizer, url: &str) -> Option<OptimizedImage> {
        optimizer.fetch(url.into(), "Essai".into(), "fr".into(), None)
    }

    #[test]
    fn an_image_comes_with_its_type_and_savings() {
        let head = br#"{"status":200,"headers":[["content-type","Image/SVG+xml; charset=utf-8"]],"originalSize":5000,"location":null}"#;
        let frame = [&[0][..], &(head.len() as u32).to_be_bytes(), head, b"<svg/>"].concat();
        let size = frame.len() as u64;
        let dir = std::env::temp_dir().join(format!("titanfox-images-{}", std::process::id()));
        let optimizer = ImageOptimizer::new(dir.to_string_lossy().into_owned());
        let url = "https://exemple.fr/logo";
        assert!(!optimizer.wants(url.into()), "rien n'est demandé sans réglage");
        optimizer.configure(account(&server(vec![(200, frame)])), 60, 0).unwrap();
        assert!(optimizer.wants(url.into()));
        let image = OptimizedImage { mime: "image/svg+xml".into(), body: b"<svg/>".to_vec() };
        assert_eq!(fetch(&optimizer, url), Some(image));
        assert_eq!(optimizer.take_savings(), OptimizeSavings { original: 5000, received: size });
        // Le serveur n'a plus rien à répondre : la seconde vient du cache, puis plus rien.
        assert!(fetch(&optimizer, url).is_some());
        optimizer.clear_cache();
        assert!(fetch(&optimizer, url).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sites_follow_the_public_suffix_list() {
        let same = |a: &str, b: &str| same_site(a.into(), b.into());
        assert!(same("www.exemple.fr", "IMG.exemple.fr") && same("localhost", "localhost") && same("m.site.co.uk", "site.co.uk"));
        assert!(!same("a.github.io", "b.github.io") && !same("a.co.uk", "b.co.uk") && !same("8.8.8.8", "1.1.8.8") && !same("exemple.fr", "exemple.org"));
    }

    #[test]
    fn a_refusing_server_says_why_and_no_account_means_off() {
        let dir = std::env::temp_dir().join(format!("titanfox-images-refus-{}", std::process::id()));
        let optimizer = ImageOptimizer::new(dir.to_string_lossy().into_owned());
        optimizer.configure(account(&server(vec![(403, b"{}".to_vec())])), 60, 0).unwrap();
        assert!(fetch(&optimizer, "https://exemple.fr/a.jpg").is_none());
        assert_eq!(optimizer.trouble(), Some(OptimizeTrouble::Disabled));
        assert!(!optimizer.wants("https://exemple.fr/a.jpg".into()));
        optimizer.configure(None, 60, 0).unwrap();
        assert_eq!(optimizer.trouble(), None);
        optimizer.configure(account("https://sync.exemple.fr"), 60, 0).unwrap();
        assert!(optimizer.wants("https://exemple.fr/a.jpg".into()));
        assert!(optimizer.configure(Some("{".into()), 60, 0).is_err());
        assert!(!optimizer.wants("https://exemple.fr/a.jpg".into()), "connexion illisible : optimisation coupée");
    }
}
