//! Construction des raccourcis clavier.

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate};

/// Raccourci pour `action`, actif dans le contexte donné (partout si `None`).
/// Le préfixe « secondary- » vaut Commande sur macOS et Ctrl ailleurs.
/// Un raccourci mal écrit est consigné et ignoré plutôt que de faire planter
/// le démarrage.
pub fn binding(
    cx: &App,
    keystrokes: &str,
    action: Box<dyn Action>,
    context: Option<&str>,
) -> Option<KeyBinding> {
    let predicate = match context.map(KeyBindingContextPredicate::parse) {
        Some(Ok(predicate)) => Some(Rc::new(predicate)),
        Some(Err(error)) => {
            log::error!("contexte de raccourci invalide pour « {keystrokes} » : {error}");
            return None;
        },
        None => None,
    };
    KeyBinding::load(keystrokes, action, predicate, false, None, cx)
        .inspect_err(|error| log::error!("raccourci « {keystrokes} » invalide : {error}"))
        .ok()
}
