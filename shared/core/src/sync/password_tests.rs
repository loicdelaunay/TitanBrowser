//! Synchronisation des mots de passe sans serveur : ce que chaque appareil
//! retient, renvoie et supprime.

use std::sync::Mutex;

use super::*;
use crate::sync::data::{PASSWORDS, PasswordHost, PasswordItem};

/// Coffre simulé : identifiants, et suppressions datées.
#[derive(Default)]
struct Vault {
    items: Mutex<Vec<PasswordItem>>,
    deleted: Mutex<HashMap<String, i64>>,
}

/// Un appareil : son coffre et sa base.
struct Device {
    vault: Vault,
    store: Store,
}

impl PasswordHost for Vault {
    fn name(&self) -> String {
        "coffre".into()
    }

    fn list(&self) -> Result<Vec<PasswordItem>> {
        Ok(self.items.lock().unwrap().clone())
    }

    fn apply(&self, item: &PasswordItem) -> Result<()> {
        let mut items = self.items.lock().unwrap();
        let local = items.iter().find(|i| i.natural() == item.natural()).map(|i| i.modified);
        let deleted = self.deleted.lock().unwrap().get(&item.natural()).copied();
        if data::takes_incoming(item.modified, local, deleted) {
            items.retain(|i| i.natural() != item.natural());
            items.push(item.clone());
        }
        Ok(())
    }

    fn remove(&self, item: &PasswordItem) -> Result<()> {
        self.items.lock().unwrap().retain(|i| i.natural() != item.natural());
        Ok(())
    }
}

impl Device {
    fn new() -> Self {
        Self { vault: Vault::default(), store: Store::in_memory().unwrap() }
    }

    fn put(&self, password: &str, modified: i64) {
        *self.vault.items.lock().unwrap() = vec![item(password, modified)];
    }

    fn delete(&self, at: i64) {
        for item in self.vault.items.lock().unwrap().drain(..) {
            self.vault.deleted.lock().unwrap().insert(item.natural(), at);
        }
    }

    fn passwords(&self) -> Vec<String> {
        self.vault.items.lock().unwrap().iter().map(|i| i.password.expose().to_owned()).collect()
    }

    /// Envoie ce qui a changé : les enregistrements tels que les verraient
    /// les autres, datés de `now` par le serveur.
    fn push(&self, keys: &RecordKeys, now: i64) -> Vec<Record> {
        let writes = collect_passwords(&self.store, &self.vault, keys).unwrap();
        writes
            .iter()
            .map(|write| {
                match &write.json {
                    Some(json) => {
                        self.store.set_sync_state(PASSWORDS, &write.id, "", &password_fingerprint(keys, json)).unwrap()
                    },
                    None => self.store.remove_sync_state(PASSWORDS, &write.id).unwrap(),
                }
                Record {
                    collection: PASSWORDS.into(),
                    id: write.id.clone(),
                    revision: now,
                    modified: now,
                    deleted: write.json.is_none(),
                    payload: write.json.as_ref().map(|json| keys.seal(PASSWORDS, &write.id, json.as_bytes())),
                    device: None,
                }
            })
            .collect()
    }

    fn pull(&self, keys: &RecordKeys, records: &[Record]) -> Result<()> {
        for record in records {
            let json = match &record.payload {
                Some(payload) => Some(Zeroizing::new(String::from_utf8(keys.open(PASSWORDS, &record.id, payload)?)?)),
                None => None,
            };
            apply_password(&self.store, &self.vault, keys, record, json)?;
        }
        Ok(())
    }
}

fn item(password: &str, modified: i64) -> PasswordItem {
    PasswordItem {
        origin: "https://exemple.fr".into(),
        username: "camille".into(),
        password: password.into(),
        created: 1,
        modified,
        ..PasswordItem::default()
    }
}

fn keys() -> RecordKeys {
    RecordKeys::new(&crate::sync::crypto::random())
}

#[test]
fn passwords_travel_and_do_not_bounce() {
    let (a, b, keys) = (Device::new(), Device::new(), keys());
    a.put("un", 10);
    let sent = a.push(&keys, 10);
    assert_eq!(sent.len(), 1);
    b.pull(&keys, &sent).unwrap();
    assert_eq!(b.passwords(), ["un"]);
    // Le même état des deux côtés : rien à renvoyer.
    assert!(b.push(&keys, 11).is_empty());
    assert!(a.push(&keys, 11).is_empty());
}

#[test]
fn the_most_recent_change_wins() {
    let (a, b, keys) = (Device::new(), Device::new(), keys());
    a.put("un", 10);
    b.pull(&keys, &a.push(&keys, 10)).unwrap();
    // Changés tous les deux avant de se voir : A plus tôt que B.
    a.put("ancien", 20);
    b.put("récent", 30);
    b.pull(&keys, &a.push(&keys, 31)).unwrap();
    assert_eq!(b.passwords(), ["récent"], "la version d'ici, plus récente, reste");
    let back = b.push(&keys, 32);
    assert_eq!(back.len(), 1, "et elle repart");
    a.pull(&keys, &back).unwrap();
    assert_eq!(a.passwords(), ["récent"]);
    assert!(a.push(&keys, 33).is_empty());
}

#[test]
fn deletions_travel_unless_something_newer_exists() {
    let (a, b, keys) = (Device::new(), Device::new(), keys());
    a.put("un", 10);
    b.pull(&keys, &a.push(&keys, 10)).unwrap();
    a.delete(20);
    let deletion = a.push(&keys, 20);
    assert!(deletion.len() == 1 && deletion[0].deleted);
    b.pull(&keys, &deletion).unwrap();
    assert!(b.passwords().is_empty());
    assert!(b.push(&keys, 21).is_empty());

    // Changé sur B après la suppression sur A : gardé, et il revient sur A.
    let (a, b) = (Device::new(), Device::new());
    a.put("un", 10);
    b.pull(&keys, &a.push(&keys, 10)).unwrap();
    a.delete(20);
    b.put("changé", 30);
    b.pull(&keys, &a.push(&keys, 20)).unwrap();
    assert_eq!(b.passwords(), ["changé"]);
    a.pull(&keys, &b.push(&keys, 31)).unwrap();
    assert_eq!(a.passwords(), ["changé"]);

    // Supprimé sur A après un changement plus ancien de B : reste supprimé, et
    // la suppression repart.
    let (a, b) = (Device::new(), Device::new());
    a.put("un", 10);
    b.pull(&keys, &a.push(&keys, 10)).unwrap();
    b.put("changé", 15);
    a.delete(20);
    a.pull(&keys, &b.push(&keys, 21)).unwrap();
    assert!(a.passwords().is_empty());
    let deletion = a.push(&keys, 22);
    assert!(deletion.len() == 1 && deletion[0].deleted);
    b.pull(&keys, &deletion).unwrap();
    assert!(b.passwords().is_empty());
}

#[test]
fn nothing_readable_stays_in_the_database_or_the_logs() {
    let (a, keys) = (Device::new(), keys());
    a.put("tres-secret", 10);
    a.push(&keys, 10);
    for (id, (natural, hash)) in a.store.sync_states(PASSWORDS).unwrap() {
        assert!(natural.is_empty(), "ni site ni nom en clair");
        // L'empreinte dépend de la clé du compte : on ne peut pas s'en servir
        // pour essayer des mots de passe.
        let json = serde_json::to_string(&item("tres-secret", 10)).unwrap();
        assert_ne!(hash, data::hash(&json));
        assert!(!id.contains("camille"));
    }
    a.put("autre-secret", 11);
    let writes = collect_passwords(&a.store, &a.vault, &keys).unwrap();
    let shown = format!("{writes:?} {:?}", a.vault.list().unwrap());
    assert!(!shown.contains("autre-secret"), "{shown}");
}

#[test]
fn a_record_moved_by_the_server_is_refused() {
    let (a, b, keys) = (Device::new(), Device::new(), keys());
    a.put("un", 10);
    let mut sent = a.push(&keys, 10);
    // Déplacé : le chiffrement ne s'ouvre plus.
    let honest = sent[0].clone();
    sent[0].id = keys.record_id(PASSWORDS, "https://pirate.net\ncamille");
    assert!(b.pull(&keys, &sent).is_err());
    // Contenu d'un autre site rangé sous cette place : refusé aussi.
    let json = Zeroizing::new(serde_json::to_string(&PasswordItem { origin: "https://pirate.net".into(), ..item("x", 1) }).unwrap());
    assert!(apply_password(&b.store, &b.vault, &keys, &honest, Some(json)).is_err());
    let error = apply_password(&b.store, &b.vault, &keys, &honest, Some(Zeroizing::new(r#"{"modified":"tres-secret"}"#.into()))).unwrap_err();
    assert!(!format!("{error:#}").contains("tres-secret"));
    assert!(b.passwords().is_empty());
}

/// Coffre recréé (fichier perdu, clé d'un autre ordinateur) : son vide ne
/// supprime rien ailleurs.
#[test]
fn a_new_vault_does_not_empty_the_others() {
    let (a, keys) = (Device::new(), keys());
    assert!(is_new_vault(&a.store, "un").unwrap());
    a.store.set_value(KV_VAULT, "un").unwrap();
    a.put("un", 10);
    a.push(&keys, 10);
    assert!(!is_new_vault(&a.store, "un").unwrap());
    a.vault.items.lock().unwrap().clear();
    assert!(is_new_vault(&a.store, "deux").unwrap());
    assert!(a.push(&keys, 20).is_empty(), "aucune suppression envoyée");
    // Désactivé puis réactivé : tout est relu aussi.
    a.store.set_value(KV_VAULT, "").unwrap();
    assert!(!is_new_vault(&a.store, "").unwrap());
    assert!(is_new_vault(&a.store, "deux").unwrap());
}
