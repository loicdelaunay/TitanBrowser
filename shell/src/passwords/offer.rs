//! Après l'envoi d'un formulaire : que proposer, et quand.
//!
//! Les identifiants envoyés restent en mémoire, avec l'onglet, le temps de
//! savoir si la connexion a réussi : page suivante sans demande de mot de
//! passe, ou formulaire disparu (application d'une seule page). Rien n'est
//! enregistré sans l'accord de l'utilisateur.

use std::time::{Duration, Instant};

use titanfox_pages::passwords::Submission;

use super::{Login, site};

/// Délai entre les deux étapes d'une connexion.
const STEP_LIFE: Duration = Duration::from_secs(10 * 60);
/// Délai de réussite après un vrai envoi, et après un simple clic.
pub const SURE_LIFE: Duration = Duration::from_secs(90);
const GUESS_LIFE: Duration = Duration::from_secs(20);

/// Identifiants envoyés, dont on attend de savoir s'ils étaient bons.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub origin: String,
    pub submission: Submission,
    sent: Instant,
}

/// Connexion en cours dans un onglet.
#[derive(Clone, Debug, Default)]
pub struct Attempt {
    /// Première étape : site et identifiant.
    step: Option<(String, String, Instant)>,
    candidate: Option<Candidate>,
    /// La page a commencé à changer depuis l'envoi.
    left: bool,
}

impl Attempt {
    pub fn is_empty(&self) -> bool {
        self.step.is_none() && self.candidate.is_none()
    }

    /// Identifiant seul (première étape).
    pub fn username(&mut self, origin: &str, username: String, now: Instant) {
        self.step = Some((origin.to_owned(), username, now));
    }

    /// Formulaire envoyé par une page d'origine `origin`.
    pub fn submit(&mut self, origin: &str, mut submission: Submission, now: Instant) {
        if submission.username.is_empty()
            && let Some((step_origin, username, at)) = &self.step
            && now.duration_since(*at) < STEP_LIFE
            && site::same_site(step_origin, origin)
        {
            submission.username = username.clone();
        }
        // Un clic suit souvent le vrai envoi des mêmes identifiants.
        if let Some(previous) = &self.candidate
            && previous.origin == origin
            && previous.submission.password == submission.password
        {
            submission.sure |= previous.submission.sure;
        }
        self.candidate = Some(Candidate { origin: origin.to_owned(), submission, sent: now });
        self.left = false;
    }

    /// L'onglet change de page : la suivante dira si la connexion a réussi.
    pub fn leaving(&mut self) {
        self.left = self.candidate.is_some();
    }

    pub fn has_left(&self) -> bool {
        self.left && self.candidate.is_some()
    }

    /// La page redemande un mot de passe : la connexion a échoué. Après une
    /// inscription ou un changement, c'est au contraire l'habitude.
    pub fn login_shown(&mut self, origin: &str) {
        if self.candidate.as_ref().is_some_and(|c| !c.submission.new && site::same_site(&c.origin, origin)) {
            self.candidate = None;
        }
    }

    /// Oublie des identifiants envoyés dont on n'a rien su.
    pub fn forget_old(&mut self, now: Instant) {
        if self.candidate.as_ref().is_some_and(|c| now.duration_since(c.sent) >= SURE_LIFE) {
            self.candidate = None;
        }
    }

    /// La connexion a réussi : ce qu'elle a envoyé, si ce n'est pas trop vieux.
    pub fn succeeded(&mut self, now: Instant) -> Option<Candidate> {
        let candidate = self.candidate.take()?;
        let life = if candidate.submission.sure { SURE_LIFE } else { GUESS_LIFE };
        (now.duration_since(candidate.sent) < life).then_some(candidate)
    }
}

/// Proposition à l'utilisateur.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Offer {
    Save { username: String },
    /// Nouveau mot de passe, ou identifiant enfin connu, d'un enregistrement.
    Update { id: String, username: String },
}

/// Que proposer, d'après ce qui est déjà enregistré pour cette origine
/// exacte ; `None` : rien de neuf.
pub fn decide(known: &[Login], submission: &Submission) -> Option<Offer> {
    let Submission { username, password, previous, .. } = submission;
    let update = |login: &Login, username: &str| Some(Offer::Update { id: login.id.clone(), username: username.to_owned() });
    if !username.is_empty() {
        if let Some(login) = known.iter().find(|l| l.username.eq_ignore_ascii_case(username)) {
            return if login.password == *password { None } else { update(login, &login.username) };
        }
        // Enregistré sans son nom (mot de passe fort accepté avant l'envoi).
        if let Some(login) = known.iter().find(|l| l.username.is_empty() && l.password == *password) {
            return update(login, username);
        }
        return Some(Offer::Save { username: username.clone() });
    }
    if known.iter().any(|l| l.password == *password) {
        return None;
    }
    // Changement de mot de passe : l'ancien dit de quel compte il s'agit.
    let mut same_old = known.iter().filter(|l| previous.as_ref().is_some_and(|p| l.password == *p));
    if let (Some(login), None) = (same_old.next(), same_old.next()) {
        return update(login, &login.username);
    }
    match known {
        [only] => update(only, &only.username),
        _ => Some(Offer::Save { username: String::new() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(id: &str, username: &str, password: &str) -> Login {
        Login {
            id: id.into(),
            origin: "https://exemple.fr".into(),
            username: username.into(),
            password: password.into(),
            note: "".into(),
            created: 0,
            modified: 0,
            used: 0,
        }
    }

    fn sent(username: &str, password: &str) -> Submission {
        Submission { username: username.into(), password: password.into(), previous: None, new: false, sure: true }
    }

    #[test]
    fn only_news_are_offered() {
        let known = [login("1", "camille", "un"), login("2", "dom", "deux")];
        assert_eq!(decide(&known, &sent("camille", "un")), None);
        assert_eq!(decide(&known, &sent("Camille", "un")), None);
        assert_eq!(decide(&known, &sent("camille", "neuf")), Some(Offer::Update { id: "1".into(), username: "camille".into() }));
        assert_eq!(decide(&known, &sent("alex", "x")), Some(Offer::Save { username: "alex".into() }));
        assert_eq!(decide(&[], &sent("", "x")), Some(Offer::Save { username: String::new() }));
    }

    #[test]
    fn password_changes_find_their_account() {
        let known = [login("1", "camille", "un"), login("2", "dom", "deux")];
        let change = |previous: Option<&str>| Submission { previous: previous.map(Into::into), new: true, ..sent("", "neuf") };
        assert_eq!(decide(&known, &change(Some("deux"))), Some(Offer::Update { id: "2".into(), username: "dom".into() }));
        assert_eq!(decide(&known, &change(None)), Some(Offer::Save { username: String::new() }));
        assert_eq!(decide(&known[..1], &change(None)), Some(Offer::Update { id: "1".into(), username: "camille".into() }));
        // Mot de passe fort gardé avant de connaître le nom.
        let known = [login("3", "", "fort")];
        assert_eq!(decide(&known, &sent("camille", "fort")), Some(Offer::Update { id: "3".into(), username: "camille".into() }));
        assert_eq!(decide(&known, &sent("", "fort")), None);
    }

    #[test]
    fn two_steps_are_joined_within_a_site() {
        let now = Instant::now();
        let mut attempt = Attempt::default();
        attempt.username("https://exemple.fr", "camille".into(), now);
        attempt.submit("https://login.exemple.fr", sent("", "x"), now);
        let candidate = attempt.succeeded(now).unwrap();
        assert_eq!((candidate.submission.username.as_str(), candidate.origin.as_str()), ("camille", "https://login.exemple.fr"));
        assert!(attempt.succeeded(now).is_none(), "une seule fois");
        // Jamais d'un site à l'autre.
        attempt.submit("https://pirate.net", sent("", "x"), now);
        assert_eq!(attempt.succeeded(now).unwrap().submission.username, "");
    }

    #[test]
    fn failed_or_old_attempts_are_dropped() {
        let now = Instant::now();
        let mut attempt = Attempt::default();
        // Rien d'envoyé : un changement de page ne veut rien dire.
        attempt.leaving();
        assert!(!attempt.has_left());
        attempt.submit("https://exemple.fr", sent("a", "faux"), now);
        assert!(!attempt.has_left());
        attempt.leaving();
        assert!(attempt.has_left());
        attempt.submit("https://exemple.fr", sent("a", "faux"), now);
        attempt.login_shown("https://exemple.fr");
        assert!(attempt.succeeded(now).is_none());
        // Après un changement, la page de connexion ne veut pas dire un échec.
        attempt.submit("https://exemple.fr", Submission { new: true, ..sent("a", "neuf") }, now);
        attempt.login_shown("https://exemple.fr");
        assert!(attempt.succeeded(now).is_some());
        // Un simple clic sur un bouton compte peu de temps ; un envoi, davantage.
        attempt.submit("https://exemple.fr", Submission { sure: false, ..sent("a", "x") }, now);
        assert!(attempt.succeeded(now + Duration::from_secs(30)).is_none());
        attempt.submit("https://exemple.fr", sent("a", "x"), now);
        attempt.forget_old(now + SURE_LIFE);
        assert!(attempt.is_empty());
        attempt.submit("https://exemple.fr", sent("a", "x"), now);
        attempt.forget_old(now + Duration::from_secs(5));
        attempt.submit("https://exemple.fr", Submission { sure: false, ..sent("a", "x") }, now);
        assert!(attempt.succeeded(now + Duration::from_secs(30)).is_some());
    }
}
