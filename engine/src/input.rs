//! Traduction des entrées winit vers Servo, et raccourcis du navigateur.

use servo::{Code, Cursor, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton, NamedKey};
use titanfox_ipc::Shortcut;
use titanfox_ipc::shortcuts::{Chord, Keymap};
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{
    Key as WinitKey, KeyCode, KeyLocation, ModifiersState, NamedKey as WinitNamedKey, PhysicalKey,
};
use winit::window::CursorIcon;

/// Les noms des touches de winit et de `keyboard-types` suivent tous deux la
/// spécification W3C UI Events : la conversion passe par le nom, sauf pour les
/// quelques touches que winit nomme autrement.
fn key(key: &WinitKey) -> Key {
    match key {
        WinitKey::Character(text) => Key::Character(text.to_string()),
        WinitKey::Named(WinitNamedKey::Space) => Key::Character(" ".into()),
        WinitKey::Named(WinitNamedKey::Super) => Key::Named(NamedKey::Meta),
        WinitKey::Named(named) => {
            Key::Named(format!("{named:?}").parse().unwrap_or(NamedKey::Unidentified))
        },
        WinitKey::Dead(_) => Key::Named(NamedKey::Dead),
        WinitKey::Unidentified(_) => Key::Named(NamedKey::Unidentified),
    }
}

fn code(physical: PhysicalKey) -> Code {
    match physical {
        PhysicalKey::Code(KeyCode::SuperLeft) => Code::MetaLeft,
        PhysicalKey::Code(KeyCode::SuperRight) => Code::MetaRight,
        PhysicalKey::Code(code) => format!("{code:?}").parse().unwrap_or(Code::Unidentified),
        PhysicalKey::Unidentified(_) => Code::Unidentified,
    }
}

fn modifiers(state: ModifiersState) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::CONTROL, state.control_key());
    modifiers.set(Modifiers::SHIFT, state.shift_key());
    modifiers.set(Modifiers::ALT, state.alt_key());
    modifiers.set(Modifiers::META, state.super_key());
    modifiers
}

pub fn keyboard_event(event: &KeyEvent, state: ModifiersState) -> KeyboardEvent {
    let mut modifiers = modifiers(state);
    // AltGr est rapporté comme Ctrl+Alt : quand la touche produit du texte
    // (« @ », « € »…), ce n'est pas un raccourci.
    if event.text.is_some() && modifiers.contains(Modifiers::CONTROL | Modifiers::ALT) {
        modifiers.remove(Modifiers::CONTROL | Modifiers::ALT);
    }
    KeyboardEvent::new_without_event(
        match event.state {
            ElementState::Pressed => KeyState::Down,
            ElementState::Released => KeyState::Up,
        },
        key(&event.logical_key),
        code(event.physical_key),
        match event.location {
            KeyLocation::Standard => Location::Standard,
            KeyLocation::Left => Location::Left,
            KeyLocation::Right => Location::Right,
            KeyLocation::Numpad => Location::Numpad,
        },
        modifiers,
        event.repeat,
        false,
    )
}

/// Raccourci du navigateur correspondant à une frappe faite dans la page, le
/// cas échéant, d'après la table commune. La page ne reçoit alors pas la touche.
pub fn shortcut(event: &KeyEvent, state: ModifiersState, keymap: &Keymap) -> Option<Shortcut> {
    if event.state != ElementState::Pressed || state.super_key() {
        return None;
    }
    let named = match &event.logical_key {
        WinitKey::Named(WinitNamedKey::BrowserBack) => return Some(Shortcut::Back),
        WinitKey::Named(WinitNamedKey::BrowserForward) => return Some(Shortcut::Forward),
        WinitKey::Named(WinitNamedKey::BrowserRefresh) => return Some(Shortcut::Reload),
        WinitKey::Named(named) => Some(named_key(named)),
        // Les répétitions automatiques ne doivent pas ouvrir dix onglets.
        _ if event.repeat => return None,
        _ => None,
    };
    let find = |key: String| {
        let chord = Chord { ctrl: state.control_key(), alt: state.alt_key(), shift: state.shift_key(), cmd: false, key };
        keymap.get(&chord.normalized().to_string()).copied()
    };
    // Chiffres : par position physique, pour fonctionner aussi en AZERTY où la
    // rangée du haut produit « & é " » sans Maj.
    let digit = match event.physical_key {
        PhysicalKey::Code(code) if !state.shift_key() => digit(code).map(|digit| digit.to_string()),
        _ => None,
    };
    let typed = match &event.logical_key {
        WinitKey::Character(text) => Some(text.to_string()),
        _ => None,
    };
    named.or(digit).and_then(find).or_else(|| typed.and_then(find))
}

/// Nom d'une touche dans la table des raccourcis (celui de GPUI).
fn named_key(key: &WinitNamedKey) -> String {
    let name = match key {
        WinitNamedKey::ArrowLeft => "left",
        WinitNamedKey::ArrowRight => "right",
        WinitNamedKey::ArrowUp => "up",
        WinitNamedKey::ArrowDown => "down",
        WinitNamedKey::PageUp => "pageup",
        WinitNamedKey::PageDown => "pagedown",
        // « Tab », « F5 », « Space »… : le même nom, en minuscules.
        other => return format!("{other:?}").to_lowercase(),
    };
    name.to_owned()
}

fn digit(code: KeyCode) -> Option<u8> {
    Some(match code {
        KeyCode::Digit0 | KeyCode::Numpad0 => 0,
        KeyCode::Digit1 | KeyCode::Numpad1 => 1,
        KeyCode::Digit2 | KeyCode::Numpad2 => 2,
        KeyCode::Digit3 | KeyCode::Numpad3 => 3,
        KeyCode::Digit4 | KeyCode::Numpad4 => 4,
        KeyCode::Digit5 | KeyCode::Numpad5 => 5,
        KeyCode::Digit6 | KeyCode::Numpad6 => 6,
        KeyCode::Digit7 | KeyCode::Numpad7 => 7,
        KeyCode::Digit8 | KeyCode::Numpad8 => 8,
        KeyCode::Digit9 | KeyCode::Numpad9 => 9,
        _ => return None,
    })
}

pub fn mouse_button(button: winit::event::MouseButton) -> MouseButton {
    match button {
        winit::event::MouseButton::Left => MouseButton::Primary,
        winit::event::MouseButton::Right => MouseButton::Secondary,
        winit::event::MouseButton::Middle => MouseButton::Auxiliary,
        winit::event::MouseButton::Back => MouseButton::Back,
        winit::event::MouseButton::Forward => MouseButton::Forward,
        winit::event::MouseButton::Other(other) => MouseButton::Other(other),
    }
}

/// `None` : le curseur doit être masqué.
pub fn cursor_icon(cursor: Cursor) -> Option<CursorIcon> {
    Some(match cursor {
        Cursor::None => return None,
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::EResize => CursorIcon::EResize,
        Cursor::NResize => CursorIcon::NResize,
        Cursor::NeResize => CursorIcon::NeResize,
        Cursor::NwResize => CursorIcon::NwResize,
        Cursor::SResize => CursorIcon::SResize,
        Cursor::SeResize => CursorIcon::SeResize,
        Cursor::SwResize => CursorIcon::SwResize,
        Cursor::WResize => CursorIcon::WResize,
        Cursor::EwResize => CursorIcon::EwResize,
        Cursor::NsResize => CursorIcon::NsResize,
        Cursor::NeswResize => CursorIcon::NeswResize,
        Cursor::NwseResize => CursorIcon::NwseResize,
        Cursor::ColResize => CursorIcon::ColResize,
        Cursor::RowResize => CursorIcon::RowResize,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys_convert_by_name() {
        assert_eq!(key(&WinitKey::Named(WinitNamedKey::Enter)), Key::Named(NamedKey::Enter));
        assert_eq!(key(&WinitKey::Named(WinitNamedKey::ArrowLeft)), Key::Named(NamedKey::ArrowLeft));
        assert_eq!(key(&WinitKey::Named(WinitNamedKey::F11)), Key::Named(NamedKey::F11));
        assert_eq!(key(&WinitKey::Named(WinitNamedKey::Super)), Key::Named(NamedKey::Meta));
        assert_eq!(key(&WinitKey::Named(WinitNamedKey::Space)), Key::Character(" ".into()));
        assert_eq!(key(&WinitKey::Character("é".into())), Key::Character("é".into()));
    }

    #[test]
    fn physical_keys_convert_by_name() {
        assert_eq!(code(PhysicalKey::Code(KeyCode::KeyA)), Code::KeyA);
        assert_eq!(code(PhysicalKey::Code(KeyCode::Digit1)), Code::Digit1);
        assert_eq!(code(PhysicalKey::Code(KeyCode::NumpadEnter)), Code::NumpadEnter);
        assert_eq!(code(PhysicalKey::Code(KeyCode::SuperLeft)), Code::MetaLeft);
        assert_eq!(code(PhysicalKey::Code(KeyCode::IntlBackslash)), Code::IntlBackslash);
    }

    #[test]
    fn modifier_state_converts() {
        let m = modifiers(ModifiersState::CONTROL | ModifiersState::SHIFT);
        assert_eq!(m, Modifiers::CONTROL | Modifiers::SHIFT);
    }
}
