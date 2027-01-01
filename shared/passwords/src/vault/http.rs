//! Identifiants des serveurs protégés par mot de passe (« htaccess »), dans
//! le même coffre. Un genre à part : le même site peut avoir un compte dans
//! sa page et un autre, différent, devant sa page.
//!
//! Propres à cet appareil : pas encore synchronisés.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use titanfox_core::sync::crypto;

use super::{Secret, Vault, hex};

const KIND: &str = "http";
/// Au-delà, ce n'est pas ce qu'un serveur ou une personne écrit.
const MAX_TEXT: usize = 1000;

/// Identifiants gardés pour un serveur et le domaine qu'il annonce.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpLogin {
    pub id: String,
    /// « https://exemple.fr », avec le port s'il est particulier.
    pub server: String,
    /// Nom donné par le serveur à ce qu'il protège ; peut être vide.
    pub realm: String,
    pub username: String,
    pub password: Secret,
}

#[derive(Deserialize, Serialize)]
struct Stored {
    server: String,
    realm: String,
    username: String,
    password: Secret,
    modified: i64,
}

impl Vault {
    /// Tous, par serveur.
    pub fn http_logins(&self) -> Result<Vec<HttpLogin>> {
        let mut logins: Vec<HttpLogin> = self
            .change(|c| self.read::<Stored>(c, KIND))?
            .into_iter()
            .map(|(id, Stored { server, realm, username, password, .. })| HttpLogin { id, server, realm, username, password })
            .collect();
        logins.sort_by(|a, b| (&a.server, &a.realm).cmp(&(&b.server, &b.realm)));
        Ok(logins)
    }

    /// Ceux de ce serveur, pour ce qu'il protège. Jamais ceux d'un voisin.
    pub fn http_login(&self, server: &str, realm: &str) -> Result<Option<HttpLogin>> {
        Ok(self.http_logins()?.into_iter().find(|login| login.server == server && login.realm == realm))
    }

    /// Garde ces identifiants, à la place des précédents.
    pub fn save_http_login(&self, server: &str, realm: &str, username: &str, password: &Secret, now: i64) -> Result<()> {
        ensure!(!server.is_empty(), "serveur inconnu");
        ensure!([server, realm, username, password.expose()].iter().all(|text| text.len() <= MAX_TEXT), "identifiants trop longs");
        self.change(|c| {
            let known = self.read::<Stored>(c, KIND)?.into_iter().find(|(_, old)| old.server == server && old.realm == realm);
            let id = known.map_or_else(|| hex(&crypto::random::<16>()), |(id, _)| id);
            let stored = Stored {
                server: server.to_owned(),
                realm: realm.to_owned(),
                username: username.to_owned(),
                password: password.clone(),
                modified: now,
            };
            self.put(c, KIND, &id, &stored)
        })
    }

    pub fn remove_http_login(&self, id: &str) -> Result<()> {
        self.change(|c| Self::delete(c, KIND, id))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Folder;

    #[test]
    fn each_server_keeps_its_own_and_nothing_is_readable() {
        let folder = Folder::new("htaccess");
        {
            let vault = folder.vault();
            vault.save_http_login("https://exemple.fr", "Coulisses", "camille", &"premier-essai".into(), 1).unwrap();
            vault.save_http_login("https://exemple.fr", "Coulisses", "camille", &"terrier-secret".into(), 2).unwrap();
            vault.save_http_login("https://exemple.fr", "Archives", "camille", &"autre".into(), 3).unwrap();
            // Le compte de la page, lui, ne bouge pas.
            vault.save("https://exemple.fr", "camille", &"compte".into(), None, 4).unwrap();
        }
        let vault = folder.vault();
        assert_eq!(vault.http_logins().unwrap().len(), 2, "le nouveau mot de passe remplace l'ancien");
        let known = vault.http_login("https://exemple.fr", "Coulisses").unwrap().unwrap();
        assert_eq!(known.password.expose(), "terrier-secret");
        assert_eq!(vault.logins().unwrap()[0].password.expose(), "compte");
        for (server, realm) in [
            ("http://exemple.fr", "Coulisses"),
            ("https://exemple.fr:8443", "Coulisses"),
            ("https://www.exemple.fr", "Coulisses"),
            ("https://exemple.fr", "Autre"),
        ] {
            assert!(vault.http_login(server, realm).unwrap().is_none(), "{server} {realm}");
        }
        vault.remove_http_login(&known.id).unwrap();
        assert!(vault.http_login("https://exemple.fr", "Coulisses").unwrap().is_none());
        drop(vault);
        for entry in std::fs::read_dir(&folder.0).unwrap() {
            let text = String::from_utf8_lossy(&std::fs::read(entry.unwrap().path()).unwrap()).into_owned();
            assert!(!text.contains("terrier-secret") && !text.contains("exemple.fr"), "en clair");
        }
    }
}
