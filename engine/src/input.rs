//! Traduction des entrées winit vers Servo, et raccourcis du navigateur.

use servo::{Code, Cursor, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton, NamedKey};
use titanfox_ipc::Shortcut;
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
/// cas échéant. La page ne reçoit alors pas la touche.
pub fn shortcut(event: &KeyEvent, state: ModifiersState) -> Option<Shortcut> {
    if event.state != ElementState::Pressed {
        return None;
    }
    let ctrl = state.control_key();
    let shift = state.shift_key();
    let alt = state.alt_key();
    if state.super_key() {
        return None;
    }

    if let WinitKey::Named(named) = &event.logical_key {
        return match (named, ctrl, shift, alt) {
            (WinitNamedKey::Tab, true, false, false) => Some(Shortcut::NextTab),
            (WinitNamedKey::Tab, true, true, false) => Some(Shortcut::PreviousTab),
            (WinitNamedKey::PageDown, true, false, false) => Some(Shortcut::NextTab),
            (WinitNamedKey::PageUp, true, false, false) => Some(Shortcut::PreviousTab),
            (WinitNamedKey::F4, true, false, false) => Some(Shortcut::CloseTab),
            (WinitNamedKey::F5, true, _, false) | (WinitNamedKey::F5, _, true, false) => Some(Shortcut::HardReload),
            (WinitNamedKey::F5, _, _, false) => Some(Shortcut::Reload),
            (WinitNamedKey::F6, false, false, false) => Some(Shortcut::FocusAddressBar),
            (WinitNamedKey::F3, false, false, false) => Some(Shortcut::FindNext),
            (WinitNamedKey::F3, false, true, false) => Some(Shortcut::FindPrevious),
            (WinitNamedKey::F9, false, false, false) => Some(Shortcut::ReaderMode),
            (WinitNamedKey::F11, false, false, false) => Some(Shortcut::Fullscreen),
            (WinitNamedKey::F12, false, false, false) => Some(Shortcut::DevTools),
            (WinitNamedKey::ArrowLeft, false, false, true) => Some(Shortcut::Back),
            (WinitNamedKey::ArrowRight, false, false, true) => Some(Shortcut::Forward),
            (WinitNamedKey::BrowserBack, ..) => Some(Shortcut::Back),
            (WinitNamedKey::BrowserForward, ..) => Some(Shortcut::Forward),
            (WinitNamedKey::BrowserRefresh, ..) => Some(Shortcut::Reload),
            _ => None,
        };
    }

    // Les répétitions automatiques ne doivent pas ouvrir dix onglets.
    if event.repeat {
        return None;
    }

    // Chiffres et zoom : par position physique, pour fonctionner aussi en
    // AZERTY où la rangée du haut produit « & é " » sans Maj.
    if ctrl
        && !alt
        && !shift
        && let PhysicalKey::Code(code) = event.physical_key
    {
        let digit = match code {
            KeyCode::Digit1 => Some(0),
            KeyCode::Digit2 => Some(1),
            KeyCode::Digit3 => Some(2),
            KeyCode::Digit4 => Some(3),
            KeyCode::Digit5 => Some(4),
            KeyCode::Digit6 => Some(5),
            KeyCode::Digit7 => Some(6),
            KeyCode::Digit8 => Some(7),
            KeyCode::Digit9 => Some(u8::MAX),
            _ => None,
        };
        if let Some(index) = digit {
            return Some(Shortcut::SelectTab(index));
        }
        match code {
            KeyCode::Digit0 | KeyCode::Numpad0 => return Some(Shortcut::ZoomReset),
            KeyCode::NumpadAdd => return Some(Shortcut::ZoomIn),
            KeyCode::NumpadSubtract => return Some(Shortcut::ZoomOut),
            _ => {},
        }
    }

    let WinitKey::Character(text) = &event.logical_key else { return None };
    let text = text.to_lowercase();
    match (text.as_str(), ctrl, shift, alt) {
        ("t", true, false, false) => Some(Shortcut::NewTab),
        ("t", true, true, false) => Some(Shortcut::ReopenClosedTab),
        ("w", true, false, false) => Some(Shortcut::CloseTab),
        ("l", true, false, false) => Some(Shortcut::FocusAddressBar),
        ("d", false, false, true) => Some(Shortcut::FocusAddressBar),
        ("d", true, false, false) => Some(Shortcut::ToggleBookmark),
        ("h", true, false, false) => Some(Shortcut::ShowHistory),
        ("o", true, true, false) => Some(Shortcut::ShowBookmarks),
        (",", true, false, false) => Some(Shortcut::ShowSettings),
        ("r", true, true, false) => Some(Shortcut::HardReload),
        ("r", true, _, false) => Some(Shortcut::Reload),
        ("+" | "=", true, _, false) => Some(Shortcut::ZoomIn),
        ("-", true, false, false) => Some(Shortcut::ZoomOut),
        ("f", true, false, false) => Some(Shortcut::Find),
        ("p", true, false, false) => Some(Shortcut::Print),
        ("o", true, false, false) => Some(Shortcut::OpenFile),
        ("j", true, false, false) => Some(Shortcut::ShowDownloads),
        ("n", true, true, false) => Some(Shortcut::NewPrivateWindow),
        ("b", true, true, false) => Some(Shortcut::ToggleBookmarksBar),
        ("i", true, true, false) => Some(Shortcut::DevTools),
        _ => None,
    }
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
