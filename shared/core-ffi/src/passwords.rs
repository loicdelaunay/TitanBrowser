//! Gestionnaire de mots de passe d'Android : le coffre, les règles et le
//! script des pages de l'ordinateur (`titanfox-passwords`, `titanfox-pages`).
//! Kotlin garde la clé (Keystore) et dessine l'interface.
//!
//! Comme sur ordinateur, l'origine d'une page vient du moteur (la WebView la
//! joint à chaque message), jamais du message ; elle doit être celle de
//! l'onglet, et elle est revérifiée au moment de remplir : ici, puis par le
//! script dans la page. Une liste ouverte ou une proposition ne contient
//! jamais le mot de passe : Kotlin le demande après un geste.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use anyhow::{Context, anyhow};
use titanfox_core::sync::data::PasswordHost;
use titanfox_pages::passwords::{self as page, FieldKind, PageMessage, Submission};
use titanfox_passwords::offer::{Attempt, Offer, decide};
use titanfox_passwords::site::{self, Fit};
use titanfox_passwords::vault::Saved;
use titanfox_passwords::{Key, Protector, Secret, Vault, now_ms, strength};

use crate::Result;

/// Clé du coffre, protégée par le Keystore d'Android. `None` : refus.
#[uniffi::export(callback_interface)]
pub trait KeyGuard: Send + Sync {
    /// Chiffre la clé du coffre `vault` ; le résultat est rangé dans le coffre.
    fn protect(&self, vault: String, key: Vec<u8>) -> Option<Vec<u8>>;
    fn unprotect(&self, vault: String, kept: Vec<u8>) -> Option<Vec<u8>>;
}

struct Keystore(Box<dyn KeyGuard>);

impl Protector for Keystore {
    fn protect(&self, vault: &str, key: &Key) -> anyhow::Result<Vec<u8>> {
        self.0.protect(vault.to_owned(), key.to_vec()).context("Android n'a pas pu protéger la clé du coffre")
    }

    fn unprotect(&self, vault: &str, kept: &[u8]) -> anyhow::Result<Key> {
        let bytes = self.0.unprotect(vault.to_owned(), kept.to_vec()).context("Android ne donne plus la clé de ce coffre")?;
        // Copie effacée de la mémoire une fois la clé rangée.
        let bytes = zeroize::Zeroizing::new(bytes);
        let key: [u8; 32] = bytes.as_slice().try_into().map_err(|_| anyhow!("clé du coffre de taille inattendue"))?;
        Ok(Key::new(key))
    }
}

/// Ligne proposée sous un champ de connexion.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PasswordEntry {
    pub id: String,
    /// Vide : enregistré sans identifiant.
    pub username: String,
    /// Autre adresse du même site d'où il vient (« compte.exemple.fr »).
    pub other_host: Option<String>,
}

/// Champ de connexion qui a le focus, et ce que TitanFox propose d'y mettre.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PasswordPopup {
    /// Origine de la page, d'après la WebView.
    pub origin: String,
    pub host: String,
    /// Page sans chiffrement.
    pub insecure: bool,
    /// Numéro du champ, à rendre pour le remplir.
    pub field: u32,
    /// Le formulaire a aussi un champ de mot de passe.
    pub password: bool,
    pub entries: Vec<PasswordEntry>,
    /// Mot de passe fort proposé (inscription).
    pub suggestion: Option<String>,
    /// Identifiant déjà saisi (inscription).
    pub username: String,
}

/// Proposition d'enregistrer, une fois la connexion réussie. Le mot de passe
/// reste ici : [`Passwords::accept_offer`] le range.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PasswordOffer {
    pub origin: String,
    pub host: String,
    pub username: String,
    /// Mise à jour d'un identifiant connu, sinon nouveau.
    pub update: bool,
}

/// Ce que demande un message de page.
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum PasswordEvent {
    Nothing,
    /// Montrer la liste ; sans rien à proposer, `popup` est absent et la
    /// liste ouverte se ferme.
    Popup { popup: Option<PasswordPopup> },
    /// Le champ a perdu le focus.
    Hide,
    /// Des identifiants ont été envoyés : les oublier plus tard s'ils sont
    /// restés sans suite ([`Passwords::forget_old`]).
    Sent,
    /// Le formulaire a disparu : la connexion a réussi.
    Offer { offer: PasswordOffer },
}

/// Identifiant enregistré, sans son mot de passe.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PasswordRecord {
    pub id: String,
    pub origin: String,
    pub host: String,
    pub username: String,
    /// Dates en millisecondes ; `used` : 0 si jamais.
    pub modified: i64,
    pub used: i64,
    pub weak: bool,
    /// Autres sites qui ont le même mot de passe.
    pub reused: u32,
}

/// Partie confidentielle, donnée après déverrouillage de l'appareil.
#[derive(Clone, uniffi::Record)]
pub struct PasswordSecret {
    pub password: String,
    pub note: String,
}

/// Coffre, pour la page de gestion.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PasswordList {
    pub logins: Vec<PasswordRecord>,
    /// « Jamais pour ce site ».
    pub never: Vec<String>,
    /// Enregistrements altérés, illisibles.
    pub damaged: u32,
}

/// Identifiants en attente d'un oui.
struct Pending {
    origin: String,
    /// Identifiant à mettre à jour.
    update: Option<String>,
    password: Secret,
}

#[derive(Default)]
struct TabState {
    attempt: Attempt,
    pending: Option<Pending>,
    /// Mot de passe fort proposé : le même tant que le formulaire est là.
    suggestion: Option<(String, u32, Secret)>,
}

/// Identifiants gardés pour un serveur protégé (« htaccess »).
#[derive(Clone, uniffi::Record)]
pub struct HttpLoginSecret {
    pub username: String,
    pub password: String,
}

/// Le même, pour la page de gestion : sans le mot de passe.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct HttpLoginRecord {
    pub id: String,
    pub server: String,
    pub realm: String,
    pub username: String,
}

/// Le gestionnaire : coffre du profil et connexions en cours, par onglet.
#[derive(uniffi::Object)]
pub struct Passwords {
    dir: PathBuf,
    guard: Keystore,
    vault: Mutex<Option<Arc<Vault>>>,
    tabs: Mutex<HashMap<u64, TabState>>,
}

#[uniffi::export]
impl Passwords {
    /// `profile_dir` : dossier du profil (rien n'y est créé avant le premier enregistrement).
    #[uniffi::constructor]
    pub fn new(profile_dir: String, guard: Box<dyn KeyGuard>) -> Arc<Self> {
        Arc::new(Self { dir: PathBuf::from(profile_dir), guard: Keystore(guard), vault: Mutex::default(), tabs: Mutex::default() })
    }

    /// Message `__tf_pw:…` d'une page. `source` : origine donnée par la
    /// WebView ; `url` : adresse affichée par l'onglet ; `save` : enregistrer
    /// est permis (jamais en navigation privée) ; `suggest` : proposer un mot
    /// de passe fort dans les inscriptions.
    pub fn on_message(&self, tab: u64, source: String, url: String, message: String, save: bool, suggest: bool) -> PasswordEvent {
        self.read_message(tab, &source, &url, &Secret::from(message), save, suggest).unwrap_or(PasswordEvent::Nothing)
    }

    /// L'onglet commence à charger une autre page.
    pub fn on_leaving(&self, tab: u64) {
        if let Some(state) = self.tabs().get_mut(&tab) {
            state.attempt.leaving();
        }
    }

    /// Un envoi attend-il le verdict de la page suivante ?
    pub fn awaits_page(&self, tab: u64) -> bool {
        self.tabs().get(&tab).is_some_and(|state| state.attempt.has_left())
    }

    /// La page suivante n'a pas redemandé de mot de passe : que proposer ?
    pub fn on_success(&self, tab: u64, save: bool) -> Option<PasswordOffer> {
        let candidate = self.tabs().get_mut(&tab)?.attempt.succeeded(Instant::now()).filter(|_| save)?;
        self.offer(tab, candidate.origin, &candidate.submission)
    }

    /// Oublie des identifiants envoyés et restés sans suite.
    pub fn forget_old(&self, tab: u64) {
        if let Some(state) = self.tabs().get_mut(&tab) {
            state.attempt.forget_old(Instant::now());
        }
    }

    /// Onglet fermé.
    pub fn forget_tab(&self, tab: u64) {
        self.tabs().remove(&tab);
    }

    /// Script qui remplit le formulaire, après un geste dans la liste.
    /// `url` : adresse que l'onglet affiche maintenant. `None` : la page a
    /// changé, ou l'identifiant n'est plus là.
    pub fn fill_script(&self, popup: PasswordPopup, id: String, url: String, private: bool) -> Result<Option<String>> {
        let Some(vault) = self.existing()? else { return Ok(None) };
        let Some(login) = vault.login(&id)? else { return Ok(None) };
        // Le coffre et la page ont pu changer depuis que la liste est ouverte.
        if site::origin_of(&url).as_ref() != Some(&popup.origin) || site::fit(&login.origin, &popup.origin) == Fit::None {
            return Ok(None);
        }
        // Première étape d'une connexion : la page n'a pas à recevoir le mot
        // de passe tant qu'elle n'a pas de champ pour lui.
        let password = popup.password.then_some(&login.password);
        let script = page::fill_script(&popup.origin, popup.field, Some(&login.username), password);
        if !private {
            vault.mark_used(&id, now_ms())?;
        }
        Ok(Some(script.expose().to_owned()))
    }

    /// Script qui écrit le mot de passe fort proposé. Il serait perdu sinon :
    /// [`Passwords::offer_suggestion`] le propose aussitôt à l'enregistrement.
    pub fn suggestion_script(&self, popup: PasswordPopup, url: String) -> Option<String> {
        let password = Secret::from(popup.suggestion?);
        (site::origin_of(&url).as_ref() == Some(&popup.origin))
            .then(|| page::fill_script(&popup.origin, popup.field, None, Some(&password)).expose().to_owned())
    }

    pub fn offer_suggestion(&self, tab: u64, popup: PasswordPopup) -> Option<PasswordOffer> {
        let password = Secret::from(popup.suggestion?);
        self.offer(tab, popup.origin, &Submission { username: popup.username, password, previous: None, new: true, sure: true })
    }

    /// « Enregistrer » : range ce qui a été proposé pour cet onglet.
    pub fn accept_offer(&self, tab: u64, username: String) -> Result<()> {
        let Some(pending) = self.tabs().get_mut(&tab).and_then(|state| state.pending.take()) else { return Ok(()) };
        let saved = self.keep(&pending, &username);
        if saved.is_err()
            && let Some(state) = self.tabs().get_mut(&tab)
        {
            // Rien n'est perdu : l'utilisateur peut corriger ou réessayer.
            state.pending = Some(pending);
        }
        Ok(saved?)
    }

    /// « Pas maintenant », ou « Jamais pour ce site » (`never`).
    pub fn refuse_offer(&self, tab: u64, never: bool) -> Result<()> {
        let Some(pending) = self.tabs().get_mut(&tab).and_then(|state| state.pending.take()) else { return Ok(()) };
        if never && let Some(vault) = self.open(true)? {
            vault.set_never(&pending.origin, true)?;
        }
        Ok(())
    }

    // --- Page de gestion --------------------------------------------------------

    /// Identifiants enregistrés, sans leurs mots de passe ; `query` : partie
    /// du site ou de l'identifiant.
    pub fn list(&self, query: String) -> Result<PasswordList> {
        let Some(vault) = self.existing()? else { return Ok(PasswordList { logins: Vec::new(), never: Vec::new(), damaged: 0 }) };
        let logins = vault.logins()?;
        let issues = strength::audit(&logins);
        let query = query.trim().to_lowercase();
        let logins = logins
            .into_iter()
            .map(|login| {
                let issue = issues.get(&login.id).copied().unwrap_or_default();
                PasswordRecord {
                    host: site::host_of(&login.origin),
                    id: login.id,
                    origin: login.origin,
                    username: login.username,
                    modified: login.modified,
                    used: login.used,
                    weak: issue.weak,
                    reused: issue.reused as u32,
                }
            })
            .filter(|l| query.is_empty() || l.host.contains(&query) || l.username.to_lowercase().contains(&query))
            .collect();
        Ok(PasswordList { logins, never: vault.never()?, damaged: vault.damaged()? as u32 })
    }

    /// Mot de passe et note. L'appareil doit avoir été déverrouillé pour cela
    /// (Kotlin le demande).
    pub fn reveal(&self, id: String) -> Result<PasswordSecret> {
        let login = self.existing()?.context("coffre absent")?.login(&id)?.context("identifiant supprimé")?;
        Ok(PasswordSecret { password: login.password.expose().to_owned(), note: login.note.expose().to_owned() })
    }

    /// Ajoute un identifiant tapé à la main ; `site` : « exemple.fr » ou une adresse.
    pub fn add(&self, site: String, username: String, password: String, note: String) -> Result<()> {
        let origin = site::origin_from_input(&site).context("adresse du site invalide")?;
        let username = page::clean_username(&username).context("identifiant invalide")?;
        let (password, note) = (Secret::from(password), Secret::from(note));
        let vault = self.open(true)?.context("coffre absent")?;
        let known = vault.for_page(&origin)?.into_iter().any(|(login, fit)| fit == Fit::Exact && login.username == username);
        if known {
            return Err(anyhow!("cet identifiant existe déjà pour ce site : modifiez-le").into());
        }
        let _: Saved = vault.save(&origin, &username, &password, Some(&note), now_ms())?;
        Ok(())
    }

    /// Modifie un identifiant ; `password` et `note` absents : inchangés.
    pub fn update(&self, id: String, username: String, password: Option<String>, note: Option<String>) -> Result<()> {
        let username = page::clean_username(&username).context("identifiant invalide")?;
        let (password, note) = (password.map(Secret::from), note.map(Secret::from));
        Ok(self.existing()?.context("coffre absent")?.update(&id, &username, password.as_ref(), note.as_ref(), now_ms())?)
    }

    pub fn remove(&self, id: String) -> Result<()> {
        Ok(self.existing()?.context("coffre absent")?.remove(&id, now_ms())?)
    }

    /// Identifiants gardés pour le serveur de la page `url` et ce qu'il protège.
    pub fn http_login(&self, url: String, realm: String) -> Result<Option<HttpLoginSecret>> {
        let (Some(vault), Some(server)) = (self.existing()?, site::origin_of(&url)) else { return Ok(None) };
        let login = vault.http_login(&server, &realm)?;
        Ok(login.map(|login| HttpLoginSecret { username: login.username, password: login.password.expose().to_owned() }))
    }

    /// `remember` : garde ces identifiants ; sinon, oublie ceux d'avant.
    pub fn remember_http_login(&self, url: String, realm: String, username: String, password: String, remember: bool) -> Result<()> {
        let server = site::origin_of(&url).context("serveur inconnu")?;
        let password = Secret::from(password);
        if remember {
            let vault = self.open(true)?.context("coffre absent")?;
            vault.save_http_login(&server, &realm, &username, &password, now_ms())?;
        } else if let Some(vault) = self.existing()?
            && let Some(known) = vault.http_login(&server, &realm)?
        {
            vault.remove_http_login(&known.id)?;
        }
        Ok(())
    }

    pub fn http_logins(&self) -> Result<Vec<HttpLoginRecord>> {
        let Some(vault) = self.existing()? else { return Ok(Vec::new()) };
        let logins = vault.http_logins()?.into_iter();
        Ok(logins.map(|login| HttpLoginRecord { id: login.id, server: login.server, realm: login.realm, username: login.username }).collect())
    }

    pub fn remove_http_login(&self, id: String) -> Result<()> {
        Ok(self.existing()?.context("coffre absent")?.remove_http_login(&id)?)
    }

    /// Le site pourra de nouveau proposer d'enregistrer.
    pub fn allow_site(&self, origin: String) -> Result<()> {
        Ok(self.existing()?.context("coffre absent")?.set_never(&origin, false)?)
    }

    /// Met de côté un coffre illisible (clé perdue) pour repartir d'un vide.
    pub fn set_aside(&self) -> Result<()> {
        *self.vault() = None;
        Vault::set_aside(&self.dir)?;
        Ok(())
    }
}

impl Passwords {
    /// Coffre à synchroniser : créé au besoin, pour recevoir ceux des autres appareils.
    pub(crate) fn sync_host(&self) -> Option<Arc<dyn PasswordHost>> {
        match self.open(true) {
            Ok(vault) => vault.map(|vault| vault as Arc<dyn PasswordHost>),
            Err(error) => {
                // Illisible, il est laissé de côté : rien n'est supprimé ailleurs.
                log::error!("mots de passe non synchronisés : {error:#}");
                None
            },
        }
    }

    fn vault(&self) -> MutexGuard<'_, Option<Arc<Vault>>> {
        self.vault.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn tabs(&self) -> MutexGuard<'_, HashMap<u64, TabState>> {
        self.tabs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn existing(&self) -> anyhow::Result<Option<Arc<Vault>>> {
        self.open(false)
    }

    fn open(&self, create: bool) -> anyhow::Result<Option<Arc<Vault>>> {
        let mut known = self.vault();
        if known.is_none() && (create || Vault::exists(&self.dir)) {
            *known = Some(Arc::new(Vault::open(&self.dir, &self.guard)?));
        }
        Ok(known.clone())
    }

    fn keep(&self, pending: &Pending, username: &str) -> anyhow::Result<()> {
        let username = page::clean_username(username).context("identifiant invalide")?;
        let vault = self.open(true)?.context("coffre absent")?;
        let save = || vault.save(&pending.origin, &username, &pending.password, None, now_ms()).map(drop);
        match &pending.update {
            // Supprimé ou renommé entre-temps : enregistré comme un nouveau.
            Some(id) => vault.update(id, &username, Some(&pending.password), None, now_ms()).or_else(|_| save()),
            None => save(),
        }
    }

    fn read_message(&self, tab: u64, source: &str, url: &str, message: &Secret, save: bool, suggest: bool) -> Option<PasswordEvent> {
        let origin = site::origin_of(source)?;
        // Une liste ne s'ouvre que pour la page que l'onglet affiche. Un envoi,
        // lui, peut arriver alors que l'onglet annonce déjà la suivante : il
        // reste attribué à l'origine qui l'a émis.
        let shown = site::origin_of(url).as_ref() == Some(&origin);
        let message = page::parse(message.expose().strip_prefix(page::MESSAGE_PREFIX)?)?;
        Some(match message {
            PageMessage::Focus(focus) if shown => PasswordEvent::Popup { popup: self.popup(tab, origin, focus, save && suggest) },
            PageMessage::Focus(_) => PasswordEvent::Nothing,
            PageMessage::Blur => PasswordEvent::Hide,
            PageMessage::Username(username) if save => {
                self.tabs().entry(tab).or_default().attempt.username(&origin, username, Instant::now());
                PasswordEvent::Nothing
            },
            PageMessage::Submit(submission) if save => {
                self.tabs().entry(tab).or_default().attempt.submit(&origin, submission, Instant::now());
                PasswordEvent::Sent
            },
            PageMessage::Gone => PasswordEvent::Offer { offer: self.on_success(tab, save)? },
            PageMessage::LoginShown => {
                if let Some(state) = self.tabs().get_mut(&tab) {
                    state.attempt.login_shown(&origin);
                }
                PasswordEvent::Nothing
            },
            PageMessage::Username(_) | PageMessage::Submit(_) => PasswordEvent::Nothing,
        })
    }

    fn popup(&self, tab: u64, origin: String, focus: page::Focus, suggest: bool) -> Option<PasswordPopup> {
        let vault = self.existing();
        let (mut entries, mut suggestion) = (Vec::new(), None);
        if focus.kind == FieldKind::New {
            // Coffre illisible : ne pas proposer un mot de passe qui serait perdu.
            let vault = vault.ok()?;
            if suggest && !vault.is_some_and(|vault| vault.is_never(&origin).unwrap_or(false)) {
                let mut tabs = self.tabs();
                let known = &mut tabs.entry(tab).or_default().suggestion;
                if !known.as_ref().is_some_and(|(site, max, _)| *site == origin && *max == focus.max_length) {
                    *known = Some((origin.clone(), focus.max_length, strength::generate(focus.max_length)));
                }
                suggestion = known.as_ref().map(|(_, _, password)| password.expose().to_owned());
            }
        } else if let Ok(Some(vault)) = vault {
            entries = vault
                .for_page(&origin)
                .ok()?
                .into_iter()
                .map(|(login, fit)| PasswordEntry {
                    id: login.id,
                    username: login.username,
                    other_host: (fit == Fit::Related).then(|| site::host_of(&login.origin)),
                })
                .collect();
        }
        if entries.is_empty() && suggestion.is_none() {
            return None;
        }
        Some(PasswordPopup {
            host: site::host_of(&origin),
            insecure: site::is_insecure(&origin),
            origin,
            field: focus.field,
            password: focus.kind == FieldKind::Current || focus.password,
            entries,
            suggestion,
            username: focus.username,
        })
    }

    fn offer(&self, tab: u64, origin: String, submission: &Submission) -> Option<PasswordOffer> {
        let known = match self.existing() {
            Ok(Some(vault)) => {
                if vault.is_never(&origin).unwrap_or(false) {
                    return None;
                }
                vault.for_page(&origin).ok()?.into_iter().filter(|(_, fit)| *fit == Fit::Exact).map(|(login, _)| login).collect()
            },
            Ok(None) => Vec::new(),
            // Coffre illisible : ne pas proposer ce qui échouerait.
            Err(_) => return None,
        };
        let (update, username) = match decide(&known, submission)? {
            Offer::Save { username } => (None, username),
            Offer::Update { id, username } => (Some(id), username),
        };
        let offer = PasswordOffer { host: site::host_of(&origin), origin: origin.clone(), username, update: update.is_some() };
        let mut tabs = self.tabs();
        let state = tabs.entry(tab).or_default();
        // Le mot de passe fort a servi : le prochain formulaire en aura un autre.
        state.suggestion = None;
        state.pending = Some(Pending { origin, update, password: submission.password.clone() });
        Some(offer)
    }
}

/// Script des pages ; `capture` : rapporter aussi ce qui est envoyé (jamais en
/// navigation privée).
#[uniffi::export]
pub fn password_page_script(capture: bool) -> String {
    page::document_script(capture)
}

/// Arrête le script dans les pages ouvertes (gestionnaire désactivé).
#[uniffi::export]
pub fn password_stop_script() -> String {
    page::STOP_SCRIPT.to_owned()
}

/// Mot de passe fort (page de gestion).
#[uniffi::export]
pub fn generate_password() -> String {
    strength::generate(0).expose().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keystore simulé : un masque, refusé pour un autre coffre.
    struct Mask;

    impl KeyGuard for Mask {
        fn protect(&self, vault: String, key: Vec<u8>) -> Option<Vec<u8>> {
            Some(vault.bytes().chain(key.iter().map(|b| b ^ 0x5A)).collect())
        }

        fn unprotect(&self, vault: String, kept: Vec<u8>) -> Option<Vec<u8>> {
            Some(kept.strip_prefix(vault.as_bytes())?.iter().map(|b| b ^ 0x5A).collect())
        }
    }

    struct Broken;

    impl KeyGuard for Broken {
        fn protect(&self, _: String, _: Vec<u8>) -> Option<Vec<u8>> {
            None
        }

        fn unprotect(&self, _: String, _: Vec<u8>) -> Option<Vec<u8>> {
            None
        }
    }

    fn folder(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("titanfox-ffi-mdp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.to_string_lossy().into_owned()
    }

    const SITE: &str = "https://exemple.fr";
    const PAGE: &str = "https://exemple.fr/connexion";
    const FOCUS: &str = r#"__tf_pw:{"k":"focus","f":3,"t":"current","p":true,"m":0,"u":"","x":10,"y":20,"w":200,"h":32}"#;

    fn sent(password: &str) -> String {
        format!(r#"__tf_pw:{{"k":"submit","u":"camille","p":"{password}","o":"","n":false,"s":true}}"#)
    }

    fn message(p: &Passwords, source: &str, body: &str, save: bool) -> PasswordEvent {
        p.on_message(1, source.into(), PAGE.into(), body.into(), save, true)
    }

    fn popup(p: &Passwords) -> Option<PasswordPopup> {
        match message(p, SITE, FOCUS, true) {
            PasswordEvent::Popup { popup } => popup,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_login_is_offered_saved_then_filled() {
        let dir = folder("parcours");
        let p = Passwords::new(dir.clone(), Box::new(Mask));
        // Rien d'enregistré : ni liste, ni fichier créé.
        assert_eq!(popup(&p), None);
        assert!(!Vault::exists(dir.as_ref()));

        assert_eq!(message(&p, SITE, &sent("s3cret"), true), PasswordEvent::Sent);
        assert!(!p.awaits_page(1));
        p.on_leaving(1);
        assert!(p.awaits_page(1));
        let offer = p.on_success(1, true).unwrap();
        assert_eq!((offer.host.as_str(), offer.username.as_str(), offer.update), ("exemple.fr", "camille", false));
        assert!(!format!("{offer:?}").contains("s3cret"));
        p.accept_offer(1, offer.username).unwrap();
        // Une seule fois.
        p.accept_offer(1, "autre".into()).unwrap();
        assert_eq!(p.list(String::new()).unwrap().logins.len(), 1);

        let shown = popup(&p).unwrap();
        assert_eq!(shown.entries[0].username, "camille");
        let id = shown.entries[0].id.clone();
        let script = p.fill_script(shown.clone(), id.clone(), PAGE.into(), false).unwrap().unwrap();
        assert!(script.contains("s3cret") && script.contains(SITE));
        // La page affichée n'est plus la même : rien ne sort du coffre.
        assert_eq!(p.fill_script(shown.clone(), id.clone(), "https://exemple.fr.pirate.test/".into(), false).unwrap(), None);
        assert_eq!(p.fill_script(shown, id, "http://exemple.fr/".into(), false).unwrap(), None);

        // Même mot de passe : rien à proposer ; un autre : mise à jour.
        message(&p, SITE, &sent("s3cret"), true);
        assert_eq!(message(&p, SITE, r#"__tf_pw:{"k":"gone"}"#, true), PasswordEvent::Nothing);
        message(&p, SITE, &sent("nouveau"), true);
        let PasswordEvent::Offer { offer } = message(&p, SITE, r#"__tf_pw:{"k":"gone"}"#, true) else { panic!() };
        assert!(offer.update);
        p.refuse_offer(1, true).unwrap();
        message(&p, SITE, &sent("nouveau"), true);
        assert_eq!(message(&p, SITE, r#"__tf_pw:{"k":"gone"}"#, true), PasswordEvent::Nothing);
        assert_eq!(p.list(String::new()).unwrap().never, [SITE]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn other_origins_and_private_tabs_get_nothing() {
        let dir = folder("origines");
        let p = Passwords::new(dir.clone(), Box::new(Mask));
        p.add("exemple.fr".into(), "camille".into(), "s3cret".into(), String::new()).unwrap();
        assert!(popup(&p).is_some());
        // L'origine vient de la WebView et doit être celle de l'onglet.
        for source in ["https://pirate.test", "http://exemple.fr", "https://exemple.fr:8443", "", "null"] {
            assert_eq!(message(&p, source, FOCUS, true), PasswordEvent::Nothing, "{source}");
        }
        assert_eq!(message(&p, SITE, "__tf_addon:{}", true), PasswordEvent::Nothing);
        // Navigation privée : remplir, mais ne rien retenir.
        assert_eq!(message(&p, SITE, &sent("prive"), false), PasswordEvent::Nothing);
        p.on_leaving(1);
        assert_eq!(p.on_success(1, false), None);
        let new = r#"__tf_pw:{"k":"focus","f":4,"t":"new","p":false,"m":12,"u":"","x":1,"y":1,"w":9,"h":9}"#;
        assert_eq!(message(&p, SITE, new, false), PasswordEvent::Popup { popup: None });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_strong_password_is_kept_when_used() {
        let dir = folder("fort");
        let p = Passwords::new(dir.clone(), Box::new(Mask));
        let new = r#"__tf_pw:{"k":"focus","f":4,"t":"new","p":false,"m":12,"u":"camille","x":1,"y":1,"w":9,"h":9}"#;
        let ask = || match message(&p, SITE, new, true) {
            PasswordEvent::Popup { popup: Some(popup) } => popup,
            other => panic!("{other:?}"),
        };
        let shown = ask();
        let password = shown.suggestion.clone().unwrap();
        assert_eq!(password.len(), 12);
        assert_eq!(ask().suggestion.as_ref(), Some(&password));
        assert!(p.suggestion_script(shown.clone(), PAGE.into()).unwrap().contains("fill"));
        assert_eq!(p.suggestion_script(shown.clone(), "https://ailleurs.test/".into()), None);
        assert_eq!(p.offer_suggestion(1, shown).unwrap().username, "camille");
        p.accept_offer(1, "camille".into()).unwrap();
        let id = p.list("CAMI".into()).unwrap().logins[0].id.clone();
        assert_eq!(p.reveal(id.clone()).unwrap().password, password);
        p.update(id.clone(), "camille".into(), None, Some("note".into())).unwrap();
        assert_eq!(p.reveal(id.clone()).unwrap().note, "note");
        assert!(p.add("https://exemple.fr/x".into(), "camille".into(), "autre".into(), String::new()).is_err());
        p.remove(id).unwrap();
        assert!(p.list(String::new()).unwrap().logins.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_vault_without_its_key_is_reported() {
        let dir = folder("cle");
        Passwords::new(dir.clone(), Box::new(Mask)).add("a.fr".into(), "x".into(), "y".into(), String::new()).unwrap();
        let p = Passwords::new(dir.clone(), Box::new(Broken));
        assert!(p.list(String::new()).is_err());
        assert!(p.sync_host().is_none());
        assert_eq!(popup(&p), None);
        // Remis à zéro sans rien effacer.
        p.set_aside().unwrap();
        assert!(std::fs::read_dir(&dir).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("passwords-illisible")));
        assert!(p.list(String::new()).unwrap().logins.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
