//! Emplacement des données de l'utilisateur.
//!
//! TitanFox est autonome : par défaut, tout est rangé à côté de l'exécutable,
//! et le dossier peut être déplacé ou copié sur une clé USB.
//!
//! ```text
//! TitanFox/
//!   titanfox.exe, titanfox-engine.exe
//!   titanfox.db     marque-pages, historique, session et onglets en veille,
//!                   applications installées, cache HTTP, listes de filtres
//!   data/           réglages, stockage des sites (Servo), journaux
//! ```
//!
//! Si le dossier de l'exécutable n'est pas modifiable (installation dans
//! « Program Files »), les données vont dans le dossier de l'utilisateur.
//! Sous macOS, elles y vont toujours : le paquet `TitanFox.app` est remplacé
//! en entier à chaque mise à jour.

use std::fs;
use std::path::{Path, PathBuf};

pub const DATABASE_FILE: &str = "titanfox.db";

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Base SQLite partagée par le shell et le moteur.
    pub database: PathBuf,
    /// Réglages, journaux, stockage des sites.
    pub data_dir: PathBuf,
    /// Données à côté de l'exécutable.
    pub portable: bool,
}

impl Profile {
    /// Profil dans un dossier donné (variable `TITANFOX_PROFILE_DIR`, tests).
    pub fn in_dir(dir: &Path) -> Self {
        Self { database: dir.join(DATABASE_FILE), data_dir: dir.to_path_buf(), portable: false }
    }

    /// Profil portable : base à côté de l'exécutable, le reste dans `data/`.
    pub fn portable(exe_dir: &Path) -> Self {
        Self {
            database: exe_dir.join(DATABASE_FILE),
            data_dir: exe_dir.join("data"),
            portable: true,
        }
    }

    pub fn detect() -> Self {
        if let Some(dir) = std::env::var_os("TITANFOX_PROFILE_DIR").filter(|d| !d.is_empty()) {
            return Self::in_dir(Path::new(&dir));
        }
        if let Some(exe_dir) = exe_dir().filter(|dir| app_bundle(dir).is_none()) {
            let portable = Self::portable(&exe_dir);
            if is_writable(&portable.data_dir) {
                return portable;
            }
        }
        Self::in_dir(&user_data_dir())
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Paquet d'application macOS (`…/TitanFox.app`) dont `exe_dir` est le
/// dossier `Contents/MacOS`.
pub fn app_bundle(exe_dir: &Path) -> Option<PathBuf> {
    let contents = exe_dir.parent()?;
    let bundle = contents.parent()?;
    (exe_dir.file_name()? == "MacOS" && contents.file_name()? == "Contents" && bundle.extension()? == "app")
        .then(|| bundle.to_path_buf())
}

/// Dossier des données d'application de l'utilisateur.
fn user_data_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("TitanFox")
}

/// Le dossier existe (ou peut être créé) et on peut y écrire.
pub fn is_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".titanfox-write-test");
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_layout_keeps_the_database_next_to_the_exe() {
        let profile = Profile::portable(Path::new("D:/Apps/TitanFox"));
        assert_eq!(profile.database, Path::new("D:/Apps/TitanFox/titanfox.db"));
        assert_eq!(profile.data_dir, Path::new("D:/Apps/TitanFox/data"));
        assert_eq!(profile.logs_dir(), Path::new("D:/Apps/TitanFox/data/logs"));
        assert!(profile.portable);
    }

    #[test]
    fn mac_bundle_is_recognised() {
        assert_eq!(
            app_bundle(Path::new("/Applications/TitanFox.app/Contents/MacOS")),
            Some(PathBuf::from("/Applications/TitanFox.app"))
        );
        assert_eq!(app_bundle(Path::new("/Applications/TitanFox.app/Contents")), None);
        assert_eq!(app_bundle(Path::new("D:/Apps/TitanFox")), None);
        assert_eq!(app_bundle(Path::new("/opt/Contents/MacOS")), None);
    }

    #[test]
    fn writable_check() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-writable-{}", std::process::id()));
        assert!(is_writable(&dir));
        assert!(fs::read_dir(&dir).unwrap().next().is_none(), "le fichier d'essai doit être supprimé");
        fs::remove_dir_all(dir).unwrap();
    }
}
