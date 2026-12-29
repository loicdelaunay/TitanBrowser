//! Clé du coffre. Elle n'est jamais gardée en clair : chaque système la
//! protège à sa façon (DPAPI, Trousseau, Keystore d'Android).

use anyhow::Result;
use zeroize::Zeroizing;

pub type Key = Zeroizing<[u8; 32]>;

/// Protection d'une clé par le système. `vault` : identifiant du coffre, lié
/// à la protection (une clé d'un autre coffre est refusée).
pub trait Protector: Send + Sync {
    /// Ce qu'il faut garder dans le coffre pour retrouver la clé.
    fn protect(&self, vault: &str, key: &Key) -> Result<Vec<u8>>;
    fn unprotect(&self, vault: &str, kept: &[u8]) -> Result<Key>;
}

/// Protection simulée des essais : un masque lié au coffre et à un « utilisateur ».
#[cfg(test)]
pub struct Fake(pub u8);

#[cfg(test)]
impl Protector for Fake {
    fn protect(&self, vault: &str, key: &Key) -> Result<Vec<u8>> {
        Ok(titanfox_core::sync::crypto::seal(&[self.0; 32], &key[..], vault.as_bytes()))
    }

    fn unprotect(&self, vault: &str, kept: &[u8]) -> Result<Key> {
        let bytes = titanfox_core::sync::crypto::open(&[self.0; 32], kept, vault.as_bytes())?;
        Ok(Zeroizing::new(bytes.try_into().map_err(|_| anyhow::anyhow!("taille"))?))
    }
}
