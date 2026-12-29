//! Adresses et cartes bancaires, dans le même coffre que les mots de passe :
//! même clé, même chiffrement, d'autres genres d'enregistrements. Rien ne
//! change dans la forme de la base : une version de TitanFox qui ne les
//! connaît pas les laisse où ils sont.
//!
//! Pas encore synchronisés : chacun a pourtant un identifiant qui ne change
//! jamais et ses dates, pour le jour où ils le seront.

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use titanfox_core::sync::crypto;
use titanfox_pages::forms::{Address, Card};

use super::{NeverSite, Vault, hex, site};

const MAX_LABEL: usize = 60;

/// Ce que le coffre garde en plus des mots de passe.
pub trait Item: Clone + DeserializeOwned + PartialEq + Serialize {
    /// Genre des enregistrements, et des sites où ne plus rien proposer.
    const KIND: &'static str;
    const NEVER: &'static str;

    /// Vérifie et nettoie, d'où que cela vienne (page ou saisie).
    fn checked(self) -> Result<Self>;
    /// Déjà enregistré sous un autre identifiant ?
    fn duplicates(&self, other: &Self) -> bool;
}

impl Item for Address {
    const KIND: &'static str = "address";
    const NEVER: &'static str = "never-address";

    fn checked(self) -> Result<Self> {
        let address = self.cleaned().context("adresse invalide : un champ est trop long, ou le pays est inconnu")?;
        ensure!(!address.is_empty(), "adresse vide");
        Ok(address)
    }

    fn duplicates(&self, other: &Self) -> bool {
        self == other
    }
}

impl Item for Card {
    const KIND: &'static str = "card";
    const NEVER: &'static str = "never-card";

    fn checked(self) -> Result<Self> {
        Card::checked(self.holder.expose(), self.number.expose(), self.month, self.year).map_err(|error| anyhow!(error))
    }

    fn duplicates(&self, other: &Self) -> bool {
        self.number == other.number
    }
}

/// Adresse ou carte enregistrée.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<T> {
    /// Tiré au hasard à la création ; ne change plus.
    pub id: String,
    /// Surnom donné par l'utilisateur (« Maison »), ou vide.
    pub label: String,
    pub value: T,
    pub created: i64,
    pub modified: i64,
    /// Dernier remplissage (0 : jamais).
    pub used: i64,
}

#[derive(Deserialize, Serialize)]
struct Stored<T> {
    #[serde(default)]
    label: String,
    value: T,
    created: i64,
    modified: i64,
    #[serde(default)]
    used: i64,
}

impl Vault {
    fn entries_in<T: Item>(&self, connection: &Connection) -> Result<Vec<Entry<T>>> {
        let stored = self.read::<Stored<T>>(connection, T::KIND)?;
        Ok(stored
            .into_iter()
            .map(|(id, Stored { label, value, created, modified, used })| Entry { id, label, value, created, modified, used })
            .collect())
    }

    fn put_entry<T: Item>(&self, connection: &Connection, entry: Entry<T>) -> Result<()> {
        let Entry { id, label, value, created, modified, used } = entry;
        self.put(connection, T::KIND, &id, &Stored { label, value, created, modified, used })
    }

    /// Toutes les adresses, ou toutes les cartes : la dernière utilisée d'abord.
    pub fn entries<T: Item>(&self) -> Result<Vec<Entry<T>>> {
        let mut entries = self.change(|c| self.entries_in::<T>(c))?;
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.used.max(entry.modified)));
        Ok(entries)
    }

    pub fn entry<T: Item>(&self, id: &str) -> Result<Option<Entry<T>>> {
        Ok(self.change(|c| self.entries_in::<T>(c))?.into_iter().find(|entry| entry.id == id))
    }

    /// Enregistre `value` : nouvelle si `id` est absent, sinon à la place de
    /// l'ancienne. `label` absent : surnom inchangé.
    pub fn save_entry<T: Item>(&self, id: Option<&str>, label: Option<&str>, value: T, now: i64) -> Result<()> {
        let value = value.checked()?;
        let label = label.map(|label| titanfox_pages::passwords::clean_username(label).filter(|l| l.len() <= MAX_LABEL).context("surnom trop long")).transpose()?;
        self.change(|c| {
            let entries = self.entries_in::<T>(c)?;
            ensure!(!entries.iter().any(|entry| Some(entry.id.as_str()) != id && entry.value.duplicates(&value)), "déjà dans le coffre");
            let entry = match id {
                None => Entry { id: hex(&crypto::random::<16>()), label: label.unwrap_or_default(), value, created: now, modified: now, used: 0 },
                Some(id) => {
                    let old = entries.into_iter().find(|entry| entry.id == id).context("supprimé entre-temps")?;
                    let label = label.unwrap_or_else(|| old.label.clone());
                    if old.value == value && old.label == label {
                        return Ok(());
                    }
                    Entry { label, value, modified: now.max(old.modified + 1), ..old }
                },
            };
            self.put_entry(c, entry)
        })
    }

    /// Nombre d'enregistrements altérés, donc illisibles.
    pub fn damaged_entries<T: Item>(&self) -> Result<usize> {
        self.change(|c| {
            let all: i64 = c.query_row("SELECT count(*) FROM records WHERE kind = ?1", [T::KIND], |row| row.get(0))?;
            Ok((all as usize).saturating_sub(self.entries_in::<T>(c)?.len()))
        })
    }

    pub fn remove_entry<T: Item>(&self, id: &str) -> Result<()> {
        self.change(|c| Self::delete(c, T::KIND, id))
    }

    /// Note un remplissage, pour l'ordre de la liste (jamais en navigation privée).
    pub fn mark_entry_used<T: Item>(&self, id: &str, now: i64) -> Result<()> {
        self.change(|c| match self.entries_in::<T>(c)?.into_iter().find(|entry| entry.id == id) {
            Some(entry) => self.put_entry(c, Entry { used: now, ..entry }),
            None => Ok(()),
        })
    }

    /// Sites où ne jamais proposer d'enregistrer une adresse (ou une carte).
    pub fn never_entries<T: Item>(&self) -> Result<Vec<String>> {
        let mut sites: Vec<String> = self.change(|c| self.read::<NeverSite>(c, T::NEVER))?.into_iter().map(|(_, site)| site.origin).collect();
        sites.sort();
        Ok(sites)
    }

    pub fn set_never_entry<T: Item>(&self, origin: &str, never: bool) -> Result<()> {
        ensure!(site::origin_of(origin).as_deref() == Some(origin), "site invalide");
        self.change(|c| {
            for (id, site) in self.read::<NeverSite>(c, T::NEVER)? {
                if site.origin == origin {
                    Self::delete(c, T::NEVER, &id)?;
                }
            }
            if never {
                self.put(c, T::NEVER, &hex(&crypto::random::<16>()), &NeverSite { origin: origin.to_owned() })?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Folder;
    use super::*;

    fn address(line1: &str) -> Address {
        Address { given_name: "Camille".into(), family_name: "Essai".into(), line1: line1.into(), city: "Paris".into(), country: "France".into(), ..Address::default() }
    }

    /// Numéro d'essai public, sans compte derrière.
    fn card() -> Card {
        Card { holder: "Camille Essai".into(), number: "4242 4242 4242 4242".into(), month: 4, year: 2030 }
    }

    #[test]
    fn addresses_and_cards_survive_a_restart_and_nothing_is_readable() {
        let folder = Folder::new("portefeuille");
        {
            let vault = folder.vault();
            vault.save_entry(None, Some("Maison"), address("12 rue des Lilas"), 10).unwrap();
            vault.save_entry(None, None, card(), 10).unwrap();
            vault.set_never_entry::<Card>("https://jamais.fr", true).unwrap();
            // Les mots de passe voisins n'en savent rien.
            assert!(vault.logins().unwrap().is_empty() && vault.never().unwrap().is_empty());
            assert_eq!(vault.damaged().unwrap(), 0);
        }
        let vault = folder.vault();
        let kept = vault.entries::<Address>().unwrap();
        assert_eq!((kept[0].label.as_str(), kept[0].value.country.as_str(), kept[0].created), ("Maison", "FR", 10));
        assert_eq!(vault.entries::<Card>().unwrap()[0].value.number.expose(), "4242424242424242");
        assert_eq!(vault.never_entries::<Card>().unwrap(), ["https://jamais.fr"]);
        assert!(vault.never_entries::<Address>().unwrap().is_empty());
        drop(vault);
        for entry in std::fs::read_dir(&folder.0).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for word in ["Lilas", "Camille", "4242", "Maison", "jamais.fr"] {
                assert!(!text.contains(word), "« {word} » en clair");
            }
        }
    }

    #[test]
    fn edits_keep_the_identifier_and_the_dates() {
        let folder = Folder::new("portefeuille-edition");
        let vault = folder.vault();
        vault.save_entry(None, Some("Maison"), address("1 rue A"), 10).unwrap();
        vault.save_entry(None, None, address("2 rue B"), 20).unwrap();
        let first = vault.entries::<Address>().unwrap().pop().unwrap();
        // Rien de changé : la date non plus.
        vault.save_entry(Some(&first.id), None, first.value.clone(), 30).unwrap();
        assert_eq!(vault.entry::<Address>(&first.id).unwrap().unwrap(), first);
        vault.save_entry(Some(&first.id), None, address("3 rue C"), 30).unwrap();
        let edited = vault.entry::<Address>(&first.id).unwrap().unwrap();
        assert_eq!((edited.label.as_str(), edited.value.line1.as_str(), edited.created, edited.modified), ("Maison", "3 rue C", 10, 30));
        // La dernière utilisée passe devant, sans compter comme un changement.
        let other = vault.entries::<Address>().unwrap().into_iter().find(|entry| entry.id != first.id).unwrap();
        vault.mark_entry_used::<Address>(&other.id, 50).unwrap();
        assert_eq!(vault.entries::<Address>().unwrap()[0].id, other.id);
        assert_eq!(vault.entry::<Address>(&other.id).unwrap().unwrap().modified, 20);
        vault.remove_entry::<Address>(&first.id).unwrap();
        assert_eq!(vault.entries::<Address>().unwrap().len(), 1);
        assert!(vault.save_entry(Some(&first.id), None, address("4 rue D"), 60).is_err(), "supprimée entre-temps");
    }

    #[test]
    fn nonsense_and_duplicates_are_not_stored() {
        let folder = Folder::new("portefeuille-refus");
        let vault = folder.vault();
        assert!(vault.save_entry(None, None, Address::default(), 1).is_err());
        assert!(vault.save_entry(None, None, address("a\nb"), 1).is_err());
        assert!(vault.save_entry(None, Some(&"x".repeat(100)), address("a"), 1).is_err());
        assert!(vault.save_entry(None, None, Card { number: "4242424242424241".into(), ..card() }, 1).is_err());
        assert!(vault.save_entry(None, None, Card { month: 13, ..card() }, 1).is_err());
        vault.save_entry(None, None, card(), 1).unwrap();
        assert!(vault.save_entry(None, None, Card { year: 2031, ..card() }, 1).is_err(), "même numéro");
        assert!(vault.set_never_entry::<Address>("n'importe quoi", true).is_err());
        assert_eq!(vault.entries::<Card>().unwrap().len(), 1);
        assert!(!format!("{:?}", vault.entries::<Card>().unwrap()).contains("4242"));
    }
}
