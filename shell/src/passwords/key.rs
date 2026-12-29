//! Clé du coffre, protégée par le système : elle ne s'ouvre que dans la
//! session de l'utilisateur, sur cet ordinateur.
//!
//! - Windows : la clé, chiffrée par DPAPI, est rangée dans le coffre ;
//! - macOS : la clé est dans le Trousseau, le coffre n'en a que le nom ;
//! - ailleurs : rien de tel n'est prévu, le coffre refuse de s'ouvrir plutôt
//!   que de garder la clé en clair.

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

/// Protection de ce système.
pub struct System;

#[cfg(any(windows, target_os = "macos"))]
fn exactly_32(bytes: &[u8]) -> Result<Key> {
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| anyhow::anyhow!("clé du coffre de taille inattendue"))?;
    Ok(Zeroizing::new(bytes))
}

#[cfg(windows)]
impl Protector for System {
    fn protect(&self, vault: &str, key: &Key) -> Result<Vec<u8>> {
        // Le résultat est chiffré : rien à effacer.
        dpapi(&key[..], vault, true).map(|sealed| sealed.to_vec())
    }

    fn unprotect(&self, vault: &str, kept: &[u8]) -> Result<Key> {
        exactly_32(&dpapi(kept, vault, false)?)
    }
}

/// DPAPI, liée à la session Windows de l'utilisateur et à ce coffre
/// (entropie : elle évite qu'un blob d'un autre usage soit accepté, elle
/// n'arrête pas un programme lancé par l'utilisateur).
#[cfg(windows)]
fn dpapi(data: &[u8], vault: &str, protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    use anyhow::Context;
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::PCWSTR;
    use zeroize::Zeroize;

    let entropy = format!("titanfox-passwords/1/{vault}");
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 };
    let (input, entropy) = (blob(data), blob(entropy.as_bytes()));
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` et `entropy` pointent sur des tampons vivants pendant
    // l'appel, que Windows ne modifie pas ; `output` est alloué par le système,
    // copié, effacé puis libéré par `LocalFree`.
    unsafe {
        if protect {
            CryptProtectData(&input, PCWSTR::null(), Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
                .context("Windows n'a pas pu protéger la clé du coffre")?;
        } else {
            CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
                .context("coffre créé par un autre utilisateur ou sur un autre ordinateur")?;
        }
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(copy)
    }
}

/// Nom du service dans le Trousseau.
#[cfg(target_os = "macos")]
const SERVICE: &str = "TitanFox : coffre des mots de passe";

#[cfg(target_os = "macos")]
impl Protector for System {
    fn protect(&self, vault: &str, key: &Key) -> Result<Vec<u8>> {
        use anyhow::Context;
        security_framework::passwords::set_generic_password(SERVICE, vault, &key[..])
            .context("le Trousseau a refusé la clé du coffre")?;
        Ok(b"trousseau".to_vec())
    }

    fn unprotect(&self, vault: &str, _kept: &[u8]) -> Result<Key> {
        use anyhow::Context;
        let bytes = security_framework::passwords::get_generic_password(SERVICE, vault)
            .context("clé du coffre absente du Trousseau, ou accès refusé")?;
        exactly_32(&Zeroizing::new(bytes))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Protector for System {
    fn protect(&self, _vault: &str, _key: &Key) -> Result<Vec<u8>> {
        anyhow::bail!("le gestionnaire de mots de passe n'existe que sous Windows et macOS")
    }

    fn unprotect(&self, _vault: &str, _kept: &[u8]) -> Result<Key> {
        anyhow::bail!("le gestionnaire de mots de passe n'existe que sous Windows et macOS")
    }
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trips_and_is_bound_to_the_vault() {
        let key: Key = Zeroizing::new([7; 32]);
        let kept = System.protect("a", &key).unwrap();
        assert!(!kept.windows(32).any(|part| part == [7; 32]));
        assert_eq!(*System.unprotect("a", &kept).unwrap(), [7; 32]);
        assert!(System.unprotect("b", &kept).is_err());
    }
}
