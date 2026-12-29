//! Raccourcis du navigateur reconnus par un moteur dont la page reçoit le
//! clavier sous forme de codes de touche virtuels Windows (WebView2), d'après
//! la table commune (`titanfox_ipc::shortcuts`).

use titanfox_ipc::Shortcut;
use titanfox_ipc::shortcuts::{Chord, Keymap};

/// Codes de touche virtuels Windows (`VK_*`).
mod vk {
    pub const NUMPAD_0: u32 = 0x60;
    pub const NUMPAD_9: u32 = 0x69;
    pub const ADD: u32 = 0x6B;
    pub const SUBTRACT: u32 = 0x6D;
    pub const F1: u32 = 0x70;
    pub const F24: u32 = 0x87;
    pub const BROWSER_BACK: u32 = 0xA6;
    pub const BROWSER_FORWARD: u32 = 0xA7;
}

/// Touches qui ne dépendent pas de la disposition du clavier, par leur nom.
const NAMED: [(u32, &str); 15] = [
    (0x08, "backspace"),
    (0x09, "tab"),
    (0x0D, "enter"),
    (0x1B, "escape"),
    (0x20, "space"),
    (0x21, "pageup"),
    (0x22, "pagedown"),
    (0x23, "end"),
    (0x24, "home"),
    (0x25, "left"),
    (0x26, "up"),
    (0x27, "right"),
    (0x28, "down"),
    (0x2D, "insert"),
    (0x2E, "delete"),
];

/// Raccourci correspondant à une touche, s'il y en a un. `typed` : le
/// caractère que donne la touche avec Maj si elle est tenue, sans Ctrl ni Alt.
///
/// Les codes des chiffres de la rangée du haut ne dépendent pas de la
/// disposition du clavier : Ctrl+1 fonctionne aussi en AZERTY.
pub fn from_virtual_key(keymap: &Keymap, key: u32, ctrl: bool, shift: bool, alt: bool, typed: Option<char>) -> Option<Shortcut> {
    match key {
        vk::BROWSER_BACK => return Some(Shortcut::Back),
        vk::BROWSER_FORWARD => return Some(Shortcut::Forward),
        _ => {},
    }
    let by_code = match key {
        0x41..=0x5A => char::from_u32(key).map(|letter| letter.to_ascii_lowercase().to_string()),
        0x30..=0x39 if !shift => char::from_u32(key).map(String::from),
        vk::NUMPAD_0..=vk::NUMPAD_9 => Some((key - vk::NUMPAD_0).to_string()),
        vk::ADD => Some("+".into()),
        vk::SUBTRACT => Some("-".into()),
        vk::F1..=vk::F24 => Some(format!("f{}", key - vk::F1 + 1)),
        _ => NAMED.iter().find(|(code, _)| *code == key).map(|(_, name)| (*name).to_owned()),
    };
    let find = |key: String| keymap.get(&Chord { ctrl, alt, shift, cmd: false, key }.normalized().to_string()).copied();
    by_code.and_then(find).or_else(|| typed.filter(|c| !c.is_control()).and_then(|c| find(c.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use titanfox_ipc::shortcuts::{Overrides, keymap};

    const CTRL: (bool, bool, bool) = (true, false, false);
    const CTRL_SHIFT: (bool, bool, bool) = (true, true, false);
    const ALT: (bool, bool, bool) = (false, false, true);
    const NONE: (bool, bool, bool) = (false, false, false);

    fn press(overrides: &Overrides, key: u32, (ctrl, shift, alt): (bool, bool, bool), typed: Option<char>) -> Option<Shortcut> {
        from_virtual_key(&keymap(overrides, false), key, ctrl, shift, alt, typed)
    }

    #[test]
    fn default_shortcuts() {
        let press = |key: u32, held, typed| press(&Overrides::new(), key, held, typed);
        for (key, held, typed, expected) in [
            ('T' as u32, CTRL, Some('t'), Shortcut::NewTab),
            ('T' as u32, CTRL_SHIFT, Some('T'), Shortcut::ReopenClosedTab),
            (0x09, CTRL, None, Shortcut::NextTab),
            (0x09, CTRL_SHIFT, None, Shortcut::PreviousTab),
            (0x25, ALT, None, Shortcut::Back),
            (0x74, NONE, None, Shortcut::Reload),
            (0x74, CTRL, None, Shortcut::HardReload),
            (0x31, CTRL, Some('1'), Shortcut::SelectTab(0)),
            // AZERTY : la touche du 1 écrit « & », celle du 6 « - ».
            (0x31, CTRL, Some('&'), Shortcut::SelectTab(0)),
            (0x36, CTRL, Some('-'), Shortcut::SelectTab(5)),
            (0x39, CTRL, Some('9'), Shortcut::SelectTab(u8::MAX)),
            (0xBD, CTRL, Some('-'), Shortcut::ZoomOut),
            (0xBB, CTRL, Some('='), Shortcut::ZoomIn),
            (0xBB, CTRL_SHIFT, Some('+'), Shortcut::ZoomIn),
            (0x6B, CTRL, Some('+'), Shortcut::ZoomIn),
            (0x60, CTRL, Some('0'), Shortcut::ZoomReset),
            (0xBC, CTRL, Some(','), Shortcut::ShowSettings),
            ('F' as u32, CTRL, Some('f'), Shortcut::Find),
            ('O' as u32, CTRL_SHIFT, Some('O'), Shortcut::ShowBookmarks),
            (0x72, (false, true, false), None, Shortcut::FindPrevious),
            (0x7A, NONE, None, Shortcut::Fullscreen),
            (0x78, NONE, None, Shortcut::ReaderMode),
            (0xA6, NONE, None, Shortcut::Back),
        ] {
            assert_eq!(press(key, held, typed), Some(expected), "{key:#x}");
        }
    }

    #[test]
    fn other_keys_go_to_the_page() {
        let press = |key: u32, held| press(&Overrides::new(), key, held, None);
        for (key, held) in [('T' as u32, NONE), ('C' as u32, CTRL), (0x25, NONE), (0x31, NONE), ('T' as u32, (true, false, true)), (0x1B, NONE)] {
            assert_eq!(press(key, held), None, "{key:#x}");
        }
    }

    #[test]
    fn changed_shortcuts_are_followed() {
        let overrides = Overrides::from([("find".to_owned(), vec!["ctrl-k".to_owned(), "ctrl-;".to_owned()])]);
        assert_eq!(press(&overrides, 'K' as u32, CTRL, Some('k')), Some(Shortcut::Find));
        assert_eq!(press(&overrides, 0xBE, CTRL, Some(';')), Some(Shortcut::Find));
        assert_eq!(press(&overrides, 'F' as u32, CTRL, Some('f')), None);
    }
}
