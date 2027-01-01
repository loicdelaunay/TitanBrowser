//! Serveurs qui demandent un identifiant et un mot de passe (« htaccess »,
//! proxy). Sans nous, WebView2 affiche sa propre fenêtre, qui ne retient
//! rien : la question est confiée au shell, qui y répond lui-même si
//! l'utilisateur a demandé de s'en souvenir.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use serde::Deserialize;
use titanfox_ipc::{EngineMsg, LoginChallenge, Secret, TabId};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{BasicAuthenticationRequestedEventHandler, take_pwstr};
use windows::core::{HSTRING, Interface, PWSTR};

use super::{Engine, Shared, UserEvent};

/// Réponse du shell.
#[derive(Deserialize)]
struct Login {
    user: String,
    password: Secret,
}

/// Requête retenue jusqu'à la réponse.
struct Held {
    args: ICoreWebView2BasicAuthenticationRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    challenge: LoginChallenge,
}

impl Held {
    /// `None` : annulé, le serveur affiche sa page de refus.
    fn answer(self, login: Option<&Login>) -> windows::core::Result<()> {
        // SAFETY: les arguments restent valides jusqu'à la fin du report.
        unsafe {
            match login {
                Some(login) => {
                    let response = self.args.Response()?;
                    response.SetUserName(&HSTRING::from(&login.user))?;
                    response.SetPassword(&HSTRING::from(login.password.expose()))?;
                },
                None => self.args.SetCancel(true)?,
            }
            self.deferral.Complete()
        }
    }
}

type Server = (TabId, String, String);

#[derive(Default)]
pub(super) struct Logins {
    held: RefCell<HashMap<TabId, Vec<Held>>>,
    /// Page dont le shell affiche la question.
    shown: Cell<Option<TabId>>,
    /// Serveurs déjà servis pendant ce chargement : s'ils redemandent, c'est
    /// qu'ils ont refusé.
    answered: RefCell<HashSet<Server>>,
    /// Serveurs à qui des identifiants ont été donnés.
    protected: RefCell<HashSet<String>>,
}

impl Logins {
    /// TitanFox n'a pas les identifiants de ce serveur : ses fichiers sont
    /// téléchargés par la page.
    pub(super) fn is_protected(&self, url: &str) -> bool {
        titanfox_pages::passwords::web_origin(url).is_some_and(|server| self.protected.borrow().contains(&server))
    }
}

fn key(id: TabId, challenge: &LoginChallenge) -> Server {
    (id, challenge.server.clone(), challenge.realm.clone())
}

pub(super) fn watch(shared: &Rc<Shared>, core: &ICoreWebView2, id: TabId) -> windows::core::Result<()> {
    let shared = shared.clone();
    let handler = BasicAuthenticationRequestedEventHandler::create(Box::new(move |_, args| match args {
        Some(args) => shared.login_requested(id, args),
        None => Ok(()),
    }));
    let mut token = Default::default();
    // SAFETY: inscription COM sur une WebView vivante.
    unsafe { core.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(&handler, &mut token) }
}

impl Shared {
    fn login_requested(&self, id: TabId, args: ICoreWebView2BasicAuthenticationRequestedEventArgs) -> windows::core::Result<()> {
        let (mut uri, mut challenge) = (PWSTR::null(), PWSTR::null());
        // SAFETY: arguments valides ; les chaînes rendues sont libérées par `take_pwstr`.
        let deferral = unsafe {
            args.Uri(&mut uri)?;
            args.Challenge(&mut challenge)?;
            args.GetDeferral()?
        };
        let (uri, challenge) = (take_pwstr(uri), take_pwstr(challenge));
        let page = self.documents.borrow().get(&id).cloned().unwrap_or_default();
        let mut challenge = titanfox_pages::http_login::challenge(&uri, &page, &challenge);
        challenge.refused = self.logins.answered.borrow().contains(&key(id, &challenge));
        self.logins.held.borrow_mut().entry(id).or_default().push(Held { args, deferral, challenge });
        let _ = self.proxy.send_event(UserEvent::ShowPageDialog { id });
        Ok(())
    }

    /// La page s'en va : ses questions n'ont plus d'objet.
    pub(super) fn forget_logins(&self, id: TabId) {
        let held = self.logins.held.borrow_mut().remove(&id);
        for held in held.into_iter().flatten() {
            let _ = held.answer(None);
        }
        self.hide_login(id);
    }

    /// Chargement fini : une nouvelle demande ne sera plus un refus.
    pub(super) fn logins_settled(&self, id: TabId) {
        self.logins.answered.borrow_mut().retain(|(tab, ..)| *tab != id);
    }

    fn hide_login(&self, id: TabId) {
        if self.logins.shown.get() == Some(id) {
            self.logins.shown.set(None);
            self.send(&EngineMsg::HideControl { id });
        }
    }
}

impl Engine {
    /// Pose au shell la question de cette page. Vrai : une question est posée.
    pub(super) fn show_login(&self, id: TabId) -> bool {
        let logins = &self.shared.logins;
        if logins.shown.get().is_some() {
            return true;
        }
        let Some(challenge) = logins.held.borrow().get(&id).and_then(|held| held.first()).map(|held| held.challenge.clone()) else {
            return false;
        };
        logins.shown.set(Some(id));
        self.shared.send(&EngineMsg::Login { id, challenge });
        true
    }

    /// Réponse du shell. `None` : elle était pour un dialogue de la page.
    pub(super) fn on_login_result(&self, ok: bool, value: Option<&str>) -> Option<()> {
        let logins = &self.shared.logins;
        let id = logins.shown.take()?;
        let mut all = logins.held.borrow_mut().remove(&id).unwrap_or_default();
        let Some(server) = all.first().map(|held| key(id, &held.challenge)) else { return Some(()) };
        let login = value.filter(|_| ok).and_then(|value| serde_json::from_str::<Login>(value).ok());
        if login.is_some() {
            logins.answered.borrow_mut().insert(server.clone());
            logins.protected.borrow_mut().insert(server.1.clone());
        }
        // La même réponse pour toutes les requêtes que ce serveur a arrêtées.
        let (same, others): (Vec<Held>, Vec<Held>) = all.drain(..).partition(|held| key(id, &held.challenge) == server);
        if !others.is_empty() {
            logins.held.borrow_mut().insert(id, others);
        }
        for held in same {
            if let Err(error) = held.answer(login.as_ref()) {
                eprintln!("titanfox-webview : onglet {id} : réponse au serveur : {error}");
            }
        }
        Some(())
    }

    /// La question affichée est celle d'une page visible.
    pub(super) fn logins_follow_the_active_tab(&self) {
        if let Some(shown) = self.shared.logins.shown.get()
            && !self.is_shown(shown)
        {
            self.shared.hide_login(shown);
        }
    }
}
