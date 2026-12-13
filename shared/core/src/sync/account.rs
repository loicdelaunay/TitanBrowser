//! Comptes de synchronisation : création, connexion, clé de secours,
//! réinitialisation et mot de passe (server/PROTOCOLE.md, § 3). Les fonctions
//! sont bloquantes (dérivation PBKDF2 et réseau) : à lancer en arrière-plan.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::api::{self, Api, DeviceInfo, Kdf};
use super::crypto::{self, Key, RecoveryKey};

/// Ce qu'un appareil connecté garde : de quoi parler au serveur et la clé
/// maîtresse (jamais le mot de passe). Conservé chiffré par Windows (DPAPI).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    pub server: String,
    pub login: String,
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    #[serde(with = "api::b64")]
    pub master: Vec<u8>,
}

impl Credentials {
    pub fn api(&self) -> Result<Api> {
        Api::new(&self.server, Some(&self.token))
    }

    pub fn master_key(&self) -> Result<Key> {
        self.master.clone().try_into().map_err(|_| anyhow::anyhow!("clé maîtresse corrompue"))
    }
}

fn new_kdf() -> Kdf {
    Kdf { algorithm: crypto::KDF_ALGORITHM.into(), iterations: crypto::DEFAULT_ITERATIONS, salt: crypto::random::<16>().to_vec() }
}

fn check_kdf(kdf: &Kdf) -> Result<()> {
    if kdf.algorithm != crypto::KDF_ALGORITHM {
        bail!("dérivation de clé « {} » inconnue de cette version de TitanFox", kdf.algorithm);
    }
    Ok(())
}

/// Nouveau mot de passe : paramètres de dérivation, clé d'authentification
/// et clé maîtresse scellée, prêts pour le serveur.
fn password_fields(password: &str, master: &Key) -> Result<serde_json::Value> {
    check_password(password)?;
    let kdf = new_kdf();
    let keys = crypto::derive_password(password, &kdf.salt, kdf.iterations)?;
    Ok(serde_json::json!({
        "kdf": kdf,
        "authKey": api::encode(&keys.auth),
        "wrappedKey": api::encode(&crypto::wrap_master(&keys.wrap, master)),
    }))
}

fn recovery_fields(recovery: &RecoveryKey, master: &Key) -> serde_json::Value {
    serde_json::json!({
        "authKey": api::encode(&recovery.auth_key()),
        "wrappedKey": api::encode(&crypto::wrap_master(&recovery.wrap_key(), master)),
    })
}

/// Règle minimale : le mot de passe protège aussi le chiffrement.
pub fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < 8 {
        bail!("le mot de passe doit faire au moins 8 caractères");
    }
    Ok(())
}

fn merge(mut base: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    if let (Some(base), serde_json::Value::Object(extra)) = (base.as_object_mut(), extra) {
        base.extend(extra);
    }
    base
}

/// Crée un compte. Renvoie la connexion et la clé de secours à montrer une fois.
pub fn register(server: &str, login: &str, password: &str, invite: Option<&str>, device: &str) -> Result<(Credentials, RecoveryKey)> {
    let api = Api::new(server, None)?;
    check_protocol(&api)?;
    let master: Key = crypto::random();
    let recovery = RecoveryKey::generate();
    let request = merge(
        serde_json::json!({
            "login": login.trim(),
            "invite": invite.map(str::trim).filter(|code| !code.is_empty()),
            "recovery": recovery_fields(&recovery, &master),
            "device": DeviceInfo::new(device),
        }),
        password_fields(password, &master)?,
    );
    let session = api.register(&request)?;
    Ok((credentials(&api, login, session, &master), recovery))
}

/// Connecte cet appareil à un compte existant.
pub fn login(server: &str, login: &str, password: &str, device: &str, device_id: Option<&str>) -> Result<Credentials> {
    let api = Api::new(server, None)?;
    check_protocol(&api)?;
    let kdf = api.prelogin(login.trim())?;
    check_kdf(&kdf)?;
    let keys = crypto::derive_password(password, &kdf.salt, kdf.iterations)?;
    let session = api.login(login.trim(), &keys.auth, &DeviceInfo::new(device), device_id)?;
    let wrapped = session.wrapped_key.clone().context("le serveur n'a pas rendu la clé du compte")?;
    let master = crypto::unwrap_master(&keys.wrap, &wrapped).context("clé du compte illisible avec ce mot de passe")?;
    Ok(credentials(&api, login, session, &master))
}

/// Mot de passe oublié : la clé de secours rouvre la clé maîtresse, puis un
/// nouveau mot de passe la scelle. Les autres appareils sont déconnectés.
pub fn recover(server: &str, login: &str, recovery_text: &str, new_password: &str, device: &str) -> Result<Credentials> {
    check_password(new_password)?;
    let recovery = RecoveryKey::parse(recovery_text)?;
    let api = Api::new(server, None)?;
    let started = api.recovery_start(login.trim(), &recovery.auth_key())?;
    let master = crypto::unwrap_master(&recovery.wrap_key(), &started.recovery_wrapped_key)
        .context("la clé de secours ne correspond pas à ce compte")?;
    let request = merge(
        serde_json::json!({ "recoveryToken": started.recovery_token, "device": DeviceInfo::new(device) }),
        password_fields(new_password, &master)?,
    );
    let session = api.recovery_finish(&request)?;
    Ok(credentials(&api, login, session, &master))
}

/// Code de l'administrateur : nouvelle clé maîtresse, les données du serveur
/// sont effacées (les appareils renverront les leurs). Nouvelle clé de secours.
pub fn reset(server: &str, login: &str, code: &str, new_password: &str, device: &str) -> Result<(Credentials, RecoveryKey)> {
    let api = Api::new(server, None)?;
    let master: Key = crypto::random();
    let recovery = RecoveryKey::generate();
    let request = merge(
        serde_json::json!({
            "login": login.trim(),
            "resetCode": code.trim(),
            "recovery": recovery_fields(&recovery, &master),
            "device": DeviceInfo::new(device),
        }),
        password_fields(new_password, &master)?,
    );
    let session = api.reset(&request)?;
    Ok((credentials(&api, login, session, &master), recovery))
}

/// Clé d'authentification du mot de passe actuel (vérifiée par le serveur).
fn current_auth(credentials: &Credentials, password: &str) -> Result<Key> {
    let api = Api::new(&credentials.server, None)?;
    let kdf = api.prelogin(&credentials.login)?;
    check_kdf(&kdf)?;
    Ok(crypto::derive_password(password, &kdf.salt, kdf.iterations)?.auth)
}

pub fn change_password(credentials: &Credentials, current: &str, new_password: &str) -> Result<()> {
    let current = current_auth(credentials, current)?;
    let request = merge(
        serde_json::json!({ "currentAuthKey": api::encode(&current) }),
        password_fields(new_password, &credentials.master_key()?)?,
    );
    credentials.api()?.change_password(&request)
}

/// Nouvelle clé de secours (l'ancienne ne sert plus).
pub fn new_recovery_key(credentials: &Credentials, password: &str) -> Result<RecoveryKey> {
    let current = current_auth(credentials, password)?;
    let recovery = RecoveryKey::generate();
    credentials.api()?.change_recovery(&serde_json::json!({
        "currentAuthKey": api::encode(&current),
        "recovery": recovery_fields(&recovery, &credentials.master_key()?),
    }))?;
    Ok(recovery)
}

pub fn delete_account(credentials: &Credentials, password: &str) -> Result<()> {
    let current = current_auth(credentials, password)?;
    credentials.api()?.delete_account(&current)
}

fn credentials(api: &Api, login: &str, session: api::Session, master: &Key) -> Credentials {
    Credentials {
        server: api.server().to_owned(),
        login: login.trim().to_lowercase(),
        account_id: session.account_id,
        device_id: session.device_id,
        token: session.token,
        master: master.to_vec(),
    }
}

fn check_protocol(api: &Api) -> Result<api::Info> {
    let info = api.info()?;
    if info.protocol != 1 {
        bail!("ce serveur parle le protocole {} ; mettez TitanFox ou le serveur à jour", info.protocol);
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_passwords_are_refused() {
        assert!(check_password("court").is_err());
        assert!(check_password("assez long").is_ok());
    }
}
