//! Catalogue des addons : un dossier versionné du dépôt GitHub de TitanFox
//! (`addons/catalogue/v1`), lu par défaut par tous les navigateurs pour
//! proposer des addons et mettre à jour ceux qui en viennent.
//!
//! `v1` est la version du format : un format incompatible aurait son propre
//! dossier, sans gêner les navigateurs déjà installés. Chaque version d'un
//! addon y a son archive, jamais modifiée ensuite.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{Addon, Origin, install};

pub const DEFAULT_URL: &str =
    "https://raw.githubusercontent.com/loicdelaunay/TitanBrowser/main/addons/catalogue/v1/index.json";

const MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;

/// Dernière version d'un addon. Les clés inconnues sont ignorées : le
/// catalogue peut s'enrichir sans casser les anciens navigateurs.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// Version de TitanFox nécessaire (vide : toutes).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub min_titanfox: String,
    /// Archive, relative à l'index.
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Catalogue {
    pub addons: Vec<Entry>,
    #[serde(skip)]
    url: String,
}

/// Compare deux versions à points (`1.10` après `1.9`).
pub fn is_newer(version: &str, than: &str) -> bool {
    let parts = |text: &str| -> Vec<u64> {
        let core = text.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or_default().to_owned();
        let mut parts: Vec<u64> = core.split('.').map(|part| part.parse().unwrap_or(0)).collect();
        while parts.last() == Some(&0) {
            parts.pop();
        }
        parts
    };
    parts(version) > parts(than)
}

/// `https`, ou l'ordinateur lui-même (mise au point d'un catalogue).
fn check_url(url: &Url) -> Result<()> {
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    if url.scheme() == "https" || (url.scheme() == "http" && local) {
        return Ok(());
    }
    bail!("l'adresse du catalogue doit commencer par https://")
}

fn get(url: &Url, limit: u64) -> Result<Vec<u8>> {
    check_url(url)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .https_only(url.scheme() == "https")
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url.as_str()).call().with_context(|| format!("{url} injoignable"))?;
    response.body_mut().with_config().limit(limit).read_to_vec().context("téléchargement interrompu")
}

impl Catalogue {
    /// Télécharge le catalogue (bloquant).
    pub fn fetch(url: &str) -> Result<Self> {
        let parsed = Url::parse(url.trim()).context("adresse du catalogue illisible")?;
        let bytes = get(&parsed, MAX_INDEX_BYTES)?;
        let mut catalogue: Self = serde_json::from_slice(&bytes).context("catalogue illisible")?;
        catalogue.url = parsed.into();
        Ok(catalogue)
    }

    fn usable<'a>(
        &'a self,
        platform: &'a str,
        titanfox: &'a str,
    ) -> impl Iterator<Item = &'a Entry> {
        let mut selected = std::collections::BTreeMap::<&str, &Entry>::new();
        for entry in &self.addons {
            if (!entry.platforms.is_empty() && !entry.platforms.iter().any(|name| name == platform))
                || is_newer(&entry.min_titanfox, titanfox)
            {
                continue;
            }
            if selected
                .get(entry.id.as_str())
                .is_none_or(|old| is_newer(&entry.version, &old.version))
            {
                selected.insert(&entry.id, entry);
            }
        }
        selected.into_values()
    }

    /// Addons qui ne sont pas encore là.
    pub fn available<'a>(&'a self, installed: &'a [Addon], platform: &'a str, titanfox: &'a str) -> Vec<&'a Entry> {
        self.usable(platform, titanfox).filter(|entry| !installed.iter().any(|addon| addon.id() == entry.id)).collect()
    }

    /// Nouvelles versions des addons livrés ou venus du catalogue. Un addon
    /// installé à la main, ou modifié sur place, n'est jamais remplacé.
    pub fn updates<'a>(&'a self, installed: &'a [Addon], platform: &'a str, titanfox: &'a str) -> Vec<&'a Entry> {
        self.usable(platform, titanfox)
            .filter(|entry| {
                installed.iter().any(|addon| {
                    addon.id() == entry.id && addon.origin != Origin::User && is_newer(&entry.version, &addon.manifest.version)
                })
            })
            .collect()
    }

    /// Télécharge, vérifie et installe un addon (bloquant).
    pub fn install(&self, entry: &Entry, data_dir: &Path) -> Result<Addon> {
        let base = Url::parse(&self.url).context("adresse du catalogue illisible")?;
        let url = base.join(&entry.file).context("adresse de l'archive illisible")?;
        if url.origin() != base.origin() {
            bail!("l'archive n'est pas à côté du catalogue");
        }
        let bytes = get(&url, MAX_ARCHIVE_BYTES)?;
        if !digest(&bytes).eq_ignore_ascii_case(&entry.sha256) {
            bail!("archive différente de celle du catalogue");
        }
        install::install_archive(data_dir, &bytes, &entry.id, &entry.version)
    }

    /// Met à jour ce qui peut l'être ; renvoie les addons changés.
    pub fn update_all(&self, installed: &[Addon], data_dir: &Path, platform: &str, titanfox: &str) -> Vec<Result<Addon>> {
        self.updates(installed, platform, titanfox)
            .into_iter()
            .map(|entry| self.install(entry, data_dir).with_context(|| format!("addon {}", entry.name)))
            .collect()
    }
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;

    use super::*;

    /// Petit serveur de fichiers, sur l'ordinateur lui-même.
    fn serve(files: HashMap<String, Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buffer = [0u8; 4096];
                let length = stream.read(&mut buffer).unwrap_or(0);
                let path = String::from_utf8_lossy(&buffer[..length]).split(' ').nth(1).unwrap_or_default().to_owned();
                let (status, body) = files.get(&path).map_or(("404 Not Found", &[][..]), |body| ("200 OK", body.as_slice()));
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(body);
            }
        });
        format!("http://{address}/v1/index.json")
    }

    fn archive(id: &str, version: &str) -> Vec<u8> {
        crate::install::pack(&[("addon.json".into(), format!(r#"{{"id":"{id}","name":"{id}","version":"{version}"}}"#).into_bytes())]).unwrap()
    }

    fn catalogue(entries: &[(&str, &str, &str)]) -> Catalogue {
        let mut files = HashMap::new();
        let mut addons = Vec::new();
        for (id, version, min) in entries {
            let bytes = archive(id, version);
            addons.push(Entry {
                id: (*id).into(),
                name: (*id).into(),
                version: (*version).into(),
                min_titanfox: (*min).into(),
                file: format!("{id}/{version}.zip"),
                sha256: digest(&bytes),
                ..Entry::default()
            });
            files.insert(format!("/v1/{id}/{version}.zip"), bytes);
        }
        files.insert("/v1/index.json".into(), serde_json::to_vec(&serde_json::json!({ "addons": addons, "nouveau": 1 })).unwrap());
        Catalogue::fetch(&serve(files)).unwrap()
    }

    fn data() -> PathBuf {
        std::env::temp_dir().join(format!("titanfox-catalogue-{}", crate::secret()))
    }

    #[test]
    fn newest_compatible_version_is_offered_once() {
        let index = catalogue(&[
            ("test", "1.0", "0.5.17"),
            ("test", "2.0", "0.5.37"),
            ("test", "1.1", "0.5.36"),
        ]);
        for (browser, expected) in [("0.5.35", "1.0"), ("0.5.36", "1.1"), ("0.5.37", "2.0")] {
            let entries = index.available(&[], "windows", browser);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].version, expected);
        }
    }

    #[test]
    fn versions_are_compared_by_number() {
        for (newer, older) in [("1.10", "1.9"), ("1.0.1", "1.0"), ("2", "1.99"), ("v0.5.17", "0.5.16")] {
            assert!(is_newer(newer, older) && !is_newer(older, newer), "{newer} {older}");
        }
        assert!(!is_newer("1.0", "1") && !is_newer("", "0.5"));
    }

    #[test]
    fn addons_are_proposed_installed_and_updated() {
        let dir = data();
        let first = catalogue(&[("essai", "1.0", ""), ("futur", "1.0", "99.0")]);
        let installed = crate::load(&dir).0;
        let names: Vec<_> = first.available(&installed, "windows", "0.5.17").iter().map(|e| e.id.clone()).collect();
        assert_eq!(names, ["essai"], "pas celui qui demande un TitanFox plus récent");
        let addon = first.install(&first.addons[0], &dir).unwrap();
        assert_eq!((addon.manifest.version.as_str(), addon.origin), ("1.0", Origin::Catalogue));

        let second = catalogue(&[("essai", "1.1", "")]);
        let installed = crate::load(&dir).0;
        assert!(second.available(&installed, "windows", "0.5.17").is_empty());
        let updated = second.update_all(&installed, &dir, "windows", "0.5.17");
        assert_eq!(updated[0].as_ref().unwrap().manifest.version, "1.1");
        assert!(second.updates(&crate::load(&dir).0, "windows", "0.5.17").is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hand_made_changes_are_never_replaced() {
        let dir = data();
        let first = catalogue(&[("essai", "1.0", "")]);
        first.install(&first.addons[0], &dir).unwrap();
        let file = crate::user_dir(&dir).join("essai/addon.json");
        fs::write(&file, fs::read_to_string(&file).unwrap().replace(r#""name":"essai""#, r#""name":"à moi""#)).unwrap();
        let installed = crate::load(&dir).0;
        assert_eq!(installed.iter().find(|a| a.id() == "essai").unwrap().origin, Origin::User);
        assert!(catalogue(&[("essai", "2.0", "")]).updates(&installed, "windows", "0.5.17").is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn altered_or_misplaced_archives_are_refused() {
        let dir = data();
        let mut bad = catalogue(&[("essai", "1.0", "")]);
        bad.addons[0].sha256 = "0".repeat(64);
        assert!(bad.install(&bad.addons[0], &dir).is_err());
        // Archive d'un autre addon, ou d'une autre version que celle annoncée.
        let mut wrong = catalogue(&[("essai", "1.0", "")]);
        wrong.addons[0].id = "youtube-music".into();
        assert!(wrong.install(&wrong.addons[0], &dir).is_err());
        let mut away = catalogue(&[("essai", "1.0", "")]);
        away.addons[0].file = "https://pirate.test/essai.zip".into();
        assert!(away.install(&away.addons[0], &dir).is_err());
        assert!(Catalogue::fetch("http://exemple.test/index.json").is_err(), "https obligatoire");
        assert!(!crate::user_dir(&dir).join("essai").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_newer_bundled_version_replaces_the_downloaded_one() {
        let dir = data();
        let version = |dir: &Path| crate::load(dir).0.into_iter().find(|a| a.id() == "youtube-music").unwrap();
        let newer = catalogue(&[("youtube-music", "99.0", "")]);
        newer.install(&newer.addons[0], &dir).unwrap();
        assert_eq!((version(&dir).manifest.version.as_str(), version(&dir).origin), ("99.0", Origin::Catalogue));
        let older = catalogue(&[("youtube-music", "0.1", "")]);
        older.install(&older.addons[0], &dir).unwrap();
        assert_eq!(version(&dir).origin, Origin::Builtin);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Le catalogue du dépôt : archives intactes, et dernière version des
    /// addons livrés identique à leur dossier.
    #[test]
    fn the_published_catalogue_matches_the_sources() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons");
        let folder = root.join("catalogue/v1");
        let index: Catalogue = serde_json::from_str(&fs::read_to_string(folder.join("index.json")).unwrap()).unwrap();
        for entry in &index.addons {
            let bytes = fs::read(folder.join(&entry.file)).unwrap();
            assert_eq!(digest(&bytes), entry.sha256, "{}", entry.file);
            if index
                .addons
                .iter()
                .any(|other| other.id == entry.id && is_newer(&other.version, &entry.version))
            {
                continue;
            }
            // Git peut changer les fins de ligne sous Windows.
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
            for (name, content) in crate::install::read_zip(&bytes).unwrap() {
                let source = fs::read(root.join(&entry.id).join(&name)).unwrap();
                assert_eq!(text(&source), text(&content), "{} {} : relancer l'exemple « catalogue »", entry.id, name.display());
            }
        }
        for addon in crate::builtin::all() {
            let entry = index.usable("windows", "999.0").find(|entry| entry.id == addon.id()).expect("addon livré absent du catalogue");
            assert_eq!(entry.version, addon.manifest.version);
        }
    }
}
