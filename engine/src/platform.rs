//! Intégration de la zone de rendu dans la fenêtre du shell.
//!
//! Sous Windows, la zone de rendu est une fenêtre sans décoration *possédée*
//! par la fenêtre du shell (qui appartient à un autre processus), et non une
//! fenêtre enfant : GPUI dessine sa fenêtre par DirectComposition, ce qui
//! masque le contenu OpenGL d'une fenêtre enfant. Une fenêtre possédée reste
//! toujours juste au-dessus de sa propriétaire, disparaît quand celle-ci est
//! réduite et n'apparaît ni dans la barre des tâches ni dans Alt+Tab ; il
//! reste à la déplacer avec elle, ce que fait ce module.

use titanfox_ipc::Rect;
use winit::window::{Window, WindowAttributes};

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;

    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_LOCATIONCHANGE, GetWindowThreadProcessId, OBJID_WINDOW, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
        ShowWindow, WINEVENT_OUTOFCONTEXT,
    };
    use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::*;

    struct Placement {
        window: HWND,
        shell: HWND,
        /// Emplacement demandé, relatif à la zone cliente du shell.
        rect: Rect,
    }

    // Lu par le rappel du crochet système, qui ne reçoit aucun contexte.
    static PLACEMENT: Mutex<Option<Placement>> = Mutex::new(None);

    pub fn configure(attributes: WindowAttributes, shell: isize) -> WindowAttributes {
        if shell == 0 {
            return attributes;
        }
        attributes
            .with_owner_window(shell)
            .with_skip_taskbar(true)
            .with_corner_preference(CornerPreference::Round)
    }

    fn hwnd(window: &Window) -> Option<HWND> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    pub fn attach(window: &Window, shell: isize) {
        let Some(window) = hwnd(window) else { return };
        if shell == 0 {
            return;
        }
        *PLACEMENT.lock().unwrap() = Some(Placement { window, shell, rect: Rect::default() });

        // Suit les déplacements de la fenêtre du shell sans attendre un
        // message de sa part : pendant qu'on la fait glisser, la zone de
        // rendu reste collée.
        // SAFETY: `shell` est une fenêtre vivante (voir `Engine::new`) ; le
        // rappel est une fonction statique, appelée sur ce thread par la
        // boucle de messages.
        unsafe {
            let mut process = 0;
            let thread = GetWindowThreadProcessId(shell, &mut process);
            if thread != 0 {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    0,
                    Some(on_shell_moved),
                    process,
                    thread,
                    WINEVENT_OUTOFCONTEXT,
                );
            }
        }
    }

    unsafe extern "system" fn on_shell_moved(
        _hook: HWINEVENTHOOK,
        _event: u32,
        hwnd: HWND,
        object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if object != OBJID_WINDOW {
            return;
        }
        let is_shell = PLACEMENT.lock().is_ok_and(|p| p.as_ref().is_some_and(|p| p.shell == hwnd));
        if is_shell {
            apply();
        }
    }

    fn apply() {
        let Some((window, shell, rect)) = PLACEMENT
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|p| (p.window, p.shell, p.rect)))
        else {
            return;
        };
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        // Le verrou est relâché : `SetWindowPos` rappelle la procédure de la
        // fenêtre de façon synchrone.
        // SAFETY: les deux identifiants désignent des fenêtres ; s'ils sont
        // périmés, les appels échouent sans autre effet.
        unsafe {
            let mut origin = POINT { x: 0, y: 0 };
            if ClientToScreen(shell, &mut origin) == 0 {
                return;
            }
            SetWindowPos(
                window,
                0,
                origin.x + rect.x,
                origin.y + rect.y,
                rect.width as i32,
                rect.height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn place(_window: &Window, rect: Rect) {
        if let Ok(mut placement) = PLACEMENT.lock() {
            if let Some(placement) = placement.as_mut() {
                placement.rect = rect;
            }
        }
        apply();
    }

    pub fn show(window: &Window, visible: bool) {
        let Some(hwnd) = hwnd(window) else { return };
        // Sans activation : afficher une page ne doit pas retirer le focus à
        // la barre d'adresse.
        // SAFETY: `hwnd` est la fenêtre de `window`.
        unsafe {
            ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn focus(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        // SAFETY: idem.
        unsafe {
            SetForegroundWindow(hwnd);
        }
    }

    pub fn focus_shell() {
        let shell = PLACEMENT.lock().ok().and_then(|p| p.as_ref().map(|p| p.shell));
        if let Some(shell) = shell {
            // SAFETY: identifiant de fenêtre ; périmé, l'appel échoue.
            unsafe {
                SetForegroundWindow(shell);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use winit::dpi::{PhysicalPosition, PhysicalSize};

    use super::*;

    // L'intégration dans la fenêtre du shell n'est écrite que pour Windows :
    // ailleurs, le moteur ouvre pour l'instant sa propre fenêtre.
    pub fn configure(attributes: WindowAttributes, _shell: isize) -> WindowAttributes {
        attributes
    }

    pub fn attach(_window: &Window, _shell: isize) {}

    pub fn place(window: &Window, rect: Rect) {
        window.set_outer_position(PhysicalPosition::new(rect.x, rect.y));
        let _ = window.request_inner_size(PhysicalSize::new(rect.width, rect.height));
    }

    pub fn show(window: &Window, visible: bool) {
        window.set_visible(visible);
    }

    pub fn focus(window: &Window) {
        window.focus_window();
    }

    pub fn focus_shell() {}
}

/// Prépare la fenêtre de rendu pour s'insérer dans celle du shell, désignée
/// par son identifiant natif.
pub fn configure(attributes: WindowAttributes, shell: isize) -> WindowAttributes {
    imp::configure(attributes, shell)
}

/// À appeler une fois la fenêtre créée : elle suivra celle du shell.
pub fn attach(window: &Window, shell: isize) {
    imp::attach(window, shell)
}

/// Place la zone de rendu ; `rect` est relatif à la zone cliente du shell.
pub fn place(window: &Window, rect: Rect) {
    imp::place(window, rect)
}

/// Affiche ou masque la zone de rendu, sans lui donner le focus.
pub fn show(window: &Window, visible: bool) {
    imp::show(window, visible)
}

/// Donne le focus clavier à la zone de rendu.
pub fn focus(window: &Window) {
    imp::focus(window)
}

/// Rend le focus clavier à la fenêtre du shell.
pub fn focus_shell() {
    imp::focus_shell()
}
