//! Dossiers des données de WebView2 dans le profil (cookies, connexions,
//! stockage des sites et des extensions).
//!
//! - Un seul dossier pour le navigateur, `webview2`, quels que soient le GPU
//!   et le défilement fluide. Avant, son nom en dépendait : changer l'un de
//!   ces réglages faisait repartir d'un profil vide (connexions « perdues »).
//!   Au premier lancement, l'ancien dossier du réglage en cours est repris.
//! - Une application web réglée sur un autre GPU que le navigateur garde son
//!   dossier à part (WebView2 refuse deux options différentes sur un même
//!   dossier).
//! - Chaque fenêtre privée a un dossier jetable : les extensions, dont le
//!   bloqueur intégré, y tournent (pas en mémoire seule). Il est supprimé à
//!   la fermeture de la fenêtre, ou au lancement suivant s'il en reste.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use titanfox_ipc::{PRIVATE_WEBVIEW_FOLDER_PREFIX, WEBVIEW_FOLDER, webview_folder};

/// Marque du dossier unique : la reprise de l'ancien dossier est faite.
const MIGRATED: &str = ".titanfox-dossier-unique";
/// Dossier de l'extension du bloqueur intégré, avec un état par dossier WebView2.
const NATIVE_BLOCKER_DIR: &str = "bloqueur-integre";

/// Au lancement, avant toute fenêtre (aucune autre instance ne tourne) :
/// reprend l'ancien dossier du navigateur et efface les dossiers privés
/// restés après un arrêt brutal.
pub fn prepare(data_dir: &Path, gpu: &str, smooth_scrolling: bool) {
    migrate(data_dir, gpu, smooth_scrolling);
    sweep_private(data_dir);
}

/// L'ancien dossier du navigateur (`webview2-hp`, `webview2-noss`…) devient
/// `webview2`. Un `webview2` déjà là (autre réglage, autrefois) est gardé à
/// côté, jamais effacé.
fn migrate(data_dir: &Path, gpu: &str, smooth_scrolling: bool) {
    let main = data_dir.join(WEBVIEW_FOLDER);
    if main.join(MIGRATED).exists() {
        return;
    }
    let legacy = webview_folder(gpu, smooth_scrolling);
    let old = data_dir.join(&legacy);
    if legacy != WEBVIEW_FOLDER && old.is_dir() {
        if main.exists() {
            let aside = data_dir.join(format!("{WEBVIEW_FOLDER}-avant-{}", unix_seconds()));
            if let Err(error) = fs::rename(&main, &aside) {
                log::error!("dossier WebView2 : {} n'a pas pu être mis de côté : {error}", main.display());
                return;
            }
        }
        if let Err(error) = fs::rename(&old, &main) {
            log::error!("dossier WebView2 : {legacy} n'a pas pu être repris : {error}");
            return;
        }
        log::info!("dossier WebView2 : {legacy} repris comme {WEBVIEW_FOLDER}");
    }
    let _ = fs::create_dir_all(&main);
    let _ = fs::write(main.join(MIGRATED), b"");
}

/// Dossier jetable d'une nouvelle fenêtre privée (nom unique).
pub fn new_private_folder(window_id: isize) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{PRIVATE_WEBVIEW_FOLDER_PREFIX}{window_id}-{nanos}")
}

/// Supprime le dossier d'une fenêtre privée fermée. WebView2 garde ses
/// fichiers ouverts quelques instants après l'arrêt du moteur : nouvel
/// essai toutes les deux secondes, pendant une minute (sinon, au lancement
/// suivant).
pub fn remove_private_folder_later(data_dir: &Path, folder: &str) {
    if !folder.starts_with(PRIVATE_WEBVIEW_FOLDER_PREFIX) {
        return;
    }
    let (dir, stamp) = (data_dir.join(folder), stamp_path(data_dir, folder));
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(2));
            if !dir.exists() || fs::remove_dir_all(&dir).is_ok() {
                let _ = fs::remove_file(&stamp);
                return;
            }
        }
        log::warn!("dossier privé {} : suppression au prochain lancement", dir.display());
    });
}

/// Efface les dossiers privés restés (et l'état du bloqueur intégré qui
/// les accompagne).
fn sweep_private(data_dir: &Path) {
    for dir in [data_dir.to_path_buf(), data_dir.join(NATIVE_BLOCKER_DIR)] {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if name.starts_with(PRIVATE_WEBVIEW_FOLDER_PREFIX) && path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            } else if name.starts_with(&format!("etat-{PRIVATE_WEBVIEW_FOLDER_PREFIX}")) {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

/// État du bloqueur intégré pour un dossier WebView2 (voir le moteur).
fn stamp_path(data_dir: &Path, folder: &str) -> PathBuf {
    data_dir.join(NATIVE_BLOCKER_DIR).join(format!("etat-{folder}.json"))
}

fn unix_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titanfox-test-wv-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn legacy_folder_becomes_the_single_one_once() {
        let dir = temp("migrate");
        fs::create_dir_all(dir.join("webview2-hp-noss/EBWebView")).unwrap();
        fs::write(dir.join("webview2-hp-noss/EBWebView/Cookies"), b"connexions").unwrap();
        fs::create_dir_all(dir.join("webview2")).unwrap();
        fs::write(dir.join("webview2/ancien"), b"x").unwrap();

        prepare(&dir, "high_performance", false);
        assert_eq!(fs::read(dir.join("webview2/EBWebView/Cookies")).unwrap(), b"connexions");
        assert!(!dir.join("webview2-hp-noss").exists());
        // L'ancien « webview2 » est gardé à côté.
        let aside: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("webview2-avant-"))
            .collect();
        assert_eq!(aside.len(), 1);
        assert!(aside[0].path().join("ancien").exists());

        // Une seule fois : un autre réglage ensuite ne déplace plus rien.
        fs::create_dir_all(dir.join("webview2-lp")).unwrap();
        prepare(&dir, "power_saving", true);
        assert!(dir.join("webview2-lp").exists());
        assert!(dir.join("webview2/EBWebView/Cookies").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn default_settings_keep_the_folder_and_private_leftovers_go() {
        let dir = temp("sweep");
        fs::create_dir_all(dir.join("webview2/EBWebView")).unwrap();
        fs::create_dir_all(dir.join("webview2-prive-3-123/EBWebView")).unwrap();
        fs::create_dir_all(dir.join("bloqueur-integre")).unwrap();
        fs::write(dir.join("bloqueur-integre/etat-webview2-prive-3-123.json"), b"{}").unwrap();
        fs::write(dir.join("bloqueur-integre/etat-webview2.json"), b"{}").unwrap();

        prepare(&dir, "auto", true);
        assert!(dir.join("webview2/EBWebView").exists());
        assert!(dir.join("webview2").join(MIGRATED).exists());
        assert!(!dir.join("webview2-prive-3-123").exists());
        assert!(!dir.join("bloqueur-integre/etat-webview2-prive-3-123.json").exists());
        assert!(dir.join("bloqueur-integre/etat-webview2.json").exists());
        assert!(new_private_folder(3).starts_with("webview2-prive-3-"));
        fs::remove_dir_all(dir).unwrap();
    }
}
