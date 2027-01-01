//! Protocole DevTools des pages pilotées par un assistant : commandes,
//! événements et dialogues JavaScript.
//!
//! WebView2 a une seule session DevTools par page : TitanFox s'en sert aussi
//! (agent utilisateur annoncé, animations réduites). Les commandes qui
//! écraseraient ces réglages sont complétées au passage.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titanfox_ipc::{DialogKind, EngineMsg, TabId};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler, ScriptDialogOpeningEventHandler,
    take_pwstr,
};
use windows::core::{HSTRING, Interface, PWSTR};

use super::{Engine, Shared, UserEvent};
use crate::devtools;

const DIALOG_OPENING: &str = "Page.javascriptDialogOpening";
const DIALOG_CLOSED: &str = "Page.javascriptDialogClosed";

/// Une page n'est pas suspendue pendant ce temps après la dernière commande.
const DRIVEN_FOR: Duration = Duration::from_secs(600);
/// Laissé à l'assistant pour répondre à un dialogue avant de le montrer.
const DIALOG_DELAY: Duration = Duration::from_millis(400);

/// Ce que le protocole DevTools a demandé pour un onglet.
#[derive(Default)]
pub(super) struct Driven {
    last: Option<Instant>,
    /// Événements déjà suivis.
    watched: HashSet<String>,
    /// Émulation de média en cours (`Emulation.setEmulatedMedia`).
    pub(super) media: Option<Value>,
    /// Agent utilisateur choisi par l'assistant.
    pub(super) user_agent: bool,
}

impl Driven {
    pub(super) fn is_active(&self) -> bool {
        self.last.is_some_and(|last| last.elapsed() < DRIVEN_FOR)
    }
}

/// Dialogue JavaScript ouvert dans une page pilotée.
///
/// Il est annoncé par le protocole DevTools, et par `ScriptDialogOpening` dès
/// que la page a été chargée sans les dialogues de WebView2 (le réglage ne
/// vaut que pour les pages suivantes). Une seule annonce part au shell.
#[derive(Default)]
pub(super) struct PageDialog {
    /// Annoncé par le protocole DevTools.
    native: bool,
    /// Retenu par `ScriptDialogOpening` : la page attend notre réponse.
    held: Option<HeldDialog>,
}

struct HeldDialog {
    args: ICoreWebView2ScriptDialogOpeningEventArgs,
    deferral: ICoreWebView2Deferral,
    kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    message: String,
    default: String,
}

impl HeldDialog {
    fn answer(self, accept: bool, text: Option<&str>) -> windows::core::Result<()> {
        // SAFETY: les arguments restent valides jusqu'à la fin du report.
        unsafe {
            if accept {
                if self.kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT {
                    self.args.SetResultText(&HSTRING::from(text.unwrap_or_default()))?;
                }
                self.args.Accept()?;
            }
            self.deferral.Complete()
        }
    }
}

impl Shared {
    fn cdp_event(&self, id: TabId, session: Option<String>, method: &str, params: String) {
        self.send(&EngineMsg::CdpEvent { id, session, method: method.to_owned(), params });
    }

    /// Événement DevTools reçu de WebView2.
    fn on_cdp_event(&self, id: TabId, session: Option<String>, method: &str, params: String) {
        match method {
            DIALOG_OPENING => {
                let mut dialogs = self.page_dialogs.borrow_mut();
                let dialog = dialogs.entry(id).or_default();
                dialog.native = true;
                if dialog.held.is_some() {
                    return; // Déjà annoncé.
                }
            },
            DIALOG_CLOSED => self.close_page_dialog(id),
            _ => {},
        }
        self.cdp_event(id, session, method, params);
    }

    /// Dialogue que WebView2 confie à TitanFox : retenu jusqu'à la réponse de
    /// l'assistant, ou de l'utilisateur.
    fn on_script_dialog(&self, id: TabId, args: ICoreWebView2ScriptDialogOpeningEventArgs) -> windows::core::Result<()> {
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
        let (mut uri, mut message, mut default) = (PWSTR::null(), PWSTR::null(), PWSTR::null());
        // SAFETY: arguments valides ; les chaînes rendues sont libérées par `take_pwstr`.
        let deferral = unsafe {
            args.Kind(&mut kind)?;
            args.Uri(&mut uri)?;
            args.Message(&mut message)?;
            args.DefaultText(&mut default)?;
            args.GetDeferral()?
        };
        let (uri, message, default) = (take_pwstr(uri), take_pwstr(message), take_pwstr(default));
        let name = match kind {
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => "confirm",
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT => "prompt",
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => "beforeunload",
            _ => "alert",
        };
        let params = json!({ "url": uri, "message": message, "type": name, "hasBrowserHandler": true, "defaultPrompt": default });
        let announced = {
            let mut dialogs = self.page_dialogs.borrow_mut();
            let dialog = dialogs.entry(id).or_default();
            dialog.held = Some(HeldDialog { args, deferral, kind, message, default });
            dialog.native
        };
        if !announced {
            self.cdp_event(id, None, DIALOG_OPENING, params.to_string());
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(DIALOG_DELAY);
            let _ = proxy.send_event(UserEvent::ShowPageDialog { id });
        });
        Ok(())
    }

    /// Répond au dialogue retenu. `None` : la page n'en a pas (il est alors à
    /// WebView2, que le protocole DevTools sait fermer).
    fn answer_page_dialog(&self, id: TabId, accept: bool, text: Option<&str>) -> Option<Result<(), String>> {
        let (held, native) = {
            let mut dialogs = self.page_dialogs.borrow_mut();
            dialogs.get(&id)?.held.as_ref()?;
            let dialog = dialogs.remove(&id)?;
            (dialog.held?, dialog.native)
        };
        // Sans l'emprunt : la page reprend, et peut ouvrir un autre dialogue.
        let result = held.answer(accept, text).map_err(|error| format!("réponse au dialogue : {error}"));
        self.hide_shown_dialog(id);
        // Sinon, la fermeture est annoncée par le protocole DevTools.
        if !native {
            let params = json!({ "result": accept, "userInput": text.unwrap_or_default() });
            self.cdp_event(id, None, DIALOG_CLOSED, params.to_string());
        }
        Some(result)
    }

    /// Dialogue fermé, ou page disparue.
    pub(super) fn close_page_dialog(&self, id: TabId) {
        let closed = self.page_dialogs.borrow_mut().remove(&id);
        if let Some(held) = closed.and_then(|dialog| dialog.held) {
            let _ = held.answer(false, None);
        }
        self.hide_shown_dialog(id);
    }

    fn hide_shown_dialog(&self, id: TabId) {
        if self.shown_dialog.get() == Some(id) {
            self.shown_dialog.set(None);
            self.send(&EngineMsg::HideControl { id });
        }
    }
}

impl Engine {
    /// Commande du protocole DevTools.
    pub(super) fn cdp(&mut self, id: TabId, request: u64, session: Option<&str>, method: &str, params: String) {
        let reply = |shared: &Shared, result| shared.send(&EngineMsg::CdpResult { request, result });
        // Une page suspendue ne répond pas.
        self.resume_tab(id);
        let Some(tab) = self.tabs.get_mut(&id) else {
            return reply(&self.shared, Err(format!("onglet {id} absent du moteur")));
        };
        tab.driven.last = Some(Instant::now());
        let core = tab.core.clone();
        self.draw_aside(id);

        if method == "Page.handleJavaScriptDialog" {
            let asked: Value = serde_json::from_str(&params).unwrap_or_default();
            let accept = asked["accept"].as_bool().unwrap_or(false);
            if let Some(answered) = self.shared.answer_page_dialog(id, accept, asked["promptText"].as_str()) {
                return reply(&self.shared, answered.map(|()| "{}".to_owned()));
            }
        }
        let params = if session.is_none() { self.keep_own_emulation(id, method, params) } else { params };

        let answered = Rc::new(Cell::new(false));
        let (shared, name, done) = (self.shared.clone(), method.to_owned(), answered.clone());
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            if !done.replace(true) {
                let result = match result {
                    Ok(()) => Ok(if json.is_empty() { "{}".to_owned() } else { json }),
                    Err(error) => Err(devtools::error_message(&name, &json, &error.to_string())),
                };
                shared.send(&EngineMsg::CdpResult { request, result });
            }
            Ok(())
        }));
        let (name, params) = (HSTRING::from(method), HSTRING::from(params));
        // SAFETY: appels COM sur une WebView vivante.
        let sent = unsafe {
            match session {
                None => core.CallDevToolsProtocolMethod(&name, &params, &handler),
                Some(session) => core
                    .cast::<ICoreWebView2_11>()
                    .and_then(|core| core.CallDevToolsProtocolMethodForSession(&HSTRING::from(session), &name, &params, &handler)),
            }
        };
        if let Err(error) = sent
            && !answered.replace(true)
        {
            reply(&self.shared, Err(format!("{method} : {error}")));
        }
    }

    /// L'émulation demandée par un assistant garde les réglages de TitanFox,
    /// et les retrouve quand elle s'arrête.
    fn keep_own_emulation(&mut self, id: TabId, method: &str, params: String) -> String {
        let Some(tab) = self.tabs.get_mut(&id) else { return params };
        match method {
            "Emulation.setEmulatedMedia" => {
                let Ok(asked) = serde_json::from_str::<Value>(&params) else { return params };
                let reduced = self.shared.performance.borrow().reduced_motion;
                let merged = devtools::media_params(Some(&asked), reduced).to_string();
                tab.driven.media = devtools::emulates_media(&asked).then_some(asked);
                merged
            },
            "Emulation.setUserAgentOverride" | "Network.setUserAgentOverride" => {
                let asked: Value = serde_json::from_str(&params).unwrap_or_default();
                tab.driven.user_agent = asked["userAgent"].as_str().is_some_and(|text| !text.is_empty());
                if tab.driven.user_agent {
                    return params;
                }
                // SAFETY: appel COM sur une WebView vivante.
                let settings = unsafe { tab.core.Settings() }.and_then(|s| s.cast::<ICoreWebView2Settings2>());
                settings.map(|settings| self.announced_user_agent(&settings, false).1.to_string()).unwrap_or(params)
            },
            _ => params,
        }
    }

    /// Suit ces événements DevTools dans l'onglet. Un même récepteur reçoit
    /// ceux de la page et ceux des cadres attachés (`SessionId`).
    pub(super) fn cdp_watch(&mut self, id: TabId, events: Vec<String>) {
        self.resume_tab(id);
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        tab.driven.last = Some(Instant::now());
        for event in events {
            if !tab.driven.watched.insert(event.clone()) {
                continue;
            }
            let watched = watch_event(&self.shared, id, &tab.core, &event)
                .and_then(|()| if event == DIALOG_OPENING { hold_dialogs(&self.shared, id, &tab.core) } else { Ok(()) });
            if let Err(error) = watched {
                eprintln!("titanfox-webview : onglet {id} : suivi de {event} : {error}");
            }
        }
    }

    /// Montre à l'utilisateur le dialogue d'une page affichée, si l'assistant
    /// n'y a pas répondu : sans cela, la page semblerait figée.
    pub(super) fn show_page_dialog(&self, id: TabId) {
        if !self.is_shown(id) || self.shared.shown_dialog.get().is_some() || self.show_login(id) {
            return;
        }
        let dialogs = self.shared.page_dialogs.borrow();
        let Some(held) = dialogs.get(&id).and_then(|dialog| dialog.held.as_ref()) else { return };
        let (kind, message) = match held.kind {
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => (DialogKind::Confirm, held.message.clone()),
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT => (DialogKind::Prompt, held.message.clone()),
            COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD => {
                (DialogKind::Confirm, "Quitter cette page ? Les modifications apportées seront peut-être perdues.".to_owned())
            },
            _ => (DialogKind::Alert, held.message.clone()),
        };
        self.shared.shown_dialog.set(Some(id));
        self.shared.send(&EngineMsg::Dialog { id, kind, message, default: held.default.clone() });
    }

    /// Réponse de l'utilisateur dans le dialogue du shell.
    pub(super) fn on_dialog_result(&mut self, ok: bool, value: Option<String>) {
        // Le shell a déjà fermé son dialogue.
        if self.on_login_result(ok, value.as_deref()).is_none() {
            let Some(id) = self.shared.shown_dialog.take() else { return };
            if let Some(Err(error)) = self.shared.answer_page_dialog(id, ok, value.as_deref()) {
                eprintln!("titanfox-webview : onglet {id} : {error}");
            }
        }
        // Deux pages côte à côte : l'autre attendait peut-être son tour.
        for other in self.active.into_iter().chain(self.beside.map(|beside| beside.id)) {
            self.show_page_dialog(other);
        }
    }

    /// Le dialogue affiché est celui d'une page visible.
    pub(super) fn dialogs_follow_the_active_tab(&self, active: TabId) {
        if let Some(shown) = self.shared.shown_dialog.get()
            && !self.is_shown(shown)
        {
            self.shared.hide_shown_dialog(shown);
        }
        self.logins_follow_the_active_tab();
        self.show_page_dialog(active);
    }
}

fn watch_event(shared: &Rc<Shared>, id: TabId, core: &ICoreWebView2, event: &str) -> windows::core::Result<()> {
    let (shared, method) = (shared.clone(), event.to_owned());
    let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut params, mut session) = (PWSTR::null(), PWSTR::null());
        // SAFETY: arguments valides ; les chaînes rendues sont libérées par `take_pwstr`.
        unsafe {
            args.ParameterObjectAsJson(&mut params)?;
            // Absent des vieux WebView2, qui n'ont pas non plus de sessions.
            if let Ok(args) = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>() {
                args.SessionId(&mut session)?;
            }
        }
        let (params, session) = (take_pwstr(params), take_pwstr(session));
        shared.on_cdp_event(id, (!session.is_empty()).then_some(session), &method, params);
        Ok(())
    }));
    let mut token = Default::default();
    // SAFETY: inscription COM sur une WebView vivante.
    unsafe { core.GetDevToolsProtocolEventReceiver(&HSTRING::from(event))?.add_DevToolsProtocolEventReceived(&handler, &mut token) }
}

/// Dialogues de la page confiés à TitanFox. WebView2 n'applique le réglage
/// qu'à la prochaine page chargée ; d'ici là, le protocole DevTools seul
/// annonce et ferme ses dialogues.
fn hold_dialogs(shared: &Rc<Shared>, id: TabId, core: &ICoreWebView2) -> windows::core::Result<()> {
    let shared = shared.clone();
    let handler = ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| match args {
        Some(args) => shared.on_script_dialog(id, args),
        None => Ok(()),
    }));
    let mut token = Default::default();
    // SAFETY: idem.
    unsafe {
        core.add_ScriptDialogOpening(&handler, &mut token)?;
        core.Settings()?.SetAreDefaultScriptDialogsEnabled(false)
    }
}
