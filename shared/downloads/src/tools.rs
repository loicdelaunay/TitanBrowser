//! Outils des médias, téléchargés à la première utilisation (≈ 100 Mo) :
//!
//! - **ffmpeg** et **deno** (moteur JavaScript demandé par yt-dlp) : versions
//!   fixes, empreintes écrites ici ; paquets publiés sur pypi.org ;
//! - **yt-dlp** : dernière version de ses auteurs, vérifiée avec leur liste
//!   d'empreintes et cherchée au plus une fois par jour. Il suit les
//!   changements des sites : une version figée cesserait vite de marcher.
//!
//! `TITANFOX_MEDIA_TOOLS` : dossier d'outils déjà installés (essais).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::lock;

const EXE: &str = std::env::consts::EXE_SUFFIX;
const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const DAY: Duration = Duration::from_secs(24 * 3600);
/// Au-delà, ce n'est pas le fichier attendu.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Programme rangé dans un paquet (`.whl`, un zip) à l'empreinte connue.
struct Package {
    name: &'static str,
    version: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
}

/// Paquets et nom de yt-dlp pour ce système ; `None` : non pris en charge.
fn packages() -> Option<([Package; 2], &'static str)> {
    let make = |ffmpeg: (&'static str, &'static str, u64), deno: (&'static str, &'static str, u64)| {
        [
            Package { name: "ffmpeg", version: "0.8.2", url: ffmpeg.0, sha256: ffmpeg.1, bytes: ffmpeg.2 },
            Package { name: "deno", version: "2.9.10", url: deno.0, sha256: deno.1, bytes: deno.2 },
        ]
    };
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some((
            make(
                (
                    "https://files.pythonhosted.org/packages/d9/07/73b19acba7237928a8199c5526d9370b842bf51db457c4cbe835d7d2b9cd/imageio_ffmpeg-0.8.2-py3-none-win_amd64.whl",
                    "c5d528e1daa9c17c71d7a600c31e1a0983ca739a20dd014159b2b7431b0b1ea7",
                    38893844,
                ),
                (
                    "https://files.pythonhosted.org/packages/3a/c6/b5170c7e5b9dc6953bd2eaa3d0ddbf1225ae1ec4edefee79eb86a98c14fd/deno-2.9.10-py3-none-win_amd64.whl",
                    "d3adbccdb1e5e33d3ba738f75ae9ad690957dd82da461510a87cee5131042b66",
                    43116278,
                ),
            ),
            "yt-dlp.exe",
        )),
        ("macos", "aarch64") => Some((
            make(
                (
                    "https://files.pythonhosted.org/packages/dc/4d/6dd3d55215c69761ffcdd5042ac761cc8b70f2777f363e0e7850336523d0/imageio_ffmpeg-0.8.2-py3-none-macosx_12_0_arm64.whl",
                    "113f7c0b6ea4bbc67005ddb0d8b63ed27a35b01c13c79ea9c459442f627aa4f3",
                    22625837,
                ),
                (
                    "https://files.pythonhosted.org/packages/e5/d7/ab82fc094f40477c2cbb641406dc32ecbff5edd6800c9674d62e725de975/deno-2.9.10-py3-none-macosx_11_0_arm64.whl",
                    "20287722931cebd2c08783ae781fb798d54a96b8d0d982e732e6aa609ae8a3fb",
                    39618823,
                ),
            ),
            "yt-dlp_macos",
        )),
        ("linux", "x86_64") => Some((
            make(
                (
                    "https://files.pythonhosted.org/packages/5d/14/3b70aad546d18016d41ab45f41046ea0ab857a9b353fdf12f3f07a7a6f15/imageio_ffmpeg-0.8.2-py3-none-manylinux_2_28_x86_64.whl",
                    "4749aa8d7c46c0c194373e97d0dba0b8cee66cd1c4fcea84a91ac37d46f79dc1",
                    67998765,
                ),
                (
                    "https://files.pythonhosted.org/packages/b9/60/b309b581879accc4eaabe136e21e2093d30e93b672de74be22f221a0164e/deno-2.9.10-py3-none-manylinux_2_27_x86_64.whl",
                    "566703b777f84e58031c46df743d02f98d76ddd25af11081b65ee103599a8dee",
                    43008925,
                ),
            ),
            "yt-dlp_linux",
        )),
        _ => None,
    }
}

/// Outils prêts.
#[derive(Clone, Debug)]
pub(crate) struct Tools {
    pub yt_dlp: PathBuf,
    pub ffmpeg: PathBuf,
    pub deno: PathBuf,
    /// Empreinte de yt-dlp : change avec sa version.
    pub version: String,
}

pub(crate) struct Installer {
    dir: PathBuf,
    /// Une seule installation à la fois.
    busy: Mutex<()>,
    received: AtomicU64,
    total: AtomicU64,
}

impl Installer {
    pub fn new(state_dir: &Path) -> Self {
        Self { dir: state_dir.join("outils"), busy: Mutex::new(()), received: AtomicU64::new(0), total: AtomicU64::new(0) }
    }

    pub fn supported() -> bool {
        packages().is_some() || std::env::var_os("TITANFOX_MEDIA_TOOLS").is_some()
    }

    pub fn is_ready(&self) -> bool {
        if std::env::var_os("TITANFOX_MEDIA_TOOLS").is_some() {
            return true;
        }
        packages().is_some_and(|(list, _)| list.iter().all(|p| self.package_path(p).exists()) && self.yt_dlp_path().exists())
    }

    /// Octets reçus et attendus de l'installation en cours.
    pub fn progress(&self) -> (u64, u64) {
        (self.received.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    fn package_path(&self, package: &Package) -> PathBuf {
        self.dir.join(format!("{}-{}", package.name, package.version)).join(format!("{}{EXE}", package.name))
    }

    fn yt_dlp_path(&self) -> PathBuf {
        self.dir.join(format!("yt-dlp{EXE}"))
    }

    /// Installe ce qui manque (bloquant). `force` : cherche un yt-dlp plus récent sans attendre un jour.
    pub fn ensure(&self, force: bool) -> Result<Tools, String> {
        if let Some(dir) = std::env::var_os("TITANFOX_MEDIA_TOOLS").map(PathBuf::from) {
            let tool = |name: &str| dir.join(format!("{name}{EXE}"));
            return Ok(Tools { yt_dlp: tool("yt-dlp"), ffmpeg: tool("ffmpeg"), deno: tool("deno"), version: String::new() });
        }
        let Some((list, asset)) = packages() else { return Err("téléchargement de vidéos indisponible sur ce système".into()) };
        let _guard = lock(&self.busy);
        let missing: Vec<&Package> = list.iter().filter(|p| !self.package_path(p).exists()).collect();
        self.received.store(0, Ordering::Relaxed);
        self.total.store(missing.iter().map(|p| p.bytes).sum(), Ordering::Relaxed);
        let result = (|| {
            fs::create_dir_all(&self.dir).map_err(|e| format!("dossier des outils : {e}"))?;
            for package in missing {
                self.install(package).map_err(|e| format!("installation de {} : {e}", package.name))?;
            }
            self.update_yt_dlp(asset, force)
        })();
        self.total.store(0, Ordering::Relaxed);
        let version = result?;
        Ok(Tools { yt_dlp: self.yt_dlp_path(), ffmpeg: self.package_path(&list[0]), deno: self.package_path(&list[1]), version })
    }

    fn install(&self, package: &Package) -> Result<(), String> {
        let archive = self.dir.join(format!("{}.whl", package.name));
        let found = self.fetch(package.url, &archive)?;
        if found != package.sha256 {
            let _ = fs::remove_file(&archive);
            return Err("empreinte inattendue, fichier refusé".into());
        }
        let done = extract(&archive, package.name, &self.package_path(package));
        let _ = fs::remove_file(&archive);
        done.map_err(|e| e.to_string())
    }

    /// Empreinte de la version en place, après mise à jour s'il y a lieu.
    fn update_yt_dlp(&self, asset: &str, force: bool) -> Result<String, String> {
        let path = self.yt_dlp_path();
        let stamp = self.dir.join("yt-dlp.sha256");
        let known = fs::read_to_string(&stamp).unwrap_or_default();
        let recent = fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|at| SystemTime::now().duration_since(at).ok()).is_some_and(|age| age < DAY);
        if path.exists() && recent && !force {
            return Ok(known);
        }
        let latest = (|| {
            let list = agent().get(format!("{YT_DLP}SHA2-256SUMS")).call().map_err(|e| e.to_string())?.body_mut().read_to_string().map_err(|e| e.to_string())?;
            listed(&list, asset).ok_or_else(|| "empreinte absente de la liste".to_owned())
        })();
        let latest = match latest {
            Ok(latest) => latest,
            // Hors ligne : la version en place suffit.
            Err(error) if path.exists() => {
                log::warn!("yt-dlp : mise à jour impossible : {error}");
                return Ok(known);
            },
            Err(error) => return Err(format!("installation de yt-dlp : {error}")),
        };
        if latest != known || !path.exists() {
            let next = self.dir.join(format!("yt-dlp-nouveau{EXE}"));
            let found = self.fetch(&format!("{YT_DLP}{asset}"), &next).map_err(|e| format!("installation de yt-dlp : {e}"))?;
            if found != latest {
                let _ = fs::remove_file(&next);
                return Err("yt-dlp : empreinte inattendue, fichier refusé".into());
            }
            executable(&next).map_err(|e| e.to_string())?;
            if let Err(error) = fs::rename(&next, &path) {
                // En service pour un autre téléchargement (Windows) : la prochaine fois.
                let _ = fs::remove_file(&next);
                if path.exists() {
                    return Ok(known);
                }
                return Err(format!("installation de yt-dlp : {error}"));
            }
        }
        // Réécrit même sans changement : c'est la date de la dernière vérification.
        let _ = fs::write(&stamp, &latest);
        Ok(latest)
    }

    /// Télécharge dans `path` et renvoie l'empreinte SHA-256.
    fn fetch(&self, url: &str, path: &Path) -> Result<String, String> {
        let mut response = agent().get(url).call().map_err(|e| e.to_string())?;
        if self.total.load(Ordering::Relaxed) == 0
            && let Some(size) = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok())
        {
            self.received.store(0, Ordering::Relaxed);
            self.total.store(size, Ordering::Relaxed);
        }
        let mut reader = response.body_mut().with_config().limit(MAX_BYTES).reader();
        let mut file = File::create(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let count = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            file.write_all(&buffer[..count]).map_err(|e| e.to_string())?;
            self.received.fetch_add(count as u64, Ordering::Relaxed);
        }
        Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .user_agent("TitanFox")
        .build()
        .into()
}

/// Empreinte de `asset` dans une liste « empreinte  nom ».
fn listed(list: &str, asset: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        let valid = hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit());
        (valid && name.trim().trim_start_matches('*') == asset).then(|| hash.to_ascii_lowercase())
    })
}

/// Le programme du paquet : son seul gros fichier dont le nom commence par `name`.
fn extract(archive: &Path, name: &str, out: &Path) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(io::Error::other)?;
    let index = (0..zip.len())
        .find(|index| {
            zip.by_index_raw(*index).is_ok_and(|entry| {
                entry.size() > 1_000_000 && entry.name().is_ok_and(|full| full.rsplit('/').next().is_some_and(|file| file.starts_with(name)))
            })
        })
        .ok_or_else(|| io::Error::other("programme absent du paquet"))?;
    let mut entry = zip.by_index(index).map_err(io::Error::other)?;
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = out.with_extension("tmp");
    io::copy(&mut entry, &mut File::create(&tmp)?)?;
    executable(&tmp)?;
    fs::rename(&tmp, out)
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_list() {
        let hash = "a".repeat(64);
        let list = format!("{}  yt-dlp\n{hash}  yt-dlp.exe\nabc  yt-dlp_macos\n", "b".repeat(64));
        assert_eq!(listed(&list, "yt-dlp.exe"), Some(hash));
        assert_eq!(listed(&list, "yt-dlp_macos"), None);
        assert_eq!(listed(&list, "exe"), None);
    }

    #[test]
    fn program_is_found_in_its_package() {
        let dir = std::env::temp_dir().join(format!("tf-outils-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("p.whl");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        for (name, size) in [("deno/__init__.py", 10), ("deno-2.data/scripts/deno.exe", 1_200_000)] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&vec![7; size]).unwrap();
        }
        zip.finish().unwrap();
        extract(&archive, "deno", &dir.join("x/deno")).unwrap();
        assert_eq!(fs::metadata(dir.join("x/deno")).unwrap().len(), 1_200_000);
        assert!(extract(&archive, "ffmpeg", &dir.join("x/ffmpeg")).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
