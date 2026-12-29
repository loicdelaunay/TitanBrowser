//! Adresses et cartes bancaires : script des pages, messages et remplissage,
//! y compris dans les cadres d'un autre site (paiement chez Stripe, Adyen…).
//!
//! Un cadre d'un autre site a sa propre messagerie WebView2 : son adresse est
//! donc donnée par WebView2 avec chaque message, jamais par la page. Sa place
//! dans l'onglet, elle, ne se lit que dans la page qui le contient.

use titanfox_ipc::{FormFrame, FramePlace, Secret};
use titanfox_pages::forms as pages;
use titanfox_pages::passwords::web_origin;
use webview2_com::{
    FrameChildFrameCreatedEventHandler, FrameCreatedEventHandler, FrameDestroyedEventHandler, FrameWebMessageReceivedEventHandler,
};

use super::*;

#[derive(Default)]
pub(super) struct Forms {
    /// Script des pages (vide : désactivé).
    pub(super) script: RefCell<String>,
    /// Cadres vivants de chaque onglet, par numéro donné ici.
    frames: RefCell<HashMap<(TabId, u32), ICoreWebView2Frame>>,
    last_key: Cell<u32>,
}

impl Forms {
    pub(super) fn forget(&self, id: TabId) {
        // Hors de l'emprunt : libérer un cadre peut rappeler ce module.
        let gone: Vec<_> = {
            let mut frames = self.frames.borrow_mut();
            let keys: Vec<_> = frames.keys().filter(|(tab, _)| *tab == id).copied().collect();
            keys.iter().filter_map(|key| frames.remove(key)).collect()
        };
        drop(gone);
    }
}

fn accepted(message: &str, shared: &Shared) -> bool {
    message.len() <= pages::MAX_MESSAGE && !shared.forms.script.borrow().is_empty()
}

/// Message de la page elle-même ; `source` : adresse donnée par WebView2.
pub(super) fn page_message(shared: &Shared, id: TabId, source: String, message: &str) {
    if accepted(message, shared) {
        shared.send(&EngineMsg::FormMessage { id, page: source.clone(), source, frame: None, body: message.into() });
    }
}

/// Suit les cadres de l'onglet `id`.
pub(super) fn watch(shared: &Rc<Shared>, core: &ICoreWebView2, id: TabId) -> windows::core::Result<()> {
    let core4 = core.cast::<ICoreWebView2_4>()?;
    let shared = Rc::downgrade(shared);
    let mut token = 0;
    // SAFETY: appel COM sur une WebView vivante.
    unsafe {
        core4.add_FrameCreated(
            &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                if let (Some(shared), Some(args)) = (shared.upgrade(), args) {
                    follow(&shared, id, args.Frame()?)?;
                }
                Ok(())
            })),
            &mut token,
        )
    }
}

/// Écoute un cadre, et ceux qu'il contient. Les rappels ne tiennent `Shared`
/// que par une référence faible : lui-même garde le cadre.
fn follow(shared: &Rc<Shared>, id: TabId, frame: ICoreWebView2Frame) -> windows::core::Result<()> {
    // Pas de messagerie par cadre dans un WebView2 trop ancien.
    let Ok(frame2) = frame.cast::<ICoreWebView2Frame2>() else { return Ok(()) };
    let key = shared.forms.last_key.get() + 1;
    shared.forms.last_key.set(key);
    let mut token = 0;
    let weak = Rc::downgrade(shared);
    // SAFETY: appels COM sur un cadre vivant ; les chaînes rendues par
    // WebView2 sont libérées par `take_pwstr`.
    unsafe {
        frame2.add_WebMessageReceived(
            &FrameWebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let (Some(shared), Some(args)) = (weak.upgrade(), args) else { return Ok(()) };
                let (mut source, mut text) = (PWSTR::null(), PWSTR::null());
                args.Source(&mut source)?;
                let source = take_pwstr(source);
                // Un cadre peut envoyer autre chose que du texte : ignoré.
                if args.TryGetWebMessageAsString(&mut text).is_err() {
                    return Ok(());
                }
                let body = Secret::from(take_pwstr(text));
                if let Some(message) = body.expose().strip_prefix(pages::MESSAGE_PREFIX)
                    && accepted(message, &shared)
                {
                    // L'adresse de l'onglet se lit hors de ce rappel.
                    let _ = shared.proxy.send_event(UserEvent::FrameForm { id, key, source, body: message.into() });
                }
                Ok(())
            })),
            &mut token,
        )?;
        let weak = Rc::downgrade(shared);
        frame.add_Destroyed(
            &FrameDestroyedEventHandler::create(Box::new(move |_, _| {
                if let Some(shared) = weak.upgrade() {
                    let gone = shared.forms.frames.borrow_mut().remove(&(id, key));
                    drop(gone);
                }
                Ok(())
            })),
            &mut token,
        )?;
        // Cadres dans ce cadre (WebView2 récent ; sinon, ils sont ignorés).
        if let Ok(frame7) = frame.cast::<ICoreWebView2Frame7>() {
            let weak = Rc::downgrade(shared);
            frame7.add_FrameCreated(
                &FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
                    if let (Some(shared), Some(args)) = (weak.upgrade(), args) {
                        follow(&shared, id, args.Frame()?)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
    }
    shared.forms.frames.borrow_mut().insert((id, key), frame);
    Ok(())
}

fn run_in_frame(frame: &ICoreWebView2Frame, script: &str) {
    // SAFETY: appel COM sur un cadre vivant.
    let _ = frame.cast::<ICoreWebView2Frame2>().and_then(|frame| unsafe {
        frame.ExecuteScript(&HSTRING::from(script), &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))))
    });
}

impl Engine {
    /// Remplissage activé, changé ou arrêté : pour les prochains documents, et
    /// dans les pages et les cadres ouverts.
    pub(super) fn set_form_filler(&mut self, addresses: bool, cards: bool, capture: bool) {
        let enabled = addresses || cards;
        let script = if enabled { pages::document_script(addresses, cards, capture) } else { String::new() };
        if *self.shared.forms.script.borrow() == script {
            return;
        }
        let live = if enabled { script.clone() } else { pages::STOP_SCRIPT.to_owned() };
        *self.shared.forms.script.borrow_mut() = script;
        for tab in self.tabs.values() {
            self.install_addon_scripts(&tab.core, &tab.addon_script_ids);
            let _ = tab.webview.evaluate_script(&live);
        }
        let frames: Vec<_> = self.shared.forms.frames.borrow().values().cloned().collect();
        for frame in frames {
            run_in_frame(&frame, &live);
        }
    }

    /// Message d'un cadre d'un autre site. Quand un de ses champs prend le
    /// focus, la page qui le contient dit où il est.
    pub(super) fn on_frame_form(&self, id: TabId, key: u32, source: String, body: Secret) {
        let Some(tab) = self.tabs.get(&id).filter(|_| self.shared.forms.frames.borrow().contains_key(&(id, key))) else { return };
        let page = super::source(&tab.core);
        let focus = matches!(pages::parse(body.expose()), Some(pages::PageMessage::Focus(_)));
        let message = move |place: Option<FramePlace>| EngineMsg::FormMessage {
            id,
            page: page.clone(),
            source: source.clone(),
            frame: Some(FormFrame { key, place }),
            body: body.clone(),
        };
        if !focus {
            return self.shared.send(&message(None));
        }
        let proxy = self.shared.proxy.clone();
        let _ = tab.webview.evaluate_script_with_callback(pages::FRAME_PLACE_SCRIPT, move |answer| {
            let _ = proxy.send_event(UserEvent::Forward(Box::new(message(pages::frame_place(&answer)))));
        });
    }

    /// Remplit un formulaire. Dernière vérification de ce côté : l'adresse que
    /// WebView2 donne maintenant à l'onglet. Le script revérifie dans la page,
    /// ou dans le cadre, qu'il est encore chez `origin`.
    pub(super) fn fill_form(&self, id: TabId, page: &str, origin: &str, frame: Option<u32>, field: u32, values: &Secret) {
        let Some(tab) = self.tabs.get(&id) else { return };
        if web_origin(&source(&tab.core)).as_deref() != Some(page) {
            return;
        }
        let script = pages::fill_script(origin, frame.is_some(), field, values);
        match frame {
            None if origin == page => {
                let _ = tab.webview.evaluate_script(script.expose());
            },
            None => {},
            Some(key) => {
                let frame = self.shared.forms.frames.borrow().get(&(id, key)).cloned();
                if let Some(frame) = frame {
                    run_in_frame(&frame, script.expose());
                }
            },
        }
    }
}
