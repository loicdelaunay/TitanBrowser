//! Images déjà reçues, gardées le temps que le site permet.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const MAX_TOTAL: u64 = 150 * 1024 * 1024;
const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_AGE: u64 = 30 * 24 * 3600;
/// Octets écrits entre deux ménages.
const SWEEP_EVERY: u64 = 10 * 1024 * 1024;

pub struct Cache {
    dir: PathBuf,
    written: AtomicU64,
    max_total: u64,
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        // Premier ménage dès la première écriture.
        Self { dir, written: AtomicU64::new(SWEEP_EVERY), max_total: MAX_TOTAL }
    }

    #[cfg(test)]
    pub fn with_limit(dir: PathBuf, max_total: u64) -> Self {
        Self { max_total, ..Self::new(dir) }
    }

    pub(crate) fn key(url: &str, quality: u8, max_width: u32) -> String {
        let digest = Sha256::digest(format!("{quality} {max_width} {url}"));
        digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect()
    }

    /// Réponse encore valable. Le fichier commence par sa date d'expiration.
    pub(crate) fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.dir.join(key);
        let mut content = fs::read(&path).ok()?;
        let expires = u64::from_be_bytes(*content.first_chunk::<8>()?);
        if expires <= now() {
            let _ = fs::remove_file(path);
            return None;
        }
        Some(content.split_off(8))
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        self.dir.join(key).is_file()
    }

    pub(crate) fn put(&self, key: &str, frame: &[u8], headers: &[(String, String)]) {
        let Some(age) = lifetime(headers).filter(|_| frame.len() <= MAX_FILE) else { return };
        let content = [&(now() + age).to_be_bytes(), frame].concat();
        // Écrit à côté puis renommé : une lecture ne voit jamais la moitié d'un fichier.
        let partial = self.dir.join(format!("{key}.{:?}.tmp", std::thread::current().id()));
        let written = fs::create_dir_all(&self.dir)
            .and_then(|()| fs::write(&partial, &content))
            .and_then(|()| fs::rename(&partial, self.dir.join(key)));
        if written.is_err() {
            let _ = fs::remove_file(partial);
            return;
        }
        if self.written.fetch_add(content.len() as u64, Ordering::Relaxed) + content.len() as u64 >= SWEEP_EVERY {
            self.written.store(0, Ordering::Relaxed);
            self.sweep();
        }
    }

    /// Vide le cache (« Effacer les données de navigation »).
    pub fn clear(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }

    /// Efface les plus anciens fichiers au-delà de la taille permise.
    fn sweep(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
                Some((meta.modified().unwrap_or(UNIX_EPOCH), meta.len(), entry.path()))
            })
            .collect();
        files.sort();
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        for (_, size, path) in files {
            if total <= self.max_total {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs()
}

/// Durée de vie accordée par le site. Sans indication, une heure : le même
/// choix prudent que les navigateurs pour une image sans date.
fn lifetime(headers: &[(String, String)]) -> Option<u64> {
    let value = |name: &str| {
        let values: Vec<_> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_ascii_lowercase()).collect();
        (!values.is_empty()).then(|| values.join(","))
    };
    if value("vary").is_some_and(|vary| vary.split(',').any(|name| matches!(name.trim(), "*" | "cookie"))) {
        return None;
    }
    let Some(control) = value("cache-control") else { return Some(3600) };
    let mut age = None;
    for directive in control.split(',').map(str::trim) {
        if matches!(directive, "no-store" | "no-cache") || directive.starts_with("no-cache=") {
            return None;
        }
        if let Some(seconds) = directive.strip_prefix("max-age=") {
            age = seconds.trim_matches('"').parse().ok();
        }
    }
    Some(age.unwrap_or(3600).min(MAX_AGE)).filter(|age| *age > 0)
}

#[cfg(test)]
pub(crate) fn lifetime_of(control: &str) -> Option<u64> {
    lifetime(&[("Cache-Control".into(), control.into())])
}
