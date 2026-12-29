//! Raccourcis de TitanFox saisis pendant que la page a le clavier.

use std::time::{Duration, Instant};

use titanfox_host::{platform, shortcuts::from_virtual_key};
use titanfox_ipc::shortcuts::{Keymap, keymap};
use titanfox_ipc::{EngineMsg, Shortcut};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MAPVK_VK_TO_VSC, MapVirtualKeyW, ToUnicode, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::core::{Interface, Result};

use super::Shared;

/// Combinaisons d'origine, en attendant celles du shell.
pub(super) fn default_keymap() -> Keymap {
    keymap(&Default::default(), false)
}

/// Caractère que donne la touche dans la disposition du clavier, sans Ctrl ni
/// Alt.
fn typed(key: u32, shift: bool) -> Option<char> {
    let mut state = [0u8; 256];
    if shift {
        state[usize::from(VK_SHIFT.0)] = 0x80;
    }
    let mut text = [0u16; 4];
    // SAFETY: tampons locaux ; l'option 4 laisse intact l'état du clavier
    // (accent en attente).
    let length = unsafe { ToUnicode(key, MapVirtualKeyW(key, MAPVK_VK_TO_VSC), Some(&state), &mut text, 4) };
    // Négatif : un accent mort, qui compte aussi.
    (length != 0).then(|| char::decode_utf16(text).next()?.ok()).flatten()
}

/// Touche enfoncée dans la page : un raccourci de TitanFox part au shell, et
/// la page ne le reçoit pas.
pub(super) fn pressed(shared: &Shared, args: &ICoreWebView2AcceleratorKeyPressedEventArgs) -> Result<()> {
    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
    let mut key = 0u32;
    // SAFETY: appels COM pendant le rappel, sur des objets vivants.
    let (ctrl, shift, alt) = unsafe {
        args.KeyEventKind(&mut kind)?;
        if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
            return Ok(());
        }
        args.PhysicalKeyStatus(&mut status)?;
        args.VirtualKey(&mut key)?;
        let down = |key: VIRTUAL_KEY| GetKeyState(i32::from(key.0)) < 0;
        (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU))
    };
    // Nouvelle frappe : la page a eu le temps de prendre la précédente.
    shared.left_to_page.set(None);
    let typed = typed(key, shift);
    let Some(shortcut) = from_virtual_key(&shared.keymap.borrow(), key, ctrl, shift, alt, typed) else {
        // Combinaison retirée à TitanFox par l'utilisateur : elle va à la page,
        // pas à la fonction qu'Edge lui donne (sa recherche, son impression…).
        if from_virtual_key(&default_keymap(), key, ctrl, shift, alt, typed).is_some()
            && let Ok(args) = args.cast::<ICoreWebView2AcceleratorKeyPressedEventArgs2>()
        {
            // SAFETY: idem.
            unsafe { args.SetIsBrowserAcceleratorKeyEnabled(false)? };
        }
        return Ok(());
    };
    if page_first(shortcut) {
        if let Ok(args) = args.cast::<ICoreWebView2AcceleratorKeyPressedEventArgs2>() {
            // SAFETY: idem.
            unsafe { args.SetIsBrowserAcceleratorKeyEnabled(false)? };
        }
        if !status.WasKeyDown.as_bool() {
            shared.left_to_page.set(Some((shortcut, Instant::now())));
        }
        return Ok(());
    }
    // SAFETY: idem.
    unsafe { args.SetHandled(true)? };
    // Une touche maintenue ne répète pas l'action.
    if status.WasKeyDown.as_bool() {
        return Ok(());
    }
    if matches!(shortcut, Shortcut::FocusAddressBar | Shortcut::NewTab) {
        platform::focus_shell();
    }
    shared.send(&EngineMsg::Shortcut { shortcut });
    Ok(())
}

/// Raccourcis que la page peut garder pour elle : Ctrl+S enregistre le document
/// ouvert dans bien des sites (traitements de texte, éditeurs…).
pub(super) fn page_first(shortcut: Shortcut) -> bool {
    shortcut == Shortcut::SavePage
}

/// Touche dont la page n'a rien fait (voir [`page_first`]).
pub(super) const UNUSED_KEY: &str = "__tf_key_unused";
pub(super) const UNUSED_KEY_SCRIPT: &str = "addEventListener('keydown', (e) => { \
    if (!e.isTrusted || e.repeat || /^(Control|Shift|Alt|AltGraph|Meta)$/.test(e.key) || !(e.ctrlKey || e.altKey || e.metaKey || /^F\\d+$/.test(e.key))) return; \
    setTimeout(() => { if (!e.defaultPrevented) window.ipc.postMessage('__tf_key_unused'); }); }, true);";

/// La page n'a pas pris la touche : le raccourci annoncé il y a un instant par
/// WebView2 (la page seule ne peut rien déclencher) part au shell.
pub(super) fn unused(shared: &Shared) {
    if let Some((shortcut, at)) = shared.left_to_page.take()
        && at.elapsed() < Duration::from_secs(2)
    {
        shared.send(&EngineMsg::Shortcut { shortcut });
    }
}
