//! Clés d'accès : une par assistant, avec un nom, des droits et la date de
//! dernier usage. Le fichier `mcp-keys.json` ne garde que l'empreinte des clés :
//! chacune n'est montrée qu'une fois, à sa création.
//!
//! S'y ajoute la clé de ce PC (`mcp-token`), lisible par les programmes du
//! compte et refusée hors de la machine : le pont stdio et les scripts locaux
//! s'en servent.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ctx::lock;

/// Identifiant de la clé de ce PC.
pub const LOCAL_ID: &str = "local";
const PREFIX: &str = "tfx_";

/// Droits d'une clé.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Access {
    /// Agir dans le navigateur (cliquer, écrire, naviguer, exécuter du
    /// JavaScript). Sans lui : lire seulement.
    pub control: bool,
    /// Lire et écrire des fichiers de l'ordinateur (envois, captures, traces).
    pub files: bool,
    /// Se connecter depuis un autre appareil du réseau local.
    pub lan: bool,
}

impl Default for Access {
    fn default() -> Self {
        Self { control: true, files: false, lan: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub id: String,
    pub name: String,
    /// Empreinte SHA-256 de la clé, en hexadécimal.
    hash: String,
    /// Derniers caractères, pour la reconnaître dans la liste.
    pub hint: String,
    pub access: Access,
    /// Secondes depuis 1970.
    pub created: u64,
    #[serde(default)]
    pub last_used: Option<u64>,
    /// Adresse du dernier client.
    #[serde(default)]
    pub last_from: Option<String>,
}

pub struct KeyStore {
    dir: PathBuf,
    keys: Mutex<Vec<Key>>,
    local: Mutex<String>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 256 bits d'aléa, en hexadécimal.
fn random() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Écrit un fichier lisible par le seul compte de l'utilisateur, en une fois.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let partial = path.with_extension("part");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    io::Write::write_all(&mut options.open(&partial)?, text.as_bytes())?;
    fs::rename(partial, path)
}

impl KeyStore {
    /// Ouvre les clés du profil ; crée la clé de ce PC au premier usage.
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let keys = match fs::read_to_string(dir.join("mcp-keys.json")) {
            // Fichier abîmé : mieux vaut aucune clé qu'un démarrage impossible.
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                log::error!("mcp-keys.json illisible, clés ignorées : {error}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        let store = Self { dir: dir.to_owned(), keys: Mutex::new(keys), local: Mutex::default() };
        match fs::read_to_string(store.local_path()) {
            Ok(token) if token.trim().len() >= 32 => *lock(&store.local) = token.trim().to_owned(),
            _ => drop(store.renew_local()?),
        }
        Ok(store)
    }

    pub fn local_path(&self) -> PathBuf {
        self.dir.join("mcp-token")
    }

    /// Clé de ce PC.
    pub fn local(&self) -> String {
        lock(&self.local).clone()
    }

    /// Remplace la clé de ce PC : l'ancienne ne marche plus.
    pub fn renew_local(&self) -> io::Result<String> {
        let token = random()?;
        write_private(&self.local_path(), &token)?;
        lock(&self.local).clone_from(&token);
        Ok(token)
    }

    pub fn list(&self) -> Vec<Key> {
        lock(&self.keys).clone()
    }

    fn change<T>(&self, change: impl FnOnce(&mut Vec<Key>) -> T) -> io::Result<T> {
        let mut keys = lock(&self.keys);
        let mut next = keys.clone();
        let result = change(&mut next);
        write_private(&self.dir.join("mcp-keys.json"), &serde_json::to_string_pretty(&next)?)?;
        *keys = next;
        Ok(result)
    }

    /// Crée une clé et la renvoie en clair : elle ne sera plus jamais lisible.
    pub fn create(&self, name: &str, access: Access) -> io::Result<(Key, String)> {
        let secret = format!("{PREFIX}{}", random()?);
        let key = Key {
            id: random()?[..12].to_owned(),
            name: match name.trim() {
                "" => "Assistant".to_owned(),
                name => name.chars().take(60).collect(),
            },
            hash: hash(&secret),
            hint: secret[secret.len() - 4..].to_owned(),
            access,
            created: now(),
            last_used: None,
            last_from: None,
        };
        let created = key.clone();
        self.change(|keys| keys.push(key))?;
        Ok((created, secret))
    }

    pub fn set_access(&self, id: &str, access: Access) -> io::Result<()> {
        self.change(|keys| keys.iter_mut().filter(|key| key.id == id).for_each(|key| key.access = access))
    }

    pub fn revoke(&self, id: &str) -> io::Result<()> {
        self.change(|keys| keys.retain(|key| key.id != id))
    }

    /// Identifiant et droits de la clé présentée. `remote` : adresse du client
    /// quand il n'est pas sur ce PC.
    pub fn check(&self, secret: &str, remote: Option<&str>) -> Option<(String, Access)> {
        // Comparaison d'empreintes : sa durée n'apprend rien sur la clé.
        let presented = hash(secret);
        if presented == hash(&lock(&self.local)) {
            let access = Access { control: true, files: true, lan: false };
            return remote.is_none().then(|| (LOCAL_ID.to_owned(), access));
        }
        let key = lock(&self.keys).iter().find(|key| key.hash == presented).cloned()?;
        if remote.is_some() && !key.access.lan {
            return None;
        }
        // Dernier usage : au plus une écriture par minute.
        let from = remote.unwrap_or("ce PC");
        if key.last_from.as_deref() != Some(from) || key.last_used.is_none_or(|last| now().saturating_sub(last) >= 60) {
            let written = self.change(|keys| {
                keys.iter_mut().filter(|other| other.id == key.id).for_each(|key| {
                    key.last_used = Some(now());
                    key.last_from = Some(from.to_owned());
                })
            });
            if let Err(error) = written {
                log::warn!("dernier usage de la clé MCP non enregistré : {error}");
            }
        }
        Some((key.id, key.access))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> (PathBuf, KeyStore) {
        let dir = std::env::temp_dir().join(format!("titanfox-mcp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = KeyStore::open(&dir).unwrap();
        (dir, store)
    }

    #[test]
    fn keys_are_checked_kept_and_revoked() {
        let (dir, store) = store("cles");
        let (key, secret) = store.create("  Claude  ", Access::default()).unwrap();
        assert_eq!(key.name, "Claude");
        assert!(secret.starts_with(PREFIX) && secret.ends_with(&key.hint));
        assert!(!fs::read_to_string(dir.join("mcp-keys.json")).unwrap().contains(&secret), "clé écrite en clair");

        let reopened = KeyStore::open(&dir).unwrap();
        assert_eq!(reopened.check(&secret, None), Some((key.id.clone(), Access::default())));
        assert_eq!(reopened.check(&secret[1..], None), None);
        assert_eq!(reopened.check("", None), None);
        assert_eq!(reopened.list()[0].last_from.as_deref(), Some("ce PC"));

        reopened.revoke(&key.id).unwrap();
        assert_eq!(reopened.check(&secret, None), None);
        assert!(KeyStore::open(&dir).unwrap().list().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_network_needs_its_own_right() {
        let (dir, store) = store("reseau");
        let (key, secret) = store.create("Portable", Access::default()).unwrap();
        assert_eq!(store.check(&secret, Some("192.168.1.20")), None);
        store.set_access(&key.id, Access { lan: true, ..Access::default() }).unwrap();
        assert!(store.check(&secret, Some("192.168.1.20")).is_some());
        // La clé de ce PC ne sort jamais du PC.
        let local = store.local();
        assert!(store.check(&local, None).is_some_and(|(id, access)| id == LOCAL_ID && access.files));
        assert_eq!(store.check(&local, Some("192.168.1.20")), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_local_key_is_kept_then_renewed() {
        let (dir, store) = store("local");
        let first = store.local();
        assert_eq!(KeyStore::open(&dir).unwrap().local(), first);
        let second = store.renew_local().unwrap();
        assert_ne!(first, second);
        assert_eq!(store.check(&first, None), None);
        assert_eq!(KeyStore::open(&dir).unwrap().local(), second);
        fs::remove_dir_all(dir).unwrap();
    }
}
