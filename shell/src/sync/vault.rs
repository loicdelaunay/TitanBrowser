//! Connexion de synchronisation conservée sur cet appareil : chiffrée par
//! Windows (DPAPI, liée à la session de l'utilisateur), simple fichier aux
//! droits restreints ailleurs.

use std::path::Path;

use anyhow::{Context, Result};
use titanfox_core::sync::account::Credentials;

const VAULT: &str = "sync-account.bin";

/// Lit la connexion enregistrée, s'il y en a une.
pub fn load(profile_dir: &Path) -> Option<Credentials> {
    let sealed = std::fs::read(profile_dir.join(VAULT)).ok()?;
    let plain = protect::unprotect(&sealed).map_err(|error| log::warn!("connexion de synchronisation illisible : {error:#}")).ok()?;
    serde_json::from_slice(&plain).ok()
}

pub fn save(profile_dir: &Path, credentials: &Credentials) -> Result<()> {
    let plain = serde_json::to_vec(credentials)?;
    let path = profile_dir.join(VAULT);
    std::fs::write(&path, protect::protect(&plain)?).with_context(|| format!("écriture de {}", path.display()))?;
    // Hors de Windows, le fichier n'est pas chiffré : l'utilisateur seul le lit.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn forget(profile_dir: &Path) {
    let _ = std::fs::remove_file(profile_dir.join(VAULT));
}

/// Protection par le système : DPAPI sous Windows (lié à la session de
/// l'utilisateur), simple copie ailleurs (droits du fichier restreints).
mod protect {
    use anyhow::Result;

    #[cfg(windows)]
    pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
        transform(plain, true)
    }

    #[cfg(windows)]
    pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
        transform(sealed, false)
    }

    #[cfg(windows)]
    fn transform(data: &[u8], protect: bool) -> Result<Vec<u8>> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        };
        use windows::core::PCWSTR;

        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `input` pointe sur `data`, vivant pendant l'appel ; `output`
        // est alloué par le système et libéré par `LocalFree` après copie.
        unsafe {
            if protect {
                CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
            } else {
                CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
            }
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            Ok(bytes)
        }
    }

    #[cfg(not(windows))]
    pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
        Ok(plain.to_vec())
    }

    #[cfg(not(windows))]
    pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>> {
        Ok(sealed.to_vec())
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_kept_between_launches() {
        let dir = std::env::temp_dir().join(format!("titanfox-sync-vault-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let credentials = Credentials {
            server: "https://sync.exemple.fr".into(),
            login: "moi@exemple.fr".into(),
            account_id: "a".into(),
            device_id: "d".into(),
            token: "t".into(),
            master: vec![7; 32],
        };
        assert!(load(&dir).is_none());
        save(&dir, &credentials).unwrap();
        assert_eq!(load(&dir), Some(credentials));
        forget(&dir);
        assert!(load(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
