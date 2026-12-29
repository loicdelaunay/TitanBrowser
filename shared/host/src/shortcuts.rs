//! Raccourcis du navigateur reconnus par un moteur dont la page reçoit le
//! clavier sous forme de codes de touche virtuels Windows (WebView2).

use titanfox_ipc::Shortcut;

/// Codes de touche virtuels Windows (`VK_*`).
mod vk {
    pub const TAB: u32 = 0x09;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const LEFT: u32 = 0x25;
    pub const RIGHT: u32 = 0x27;
    pub const DIGIT_0: u32 = 0x30;
    pub const NUMPAD_0: u32 = 0x60;
    pub const ADD: u32 = 0x6B;
    pub const SUBTRACT: u32 = 0x6D;
    pub const F4: u32 = 0x73;
    pub const F5: u32 = 0x74;
    pub const F6: u32 = 0x75;
    pub const F3: u32 = 0x72;
    pub const F9: u32 = 0x78;
    pub const F11: u32 = 0x7A;
    pub const F12: u32 = 0x7B;
    pub const OEM_PLUS: u32 = 0xBB;
    pub const OEM_COMMA: u32 = 0xBC;
    pub const OEM_MINUS: u32 = 0xBD;
    pub const BROWSER_BACK: u32 = 0xA6;
    pub const BROWSER_FORWARD: u32 = 0xA7;
}

/// Raccourci correspondant à une touche, s'il y en a un.
///
/// Les codes des chiffres de la rangée du haut ne dépendent pas de la
/// disposition du clavier : Ctrl+1 fonctionne aussi en AZERTY.
pub fn from_virtual_key(key: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
    let letter = |c: char| key == c as u32;
    match (ctrl, shift, alt) {
        (true, false, false) => match key {
            _ if letter('T') => Some(Shortcut::NewTab),
            _ if letter('W') => Some(Shortcut::CloseTab),
            vk::F4 => Some(Shortcut::CloseTab),
            vk::TAB | vk::NEXT => Some(Shortcut::NextTab),
            vk::PRIOR => Some(Shortcut::PreviousTab),
            _ if letter('L') => Some(Shortcut::FocusAddressBar),
            _ if letter('D') => Some(Shortcut::ToggleBookmark),
            _ if letter('H') => Some(Shortcut::ShowHistory),
            _ if letter('R') => Some(Shortcut::Reload),
            _ if letter('F') => Some(Shortcut::Find),
            _ if letter('P') => Some(Shortcut::Print),
            _ if letter('O') => Some(Shortcut::OpenFile),
            _ if letter('J') => Some(Shortcut::ShowDownloads),
            vk::OEM_COMMA => Some(Shortcut::ShowSettings),
            vk::OEM_PLUS | vk::ADD => Some(Shortcut::ZoomIn),
            vk::OEM_MINUS | vk::SUBTRACT => Some(Shortcut::ZoomOut),
            vk::DIGIT_0 | vk::NUMPAD_0 => Some(Shortcut::ZoomReset),
            // Ctrl+1 … Ctrl+8 : onglet n ; Ctrl+9 : dernier onglet.
            0x31..=0x38 => Some(Shortcut::SelectTab((key - 0x31) as u8)),
            0x39 => Some(Shortcut::SelectTab(u8::MAX)),
            _ => None,
        },
        (true, true, false) => match key {
            _ if letter('T') => Some(Shortcut::ReopenClosedTab),
            vk::TAB => Some(Shortcut::PreviousTab),
            _ if letter('O') => Some(Shortcut::ShowBookmarks),
            _ if letter('N') => Some(Shortcut::NewPrivateWindow),
            _ if letter('B') => Some(Shortcut::ToggleBookmarksBar),
            _ if letter('I') => Some(Shortcut::DevTools),
            vk::OEM_PLUS => Some(Shortcut::ZoomIn),
            _ => None,
        },
        (false, false, true) => match key {
            vk::LEFT => Some(Shortcut::Back),
            vk::RIGHT => Some(Shortcut::Forward),
            _ if letter('D') => Some(Shortcut::FocusAddressBar),
            _ => None,
        },
        (false, true, false) => match key {
            vk::F3 => Some(Shortcut::FindPrevious),
            _ => None,
        },
        (false, false, false) => match key {
            vk::F3 => Some(Shortcut::FindNext),
            vk::F9 => Some(Shortcut::ReaderMode),
            vk::F11 => Some(Shortcut::Fullscreen),
            vk::F12 => Some(Shortcut::DevTools),
            vk::F5 => Some(Shortcut::Reload),
            vk::F6 => Some(Shortcut::FocusAddressBar),
            vk::BROWSER_BACK => Some(Shortcut::Back),
            vk::BROWSER_FORWARD => Some(Shortcut::Forward),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_shortcuts() {
        assert_eq!(from_virtual_key('T' as u32, true, false, false), Some(Shortcut::NewTab));
        assert_eq!(from_virtual_key('T' as u32, true, true, false), Some(Shortcut::ReopenClosedTab));
        assert_eq!(from_virtual_key(vk::TAB, true, false, false), Some(Shortcut::NextTab));
        assert_eq!(from_virtual_key(vk::TAB, true, true, false), Some(Shortcut::PreviousTab));
        assert_eq!(from_virtual_key(vk::LEFT, false, false, true), Some(Shortcut::Back));
        assert_eq!(from_virtual_key(vk::F5, false, false, false), Some(Shortcut::Reload));
        assert_eq!(from_virtual_key(0x31, true, false, false), Some(Shortcut::SelectTab(0)));
        assert_eq!(from_virtual_key(0x39, true, false, false), Some(Shortcut::SelectTab(u8::MAX)));
        assert_eq!(from_virtual_key(vk::OEM_MINUS, true, false, false), Some(Shortcut::ZoomOut));
        assert_eq!(from_virtual_key('F' as u32, true, false, false), Some(Shortcut::Find));
        assert_eq!(from_virtual_key('O' as u32, true, false, false), Some(Shortcut::OpenFile));
        assert_eq!(from_virtual_key('O' as u32, true, true, false), Some(Shortcut::ShowBookmarks));
        assert_eq!(from_virtual_key(vk::F3, false, true, false), Some(Shortcut::FindPrevious));
        assert_eq!(from_virtual_key(vk::F11, false, false, false), Some(Shortcut::Fullscreen));
        assert_eq!(from_virtual_key(vk::F9, false, false, false), Some(Shortcut::ReaderMode));
        assert_eq!(from_virtual_key('N' as u32, true, true, false), Some(Shortcut::NewPrivateWindow));
    }

    #[test]
    fn page_keys_are_left_alone() {
        // Ctrl+C, Ctrl+F, lettres seules, Alt+F4 : la page ou le système les traitent.
        assert_eq!(from_virtual_key('C' as u32, true, false, false), None);
        assert_eq!(from_virtual_key('T' as u32, false, false, false), None);
        assert_eq!(from_virtual_key(vk::F4, false, false, true), None);
    }
}
