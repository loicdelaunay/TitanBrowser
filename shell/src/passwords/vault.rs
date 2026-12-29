//! Le coffre : `<données>/passwords.db`, à part de la base de TitanFox (que
//! lisent aussi les moteurs).
//!
//! Chaque enregistrement est chiffré seul, en entier (site, identifiant, mot
//! de passe, note, dates), en AES-256-GCM avec un nonce aléatoire. Les données
//! authentifiées portent la version du format, l'identifiant du coffre, le
//! genre et le numéro de l'enregistrement : modifié, déplacé ou copié d'un
//! autre coffre, il est refusé. Seuls restent visibles le nombre et la taille
//! approximative des enregistrements.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use titanfox_core::sync::crypto;
use titanfox_core::sync::data::{self, PasswordHost, PasswordItem};
use zeroize::Zeroizing;

use super::key::{Key, Protector, System};
use super::site::{self, Fit};
use super::{Secret, now_ms};

/// Adresses et cartes bancaires, dans le même coffre.
pub mod wallet;

const FILE: &str = "passwords.db";
/// Version du format, authentifiée avec chaque enregistrement.
const FORMAT: u8 = 1;
/// Conservation des suppressions, pour qu'un vieil appareil synchronisé ne
/// fasse pas revenir ce qui a été supprimé.
const TOMBSTONE_MS: i64 = 400 * 24 * 3600 * 1000;
const MAX_NOTE: usize = 10_000;
/// Taille du contenu avant chiffrement arrondie à un multiple : la longueur
/// d'un mot de passe ne se lit pas dans le fichier.
const PADDING: usize = 256;

const LOGIN: &str = "login";
const NEVER: &str = "never";
const DELETED: &str = "deleted";

/// Identifiant enregistré.
#[derive(Clone, Debug, PartialEq)]
pub struct Login {
    pub id: String,
    pub origin: String,
    pub username: String,
    pub password: Secret,
    pub note: Secret,
    pub created: i64,
    pub modified: i64,
    /// Dernier remplissage (0 : jamais) ; propre à cet appareil.
    pub used: i64,
}

/// Contenu chiffré d'un identifiant.
#[derive(Deserialize, Serialize)]
struct Stored {
    origin: String,
    username: String,
    password: Secret,
    #[serde(default)]
    note: Secret,
    created: i64,
    modified: i64,
    #[serde(default)]
    used: i64,
}

#[derive(Deserialize, Serialize)]
struct NeverSite {
    origin: String,
}

#[derive(Deserialize, Serialize)]
struct Deleted {
    origin: String,
    username: String,
    at: i64,
}

/// Bilan d'un enregistrement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Saved {
    Added,
    Updated,
    /// Rien à changer.
    Same,
}

pub struct Vault {
    connection: Mutex<Connection>,
    /// Identifiant du coffre, tiré à sa création.
    name: String,
    key: Key,
}

impl Vault {
    pub fn exists(profile_dir: &Path) -> bool {
        profile_dir.join(FILE).is_file()
    }

    pub fn open(profile_dir: &Path) -> Result<Self> {
        Self::open_with(profile_dir, &System)
    }

    /// Met de côté un coffre illisible (clé perdue, profil venu d'un autre
    /// ordinateur) pour repartir d'un coffre vide. Rien n'est effacé.
    pub fn set_aside(profile_dir: &Path) -> Result<PathBuf> {
        let aside = profile_dir.join(format!("passwords-illisible-{}.db", now_ms()));
        std::fs::rename(profile_dir.join(FILE), &aside).context("coffre utilisé par un autre programme")?;
        Ok(aside)
    }

    pub(super) fn open_with(profile_dir: &Path, protector: &dyn Protector) -> Result<Self> {
        std::fs::create_dir_all(profile_dir)?;
        let path = profile_dir.join(FILE);
        let mut connection = Connection::open(&path).context("ouverture du coffre des mots de passe")?;
        restrict(&path);
        connection.busy_timeout(Duration::from_secs(5))?;
        // Les pages libérées sont effacées (elles ne contiennent que du chiffré).
        connection.pragma_update(None, "secure_delete", true)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS vault (name TEXT NOT NULL, format INTEGER NOT NULL, key BLOB NOT NULL, proof BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS records (kind TEXT NOT NULL, id TEXT NOT NULL, sealed BLOB NOT NULL, PRIMARY KEY (kind, id));",
        )?;
        let known: Option<(String, i64, Vec<u8>, Vec<u8>)> = transaction
            .query_row("SELECT name, format, key, proof FROM vault", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        let (name, key) = match known {
            Some((name, format, kept, proof)) => {
                ensure!(format == i64::from(FORMAT), "coffre d'une version plus récente de TitanFox");
                let key = protector.unprotect(&name, &kept)?;
                // La clé est bien celle de ce coffre.
                crypto::open(&key, &proof, &context(&name, "proof", "")).map_err(|_| anyhow!("la clé ne correspond pas à ce coffre"))?;
                (name, key)
            },
            None => {
                let records: i64 = transaction.query_row("SELECT count(*) FROM records", [], |row| row.get(0))?;
                // Ne jamais donner une clé neuve à des enregistrements existants.
                ensure!(records == 0, "la clé du coffre a disparu");
                let name = hex(&crypto::random::<16>());
                let key: Key = Zeroizing::new(crypto::random());
                let kept = protector.protect(&name, &key)?;
                let proof = crypto::seal(&key, b"titanfox", &context(&name, "proof", ""));
                transaction.execute(
                    "INSERT INTO vault (name, format, key, proof) VALUES (?1, ?2, ?3, ?4)",
                    params![name, i64::from(FORMAT), kept, proof],
                )?;
                (name, key)
            },
        };
        transaction.commit()?;
        Ok(Self { connection: Mutex::new(connection), name, key })
    }

    // --- Enregistrements chiffrés ------------------------------------------

    fn seal<T: Serialize>(&self, kind: &str, id: &str, value: &T) -> Result<Vec<u8>> {
        // Place prévue d'avance : un tampon qui grandit laisserait des copies.
        let mut plain = Zeroizing::new(Vec::with_capacity(64 * 1024));
        serde_json::to_writer(&mut *plain, value).map_err(|_| anyhow!("enregistrement du coffre illisible"))?;
        // Des espaces à la fin d'un JSON n'y changent rien.
        let padded = plain.len().next_multiple_of(PADDING);
        plain.resize(padded, b' ');
        Ok(crypto::seal(&self.key, &plain, &context(&self.name, kind, id)))
    }

    fn unseal<T: DeserializeOwned>(&self, kind: &str, id: &str, sealed: &[u8]) -> Result<T> {
        let plain = Zeroizing::new(crypto::open(&self.key, sealed, &context(&self.name, kind, id))?);
        // Sans l'erreur de `serde`, qui pourrait citer le contenu.
        serde_json::from_slice(&plain).map_err(|_| anyhow!("enregistrement du coffre illisible"))
    }

    /// Enregistrements d'un genre. Un enregistrement altéré est ignoré (et
    /// signalé) : il n'empêche pas de lire les autres.
    fn read<T: DeserializeOwned>(&self, connection: &Connection, kind: &str) -> Result<Vec<(String, T)>> {
        let mut statement = connection.prepare_cached("SELECT id, sealed FROM records WHERE kind = ?1")?;
        let rows = statement.query_map([kind], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)))?;
        let mut found = Vec::new();
        for row in rows {
            let (id, sealed) = row?;
            match self.unseal(kind, &id, &sealed) {
                Ok(value) => found.push((id, value)),
                Err(error) => log::warn!("coffre : enregistrement {id} refusé : {error:#}"),
            }
        }
        Ok(found)
    }

    fn put<T: Serialize>(&self, connection: &Connection, kind: &str, id: &str, value: &T) -> Result<()> {
        let sealed = self.seal(kind, id, value)?;
        connection.execute("INSERT OR REPLACE INTO records (kind, id, sealed) VALUES (?1, ?2, ?3)", params![kind, id, sealed])?;
        Ok(())
    }

    fn delete(connection: &Connection, kind: &str, id: &str) -> Result<()> {
        connection.execute("DELETE FROM records WHERE kind = ?1 AND id = ?2", params![kind, id])?;
        Ok(())
    }

    /// Lit et écrit d'un seul tenant : les fenêtres et la synchronisation
    /// se partagent le coffre.
    fn change<T>(&self, work: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut connection = self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = work(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    fn logins_in(&self, connection: &Connection) -> Result<Vec<Login>> {
        Ok(self.read::<Stored>(connection, LOGIN)?.into_iter().map(|(id, stored)| stored.into_login(id)).collect())
    }

    fn put_login(&self, connection: &Connection, login: &Login) -> Result<()> {
        self.put(connection, LOGIN, &login.id, &Stored::from(login))
    }

    /// Oublie la suppression d'un identifiant qui revient.
    fn forget_deleted(&self, connection: &Connection, origin: &str, username: &str) -> Result<()> {
        for (id, deleted) in self.read::<Deleted>(connection, DELETED)? {
            if deleted.origin == origin && deleted.username == username {
                Self::delete(connection, DELETED, &id)?;
            }
        }
        Ok(())
    }

    fn remember_deleted(&self, connection: &Connection, login: &Login, at: i64) -> Result<()> {
        self.forget_deleted(connection, &login.origin, &login.username)?;
        for (id, old) in self.read::<Deleted>(connection, DELETED)? {
            if old.at < at - TOMBSTONE_MS {
                Self::delete(connection, DELETED, &id)?;
            }
        }
        let deleted = Deleted { origin: login.origin.clone(), username: login.username.clone(), at };
        self.put(connection, DELETED, &hex(&crypto::random::<16>()), &deleted)
    }

    // --- Identifiants --------------------------------------------------------

    /// Tous les identifiants, par site puis par nom.
    pub fn logins(&self) -> Result<Vec<Login>> {
        let mut logins = self.change(|c| self.logins_in(c))?;
        logins.sort_by_cached_key(|l| (site::host_of(&l.origin).trim_start_matches("www.").to_owned(), l.username.to_lowercase()));
        Ok(logins)
    }

    /// Nombre d'identifiants altérés, donc illisibles.
    pub fn damaged(&self) -> Result<usize> {
        self.change(|c| {
            let all: i64 = c.query_row("SELECT count(*) FROM records WHERE kind = ?1", [LOGIN], |row| row.get(0))?;
            Ok((all as usize).saturating_sub(self.logins_in(c)?.len()))
        })
    }

    /// Identifiants à proposer sur la page d'origine `page` : ceux de cette
    /// origine d'abord, du plus récemment utilisé au plus ancien, puis ceux du
    /// même site.
    pub fn for_page(&self, page: &str) -> Result<Vec<(Login, Fit)>> {
        let mut found: Vec<(Login, Fit)> = self
            .change(|c| self.logins_in(c))?
            .into_iter()
            .map(|login| {
                let fit = site::fit(&login.origin, page);
                (login, fit)
            })
            .filter(|(_, fit)| *fit != Fit::None)
            .collect();
        found.sort_by_key(|(login, fit)| (*fit != Fit::Exact, std::cmp::Reverse(login.used.max(login.modified))));
        Ok(found)
    }

    pub fn login(&self, id: &str) -> Result<Option<Login>> {
        self.change(|c| {
            let sealed: Option<Vec<u8>> = c
                .query_row("SELECT sealed FROM records WHERE kind = ?1 AND id = ?2", params![LOGIN, id], |row| row.get(0))
                .optional()?;
            sealed.map(|sealed| Ok(self.unseal::<Stored>(LOGIN, id, &sealed)?.into_login(id.to_owned()))).transpose()
        })
    }

    /// Enregistre un identifiant : nouveau, ou nouveau mot de passe de celui
    /// qui existe pour ce site et ce nom.
    pub fn save(&self, origin: &str, username: &str, password: &Secret, note: Option<&Secret>, now: i64) -> Result<Saved> {
        self.save_many([(origin.to_owned(), username.to_owned(), password.clone(), note.cloned())], true, now).map(|saved| saved[0])
    }

    /// Enregistre plusieurs identifiants d'un coup (import). `replace` :
    /// remplacer les mots de passe différents, sinon les laisser. Un bilan par
    /// identifiant, dans l'ordre : `Updated` sans `replace` veut dire
    /// « différent, laissé tel quel ».
    pub fn save_many(
        &self,
        logins: impl IntoIterator<Item = (String, String, Secret, Option<Secret>)>,
        replace: bool,
        now: i64,
    ) -> Result<Vec<Saved>> {
        self.change(|c| {
            let mut existing = self.logins_in(c)?;
            let mut results = Vec::new();
            for (origin, username, password, note) in logins {
                check(&origin, &username, &password, note.as_ref())?;
                if let Some(login) = existing.iter_mut().find(|l| l.origin == origin && l.username == username) {
                    let new_note = note.filter(|note| *note != login.note);
                    if login.password == password && (new_note.is_none() || !replace) {
                        results.push(Saved::Same);
                        continue;
                    }
                    if replace {
                        login.password = password;
                        login.note = new_note.unwrap_or_else(|| login.note.clone());
                        login.modified = now.max(login.modified + 1);
                        self.put_login(c, login)?;
                    }
                    results.push(Saved::Updated);
                    continue;
                }
                self.forget_deleted(c, &origin, &username)?;
                let login = Login {
                    id: hex(&crypto::random::<16>()),
                    origin,
                    username,
                    password,
                    note: note.unwrap_or_default(),
                    created: now,
                    modified: now,
                    used: 0,
                };
                self.put_login(c, &login)?;
                existing.push(login);
                results.push(Saved::Added);
            }
            Ok(results)
        })
    }

    /// Modifie un identifiant ; `password` absent : inchangé. Le site ne change
    /// pas : un mot de passe ne passe pas d'un site à l'autre.
    pub fn update(&self, id: &str, username: &str, password: Option<&Secret>, note: Option<&Secret>, now: i64) -> Result<()> {
        self.change(|c| {
            let logins = self.logins_in(c)?;
            let old = logins.iter().find(|l| l.id == id).context("identifiant supprimé entre-temps")?;
            let taken = logins.iter().any(|l| l.id != id && l.origin == old.origin && l.username == username);
            ensure!(!taken, "cet identifiant existe déjà pour ce site");
            let mut login = old.clone();
            login.username = username.to_owned();
            if let Some(password) = password {
                login.password = password.clone();
            }
            if let Some(note) = note {
                login.note = note.clone();
            }
            check(&login.origin, &login.username, &login.password, Some(&login.note))?;
            if login == *old {
                return Ok(());
            }
            login.modified = now.max(old.modified + 1);
            // Pour les autres appareils, l'ancien nom est supprimé.
            if login.username != old.username {
                self.remember_deleted(c, old, now)?;
                self.forget_deleted(c, &login.origin, &login.username)?;
            }
            self.put_login(c, &login)
        })
    }

    pub fn remove(&self, id: &str, now: i64) -> Result<()> {
        self.change(|c| {
            if let Some(login) = self.logins_in(c)?.iter().find(|l| l.id == id) {
                self.remember_deleted(c, login, now.max(login.modified + 1))?;
            }
            Self::delete(c, LOGIN, id)
        })
    }

    /// Note un remplissage, pour l'ordre de la liste (jamais en navigation privée).
    pub fn mark_used(&self, id: &str, now: i64) -> Result<()> {
        self.change(|c| match self.logins_in(c)?.into_iter().find(|l| l.id == id) {
            Some(login) => self.put_login(c, &Login { used: now, ..login }),
            None => Ok(()),
        })
    }

    // --- « Jamais pour ce site » ----------------------------------------------

    pub fn never(&self) -> Result<Vec<String>> {
        let mut sites: Vec<String> =
            self.change(|c| self.read::<NeverSite>(c, NEVER))?.into_iter().map(|(_, site)| site.origin).collect();
        sites.sort();
        Ok(sites)
    }

    pub fn is_never(&self, origin: &str) -> Result<bool> {
        Ok(self.never()?.iter().any(|site| site == origin))
    }

    pub fn set_never(&self, origin: &str, never: bool) -> Result<()> {
        self.change(|c| {
            for (id, site) in self.read::<NeverSite>(c, NEVER)? {
                if site.origin == origin {
                    Self::delete(c, NEVER, &id)?;
                }
            }
            if never {
                ensure!(site::origin_of(origin).as_deref() == Some(origin), "site invalide");
                self.put(c, NEVER, &hex(&crypto::random::<16>()), &NeverSite { origin: origin.to_owned() })?;
            }
            Ok(())
        })
    }
}

/// Ce que la synchronisation voit du coffre.
impl PasswordHost for Vault {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn list(&self) -> Result<Vec<PasswordItem>> {
        anyhow::ensure!(self.damaged()? == 0, "des enregistrements du coffre sont illisibles");
        Ok(self.change(|c| self.logins_in(c))?.into_iter().map(Login::into_item).collect())
    }

    fn apply(&self, item: &PasswordItem) -> Result<()> {
        check(&item.origin, &item.username, &item.password, Some(&item.note))?;
        self.change(|c| {
            let local = self.logins_in(c)?.into_iter().find(|l| l.origin == item.origin && l.username == item.username);
            let deleted = self
                .read::<Deleted>(c, DELETED)?
                .into_iter()
                .find(|(_, d)| d.origin == item.origin && d.username == item.username)
                .map(|(_, d)| d.at);
            if !data::takes_incoming(item.modified, local.as_ref().map(|l| l.modified), deleted) {
                return Ok(());
            }
            self.forget_deleted(c, &item.origin, &item.username)?;
            let (id, used) = local.map_or_else(|| (hex(&crypto::random::<16>()), 0), |l| (l.id.clone(), l.used));
            self.put_login(
                c,
                &Login {
                    id,
                    origin: item.origin.clone(),
                    username: item.username.clone(),
                    password: item.password.clone(),
                    note: item.note.clone(),
                    created: item.created,
                    modified: item.modified,
                    used,
                },
            )
        })
    }

    fn remove(&self, item: &PasswordItem) -> Result<()> {
        // Déjà supprimé partout ailleurs : rien à retenir.
        self.change(|c| {
            for login in self.logins_in(c)?.iter().filter(|l| l.origin == item.origin && l.username == item.username) {
                Self::delete(c, LOGIN, &login.id)?;
            }
            Ok(())
        })
    }
}

impl Login {
    fn into_item(self) -> PasswordItem {
        PasswordItem {
            origin: self.origin,
            username: self.username,
            password: self.password,
            note: self.note,
            created: self.created,
            modified: self.modified,
        }
    }
}

impl Stored {
    fn into_login(self, id: String) -> Login {
        Login {
            id,
            origin: self.origin,
            username: self.username,
            password: self.password,
            note: self.note,
            created: self.created,
            modified: self.modified,
            used: self.used,
        }
    }
}

impl From<&Login> for Stored {
    fn from(login: &Login) -> Self {
        Self {
            origin: login.origin.clone(),
            username: login.username.clone(),
            password: login.password.clone(),
            note: login.note.clone(),
            created: login.created,
            modified: login.modified,
            used: login.used,
        }
    }
}

/// Ce que le coffre accepte, d'où que cela vienne (page, fichier, autre appareil).
fn check(origin: &str, username: &str, password: &Secret, note: Option<&Secret>) -> Result<()> {
    ensure!(site::origin_of(origin).as_deref() == Some(origin), "site invalide");
    ensure!(titanfox_pages::passwords::clean_username(username).as_deref() == Some(username), "identifiant invalide");
    ensure!(titanfox_pages::passwords::valid_password(password), "mot de passe vide ou trop long");
    ensure!(note.is_none_or(|note| note.expose().len() <= MAX_NOTE), "note trop longue");
    Ok(())
}

/// Données authentifiées avec un enregistrement : sa place exacte.
fn context(vault: &str, kind: &str, id: &str) -> Vec<u8> {
    format!("titanfox-passwords/{FORMAT}/{vault}/{kind}/{id}").into_bytes()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Fichier lisible par l'utilisateur seul (macOS ; sous Windows, le dossier du
/// profil a déjà ces droits).
fn restrict(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::passwords::key::Fake;

    /// Dossier d'essai, supprimé à la fin.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("titanfox-coffre-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub fn vault(&self) -> Vault {
            Vault::open_with(&self.0, &Fake(1)).unwrap()
        }

        fn raw(&self) -> Connection {
            Connection::open(self.0.join(FILE)).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SITE: &str = "https://exemple.fr";

    fn names(vault: &Vault, page: &str) -> Vec<(String, Fit)> {
        vault.for_page(page).unwrap().into_iter().map(|(l, fit)| (l.username, fit)).collect()
    }

    #[test]
    fn logins_survive_a_restart_and_nothing_is_readable() {
        let folder = Folder::new("relance");
        {
            let vault = folder.vault();
            assert_eq!(vault.save(SITE, "camille", &"tres-secret".into(), Some(&"ma-note".into()), 10).unwrap(), Saved::Added);
            assert_eq!(vault.save(SITE, "camille", &"tres-secret".into(), None, 11).unwrap(), Saved::Same);
            vault.set_never("https://jamais.fr", true).unwrap();
        }
        let vault = folder.vault();
        let logins = vault.logins().unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!((logins[0].password.expose(), logins[0].note.expose()), ("tres-secret", "ma-note"));
        assert_eq!(vault.never().unwrap(), ["https://jamais.fr"]);
        drop(vault);
        // Ni site, ni nom, ni mot de passe dans les fichiers.
        for entry in std::fs::read_dir(&folder.0).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for word in ["tres-secret", "camille", "exemple.fr", "jamais.fr", "ma-note"] {
                assert!(!text.contains(word), "« {word} » en clair");
            }
        }
        assert!(!format!("{logins:?}").contains("tres-secret"));
    }

    #[test]
    fn altered_moved_or_foreign_records_are_refused() {
        let folder = Folder::new("alteration");
        let vault = folder.vault();
        vault.save(SITE, "a", &"un".into(), None, 1).unwrap();
        vault.save(SITE, "b", &"deux".into(), None, 1).unwrap();
        let raw = folder.raw();
        let rows = || -> Vec<(String, Vec<u8>)> {
            let mut statement = raw.prepare("SELECT id, sealed FROM records WHERE kind = 'login' ORDER BY id").unwrap();
            statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        let write = |id: &str, sealed: &[u8]| {
            raw.execute("UPDATE records SET sealed = ?2 WHERE id = ?1", params![id, sealed]).unwrap();
        };
        let honest = rows();
        // Même contenu, deux nonces : chaque chiffrement diffère.
        assert_ne!(honest[0].1[..12], honest[1].1[..12]);
        // La longueur ne trahit pas celle du mot de passe.
        assert_eq!(honest[0].1.len(), honest[1].1.len());

        // Un octet changé, où qu'il soit.
        for position in [0, 12, honest[0].1.len() - 1] {
            let mut sealed = honest[0].1.clone();
            sealed[position] ^= 1;
            write(&honest[0].0, &sealed);
            assert_eq!(vault.logins().unwrap().len(), 1, "octet {position}");
            assert_eq!(vault.damaged().unwrap(), 1);
            // La synchronisation ne prend pas ce manque pour une suppression.
            assert!(vault.list().is_err());
        }
        // Mis à la place d'un autre : le mot de passe ne change pas de main.
        write(&honest[0].0, &honest[1].1);
        assert_eq!(vault.logins().unwrap().len(), 1);
        write(&honest[0].0, &honest[0].1);
        assert_eq!(vault.logins().unwrap().len(), 2);
        // D'un autre genre.
        raw.execute("UPDATE records SET kind = 'never' WHERE id = ?1", [&honest[0].0]).unwrap();
        assert!(vault.never().unwrap().is_empty());
        // D'un autre coffre, même clé comprise.
        let other = Vault { connection: Mutex::new(Connection::open_in_memory().unwrap()), name: "autre".into(), key: vault.key.clone() };
        assert!(other.unseal::<Stored>(LOGIN, &honest[1].0, &honest[1].1).is_err());
        assert!(vault.unseal::<Stored>(LOGIN, &honest[1].0, &honest[1].1).is_ok());
    }

    #[test]
    fn the_key_of_another_user_opens_nothing() {
        let folder = Folder::new("utilisateur");
        folder.vault().save(SITE, "a", &"un".into(), None, 1).unwrap();
        assert!(Vault::open_with(&folder.0, &Fake(2)).is_err());
        // La clé disparue n'est jamais remplacée par une neuve.
        folder.raw().execute("DELETE FROM vault", []).unwrap();
        assert!(Vault::open_with(&folder.0, &Fake(1)).is_err());
        // Mis de côté, rien n'est perdu et un coffre neuf s'ouvre.
        let aside = Vault::set_aside(&folder.0).unwrap();
        assert!(aside.is_file() && !Vault::exists(&folder.0));
        assert!(folder.vault().logins().unwrap().is_empty());
    }

    #[test]
    fn a_page_only_gets_its_own_logins() {
        let folder = Folder::new("page");
        let vault = folder.vault();
        vault.save(SITE, "vieux", &"x".into(), None, 1).unwrap();
        vault.save(SITE, "neuf", &"x".into(), None, 2).unwrap();
        vault.save("https://compte.exemple.fr", "cousin", &"x".into(), None, 3).unwrap();
        vault.save("http://exemple.fr", "clair", &"x".into(), None, 4).unwrap();
        vault.save("https://pirate.net", "pirate", &"x".into(), None, 5).unwrap();
        assert_eq!(
            names(&vault, SITE),
            [("neuf".to_owned(), Fit::Exact), ("vieux".to_owned(), Fit::Exact), ("cousin".to_owned(), Fit::Related)]
        );
        assert_eq!(names(&vault, "http://exemple.fr"), [("clair".to_owned(), Fit::Exact)]);
        assert!(names(&vault, "https://exemple.fr.mechant.org").is_empty());
        // Le dernier utilisé passe devant, sans compter comme un changement.
        let old = vault.logins().unwrap().into_iter().find(|l| l.username == "vieux").unwrap();
        vault.mark_used(&old.id, 50).unwrap();
        assert_eq!(names(&vault, SITE)[0].0, "vieux");
        assert_eq!(vault.login(&old.id).unwrap().unwrap().modified, old.modified);
    }

    #[test]
    fn edits_keep_one_login_per_name() {
        let folder = Folder::new("edition");
        let vault = folder.vault();
        vault.save(SITE, "a", &"un".into(), None, 1).unwrap();
        vault.save(SITE, "b", &"deux".into(), None, 1).unwrap();
        let id = vault.logins().unwrap()[0].id.clone();
        assert!(vault.update(&id, "b", None, None, 5).is_err(), "nom déjà pris");
        vault.update(&id, "c", None, None, 5).unwrap();
        let login = vault.login(&id).unwrap().unwrap();
        assert_eq!((login.username.as_str(), login.password.expose(), login.modified), ("c", "un", 5));
        assert_eq!(vault.save(SITE, "c", &"trois".into(), None, 6).unwrap(), Saved::Updated);
        vault.remove(&id, 7).unwrap();
        assert!(vault.login(&id).unwrap().is_none());
        assert_eq!(vault.logins().unwrap().len(), 1);
    }

    #[test]
    fn nonsense_is_not_stored() {
        let folder = Folder::new("refus");
        let vault = folder.vault();
        assert!(vault.save("exemple.fr", "a", &"x".into(), None, 1).is_err());
        assert!(vault.save("https://exemple.fr/chemin", "a", &"x".into(), None, 1).is_err());
        assert!(vault.save("file:///c", "a", &"x".into(), None, 1).is_err());
        assert!(vault.save(SITE, "a\nb", &"x".into(), None, 1).is_err());
        assert!(vault.save(SITE, "a", &"".into(), None, 1).is_err());
        assert!(vault.set_never("n'importe quoi", true).is_err());
        assert!(vault.logins().unwrap().is_empty());
    }

    #[test]
    fn synchronisation_keeps_the_newest_and_remembers_deletions() {
        let folder = Folder::new("sync");
        let vault = folder.vault();
        let item = |password: &str, modified| PasswordItem {
            origin: SITE.into(),
            username: "camille".into(),
            password: password.into(),
            created: 1,
            modified,
            ..PasswordItem::default()
        };
        vault.apply(&item("un", 10)).unwrap();
        vault.apply(&item("plus-ancien", 5)).unwrap();
        assert_eq!(vault.list().unwrap(), [item("un", 10)]);
        vault.apply(&item("plus-récent", 20)).unwrap();
        assert_eq!(vault.list().unwrap(), [item("plus-récent", 20)]);
        // Supprimé ici : une version plus ancienne ne revient pas, une plus récente si.
        let id = vault.logins().unwrap()[0].id.clone();
        Vault::remove(&vault, &id, 30).unwrap();
        vault.apply(&item("revenant", 25)).unwrap();
        assert!(vault.list().unwrap().is_empty());
        vault.apply(&item("recréé", 40)).unwrap();
        assert_eq!(vault.list().unwrap(), [item("recréé", 40)]);
        // Supprimé ailleurs.
        PasswordHost::remove(&vault, &item("recréé", 40)).unwrap();
        assert!(vault.list().unwrap().is_empty());
        // Reçu d'un autre appareil, mais vérifié quand même.
        assert!(vault.apply(&PasswordItem { origin: "javascript:x".into(), ..item("x", 50) }).is_err());
    }

    #[test]
    fn two_windows_share_one_vault() {
        let folder = Folder::new("partage");
        let (a, b) = (folder.vault(), folder.vault());
        a.save(SITE, "a", &"x".into(), None, 1).unwrap();
        assert_eq!(b.logins().unwrap().len(), 1);
        b.save(SITE, "b", &"x".into(), None, 1).unwrap();
        assert_eq!(a.logins().unwrap().len(), 2);
    }
}
