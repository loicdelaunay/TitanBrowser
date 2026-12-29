//! Construction des raccourcis clavier de l'interface, d'après la table
//! commune aux moteurs (`titanfox_ipc::shortcuts`) et les réglages.

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Keystroke};
use titanfox_ipc::Shortcut;
use titanfox_ipc::shortcuts::{self, Chord, Overrides};

/// Les combinaisons sont-elles celles d'un Mac ?
pub const MAC: bool = cfg!(target_os = "macos");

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
    // Un chiffre désigne sa touche : sinon, en AZERTY, Ctrl+1 demanderait Maj.
    let by_position = keystrokes.ends_with(|c: char| c.is_ascii_digit()) && keystrokes.rsplit('-').next().is_some_and(|key| key.len() == 1);
    KeyBinding::load(keystrokes, action, predicate, by_position, None, cx)
        .inspect_err(|error| log::error!("raccourci « {keystrokes} » invalide : {error}"))
        .ok()
}

/// Installe tous les raccourcis de l'interface, à la place des précédents.
pub fn install(overrides: &Overrides, cx: &mut App) {
    cx.clear_key_bindings();
    cx.bind_keys(crate::text_input::key_bindings(cx));
    cx.bind_keys(crate::browser::key_bindings(overrides, cx));
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-q", crate::Quit, None)]);
}

/// Texte du raccourci principal, pour les menus ; `None` : il n'y en a pas.
pub fn label(overrides: &Overrides, shortcut: Shortcut) -> Option<String> {
    let action = shortcuts::action_of(shortcut)?;
    // ⌘Q est au menu de l'application, hors de la table.
    if MAC && shortcut == Shortcut::Quit && !overrides.contains_key(action.id) {
        return Some("⌘Q".into());
    }
    shortcuts::active_chords(action, overrides, MAC).first().map(|chord| chord.label(MAC))
}

/// Combinaison frappée, écrite comme dans la table.
pub fn chord(keystroke: &Keystroke, cx: &App) -> Chord {
    let modifiers = &keystroke.modifiers;
    let mut key = keystroke.key.clone();
    // Rangée des chiffres : « & » en AZERTY est la touche du 1.
    if !modifiers.shift
        && let Some(digit) = ('0'..='9').find(|digit| {
            let same = Keystroke { modifiers: *modifiers, key: digit.to_string(), key_char: None };
            let mapped = cx.keyboard_mapper().map_key_equivalent(same, true);
            mapped.inner().key == key && !mapped.inner().modifiers.shift
        })
    {
        key = digit.to_string();
    }
    Chord { ctrl: modifiers.control, alt: modifiers.alt, shift: modifiers.shift, cmd: modifiers.platform, key }.normalized()
}
