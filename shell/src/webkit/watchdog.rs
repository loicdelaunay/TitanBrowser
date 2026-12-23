//! Pages figées : chaque page affichée reçoit de temps en temps une question
//! sans effet ; celle qui n'y répond plus est signalée au shell, qui propose
//! de la relancer. WebKit n'a pas d'annonce publique équivalente.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::WKWebView;
use titanfox_ipc::TabId;

/// Relevés (un par seconde) sans réponse avant de dire la page figée. Compter
/// les relevés plutôt que le temps évite une fausse alerte au réveil du Mac.
const FROZEN_AFTER: u32 = 10;
/// Rappel tant qu'elle l'est (l'utilisateur a pu choisir d'attendre).
const REMIND_EVERY: u32 = 30;
/// Entre deux questions à une page qui répond.
const REST: u32 = 3;

struct Probe {
    answered: Rc<Cell<bool>>,
    ticks: u32,
    reported: bool,
}

#[derive(Default)]
pub(super) struct Watchdog {
    probes: HashMap<TabId, Probe>,
}

fn ask(webview: &WKWebView) -> Rc<Cell<bool>> {
    let answered = Rc::new(Cell::new(false));
    let done = answered.clone();
    // Une erreur est aussi une réponse : la page vit, ou vient de s'arrêter
    // (ce que WebKit annonce de son côté).
    let handler = RcBlock::new(move |_: *mut AnyObject, _: *mut NSError| done.set(true));
    // SAFETY: WKWebView vivante, sur le fil principal.
    unsafe { webview.evaluateJavaScript_completionHandler(&NSString::from_str("0"), Some(&handler)) };
    answered
}

impl Watchdog {
    /// Relevé d'une page. `watched` : affichée, et sans dialogue ouvert (qui la
    /// bloque à raison). Renvoie `Some(vrai)` si elle est figée, `Some(faux)`
    /// si elle répond de nouveau.
    pub fn tick(&mut self, id: TabId, webview: &WKWebView, watched: bool) -> Option<bool> {
        let Some(probe) = self.probes.get_mut(&id) else {
            if watched {
                self.probes.insert(id, Probe { answered: ask(webview), ticks: 0, reported: false });
            }
            return None;
        };
        probe.ticks += 1;
        if probe.answered.get() {
            let recovered = probe.reported.then_some(false);
            if recovered.is_some() || probe.ticks >= REST {
                self.probes.remove(&id);
            }
            return recovered;
        }
        if !watched && !probe.reported {
            // Masquée ou en dialogue : WebKit peut la mettre en pause.
            self.probes.remove(&id);
            return None;
        }
        let due = if probe.reported { probe.ticks >= REMIND_EVERY } else { probe.ticks >= FROZEN_AFTER };
        if due {
            (probe.reported, probe.ticks) = (true, 0);
        }
        due.then_some(true)
    }

    /// Page retirée. Vrai si elle était figée : son processus est à arrêter.
    pub fn forget(&mut self, id: TabId) -> bool {
        self.probes.remove(&id).is_some_and(|probe| probe.reported && !probe.answered.get())
    }
}
