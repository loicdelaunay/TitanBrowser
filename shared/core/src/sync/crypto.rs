//! Chiffrement de bout en bout de la synchronisation (server/PROTOCOLE.md,
//! § 1). Tout est chiffré ici, dans le navigateur : le serveur ne reçoit que
//! la clé d'authentification et des enregistrements scellés.

use std::num::NonZeroU32;

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::{aead, hkdf, hmac, pbkdf2, rand};
use zeroize::Zeroizing;

/// Algorithme de dérivation annoncé au serveur.
pub const KDF_ALGORITHM: &str = "pbkdf2-sha256";
/// Itérations PBKDF2 des nouveaux comptes (recommandation OWASP).
pub const DEFAULT_ITERATIONS: u32 = 600_000;
/// En dessous, le serveur refuse (et on ne s'y fierait pas non plus).
pub const MIN_ITERATIONS: u32 = 100_000;

const MASTER_AAD: &[u8] = b"titanfox-sync master key";
const NONCE_LEN: usize = 12;

/// Clé de 32 octets.
pub type Key = [u8; 32];

/// Octets aléatoires du système.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    rand::fill(&mut bytes).expect("générateur aléatoire du système indisponible");
    bytes
}

/// HKDF-SHA256 sans sel, 32 octets.
fn hkdf(ikm: &[u8], info: &str) -> Key {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]).extract(ikm);
    let info = [info.as_bytes()];
    let mut out = [0; 32];
    prk.expand(&info, hkdf::HKDF_SHA256)
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF de 32 octets toujours possible");
    out
}

/// Clés tirées du mot de passe : l'une prouve l'identité au serveur, l'autre
/// (qui ne quitte jamais l'appareil) scelle la clé maîtresse.
pub struct PasswordKeys {
    pub auth: Key,
    pub wrap: Key,
}

/// Dérive les clés du mot de passe (PBKDF2-HMAC-SHA256 puis HKDF). Lent
/// exprès : à appeler hors du fil de l'interface.
pub fn derive_password(password: &str, salt: &[u8], iterations: u32) -> Result<PasswordKeys> {
    if iterations < MIN_ITERATIONS {
        bail!("dérivation trop faible ({iterations} itérations)");
    }
    Ok(derive_password_unchecked(password, salt, iterations))
}

fn derive_password_unchecked(password: &str, salt: &[u8], iterations: u32) -> PasswordKeys {
    let mut password_key = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(iterations.max(1)).expect("au moins une itération"),
        salt,
        password.as_bytes(),
        &mut password_key,
    );
    PasswordKeys { auth: hkdf(&password_key, "titanfox-sync auth"), wrap: hkdf(&password_key, "titanfox-sync wrap") }
}

/// AES-256-GCM : `nonce (12 o) ‖ chiffré ‖ étiquette (16 o)`.
pub fn seal(key: &Key, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let sealing = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key).expect("clé AES-256 de 32 octets"));
    let nonce: [u8; NONCE_LEN] = random();
    // Place de l'étiquette prévue d'avance : agrandi, le tampon laisserait en
    // mémoire une copie en clair.
    let mut buffer = Vec::with_capacity(plaintext.len() + aead::AES_256_GCM.tag_len());
    buffer.extend_from_slice(plaintext);
    sealing
        .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(aad), &mut buffer)
        .expect("chiffrement AES-GCM");
    let mut sealed = Vec::with_capacity(NONCE_LEN + buffer.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&buffer);
    sealed
}

/// Ouvre ce que [`seal`] a scellé ; échoue si la clé, l'AAD ou le contenu diffèrent.
pub fn open(key: &Key, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if sealed.len() < NONCE_LEN + aead::AES_256_GCM.tag_len() {
        bail!("contenu chiffré tronqué");
    }
    let opening = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, key).map_err(|_| anyhow!("clé AES invalide"))?);
    let (nonce, body) = sealed.split_at(NONCE_LEN);
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow!("nonce invalide"))?;
    let mut buffer = Zeroizing::new(body.to_vec());
    let plain = opening
        .open_in_place(nonce, aead::Aad::from(aad), &mut buffer)
        .map_err(|_| anyhow!("déchiffrement impossible : clé différente ou contenu altéré"))?;
    Ok(plain.to_vec())
}

/// Scelle la clé maîtresse.
pub fn wrap_master(wrap: &Key, master: &Key) -> Vec<u8> {
    seal(wrap, master, MASTER_AAD)
}

/// Ouvre la clé maîtresse scellée.
pub fn unwrap_master(wrap: &Key, sealed: &[u8]) -> Result<Key> {
    open(wrap, sealed, MASTER_AAD)?
        .try_into()
        .map_err(|_| anyhow!("clé maîtresse de taille inattendue"))
}

/// Clé de secours : 20 octets affichés en Base32 Crockford, par groupes de 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryKey([u8; 20]);

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl RecoveryKey {
    pub fn generate() -> Self {
        Self(random())
    }

    /// `7K2M-Q9XD-…` (8 groupes de 4 caractères).
    pub fn display(&self) -> String {
        let mut bits: u64 = 0;
        let mut count = 0;
        let mut chars = String::new();
        for &byte in &self.0 {
            bits = (bits << 8) | u64::from(byte);
            count += 8;
            while count >= 5 {
                count -= 5;
                chars.push(CROCKFORD[((bits >> count) & 31) as usize] as char);
            }
        }
        chars
            .as_bytes()
            .chunks(4)
            .map(|group| std::str::from_utf8(group).expect("ASCII"))
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Lit une clé saisie : casse, espaces et tirets ignorés, O→0, I/L→1.
    pub fn parse(text: &str) -> Result<Self> {
        let mut bits: u64 = 0;
        let mut count = 0;
        let mut bytes = Vec::with_capacity(20);
        for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-') {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                other => other,
            };
            let value = CROCKFORD
                .iter()
                .position(|&d| d as char == c)
                .with_context(|| format!("caractère « {c} » inattendu dans la clé de secours"))?;
            bits = (bits << 5) | value as u64;
            count += 5;
            if count >= 8 {
                count -= 8;
                bytes.push((bits >> count) as u8);
            }
        }
        let bytes: [u8; 20] = bytes
            .try_into()
            .map_err(|_| anyhow!("la clé de secours compte 32 caractères (8 groupes de 4)"))?;
        Ok(Self(bytes))
    }

    /// Prouve au serveur qu'on détient la clé de secours.
    pub fn auth_key(&self) -> Key {
        hkdf(&self.0, "titanfox-sync recovery auth")
    }

    /// Scelle la clé maîtresse pour la récupération.
    pub fn wrap_key(&self) -> Key {
        hkdf(&self.0, "titanfox-sync recovery wrap")
    }
}

/// Clés des enregistrements, tirées de la clé maîtresse.
#[derive(Clone)]
pub struct RecordKeys {
    encryption: Key,
    ids: Key,
}

impl RecordKeys {
    pub fn new(master: &Key) -> Self {
        Self { encryption: hkdf(master, "titanfox-sync records"), ids: hkdf(master, "titanfox-sync ids") }
    }

    /// Identifiant opaque d'un élément repéré par une clé naturelle (adresse,
    /// hôte…) : le serveur ne voit pas les adresses.
    pub fn record_id(&self, collection: &str, natural: &str) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.ids);
        let tag = hmac::sign(&key, format!("{collection}\n{natural}").as_bytes());
        tag.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Scelle un enregistrement à sa place (`collection/id`).
    pub fn seal(&self, collection: &str, id: &str, plaintext: &[u8]) -> Vec<u8> {
        seal(&self.encryption, plaintext, format!("{collection}/{id}").as_bytes())
    }

    pub fn open(&self, collection: &str, id: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        open(&self.encryption, sealed, format!("{collection}/{id}").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn primitives_match_the_standards() {
        // RFC 7914 § 11 : PBKDF2-HMAC-SHA256("passwd", "salt", 1).
        let mut out = [0; 32];
        pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(1).unwrap(), b"salt", b"passwd", &mut out);
        assert_eq!(hex(&out), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc");
        // RFC 5869, cas 3 (sans sel ni info) : les 32 premiers octets.
        assert_eq!(hex(&hkdf(&[0x0b; 22], "")), "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d");
    }

    #[test]
    fn password_keys_are_distinct_and_reproducible() {
        let salt = [7; 16];
        let a = derive_password_unchecked("mot de passe", &salt, 1000);
        let b = derive_password_unchecked("mot de passe", &salt, 1000);
        let other = derive_password_unchecked("mot de passe!", &salt, 1000);
        assert_eq!(a.auth, b.auth);
        assert_ne!(a.auth, a.wrap);
        assert_ne!(a.auth, other.auth);
        assert!(derive_password("x", &salt, 10).is_err(), "itérations trop faibles refusées");
    }

    #[test]
    fn the_master_key_survives_wrapping_only_with_the_right_key() {
        let wrap: Key = random();
        let master: Key = random();
        let sealed = wrap_master(&wrap, &master);
        assert_eq!(sealed.len(), 60, "taille attendue par le serveur");
        assert_eq!(unwrap_master(&wrap, &sealed).unwrap(), master);
        assert!(unwrap_master(&random(), &sealed).is_err());
        // Chaque scellement tire un nonce neuf.
        assert_ne!(wrap_master(&wrap, &master), sealed);
    }

    #[test]
    fn records_are_bound_to_their_place() {
        let keys = RecordKeys::new(&random());
        let id = keys.record_id("history", "https://exemple.fr/");
        assert_eq!(id.len(), 32);
        assert_eq!(id, keys.record_id("history", "https://exemple.fr/"));
        assert_ne!(id, keys.record_id("bookmarks", "https://exemple.fr/"));

        let sealed = keys.seal("history", &id, br#"{"url":"https://exemple.fr/"}"#);
        assert_eq!(keys.open("history", &id, &sealed).unwrap(), br#"{"url":"https://exemple.fr/"}"#);
        assert!(keys.open("history", "autre", &sealed).is_err(), "déplacé par le serveur : refusé");
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(keys.open("history", &id, &tampered).is_err());
    }

    #[test]
    fn recovery_keys_read_back_from_their_display() {
        let key = RecoveryKey::generate();
        let shown = key.display();
        assert_eq!(shown.len(), 8 * 4 + 7);
        assert_eq!(RecoveryKey::parse(&shown).unwrap(), key);
        // Saisie approximative : minuscules, espaces, O et I au lieu de 0 et 1.
        let typed = shown.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "i");
        assert_eq!(RecoveryKey::parse(&typed).unwrap(), key);
        assert!(RecoveryKey::parse("ABCD-EFGH").is_err());
        assert!(RecoveryKey::parse(&shown.replace(&shown[..1], "U")).is_err());
        assert_ne!(key.auth_key(), key.wrap_key());
    }
}
