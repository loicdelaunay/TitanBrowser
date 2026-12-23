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

/// Zone à découper dans une fenêtre possédée, avec arrondi logique optionnel
/// (`Some(0.)` : rectangle net, `None` : arrondi automatique menu / infobulle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub rect: Rect,
    pub radius: Option<f32>,
}

impl Hole {
    pub fn auto(rect: Rect) -> Self {
        Self { rect, radius: None }
    }

    pub fn square(rect: Rect) -> Self {
        Self { rect, radius: Some(0.) }
    }
}

/// Zones `holes` qui rencontrent la zone de rendu `area`, dans son repère :
/// `(gauche, haut, droite, bas)`. Les coordonnées ne sont pas rabotées aux
/// bords : `CreateRoundRectRgn` garde ainsi ses coins arrondis hors de la zone
/// quand un menu déborde de la barre d'outils ou de favoris, et `CombineRgn`
/// découpe ensuite proprement aux limites de `area`.
pub fn local_holes(area: Rect, holes: &[Rect]) -> Vec<(i32, i32, i32, i32)> {
    let (w, h) = (area.width as i32, area.height as i32);
    holes
        .iter()
        .filter_map(|hole| {
            let left = hole.x - area.x;
            let top = hole.y - area.y;
            let right = left + hole.width as i32;
            let bottom = top + hole.height as i32;
            let intersects = left < w && right > 0 && top < h && bottom > 0 && left < right && top < bottom;
            intersects.then_some((left, top, right, bottom))
        })
        .collect()
}

#[cfg(windows)]
mod imp {
    use std::ptr;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        ClientToScreen, CombineRgn, CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, HDC,
        InvalidateRect, RGN_DIFF, SetWindowRgn,
    };
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_LOCATIONCHANGE, GetWindowThreadProcessId, HWND_TOP, OBJID_WINDOW, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        GWL_STYLE, GetClientRect, GetWindowLongPtrW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        SC_KEYMENU, ShowWindow, WINEVENT_OUTOFCONTEXT, WM_ERASEBKGND, WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT, WM_SETICON, WM_SYSCOMMAND,
        WM_SETTEXT, WS_VISIBLE,
    };
    use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::*;

    struct Placement {
        window: isize,
        shell: isize,
        /// Emplacement demandé, relatif à la zone cliente du shell.
        rect: Rect,
        /// Zones du shell à laisser voir (menus, infobulles, panneau latéral).
        holes: Vec<Hole>,
        /// Découpe actuellement appliquée `(l, t, r, b, diamètre)` et taille associée.
        applied_holes: Vec<(i32, i32, i32, i32, i32)>,
        applied_size: (u32, u32),
        /// Facteur d'échelle DPI (pour arrondir les découpes comme le shell).
        scale: f64,
    }

    // Lu par le rappel du crochet système, qui ne reçoit aucun contexte.
    // Peut contenir plusieurs fenêtres possédées (zone principale + panneau latéral).
    static PLACEMENTS: Mutex<Vec<Placement>> = Mutex::new(Vec::new());
    static HOOK_INSTALLED: Mutex<bool> = Mutex::new(false);

    /// Fond des zones de rendu (COLORREF `0x00BBGGRR`), celui des pages avant
    /// leur premier rendu : visible le temps qu'une page s'affiche (changement
    /// d'onglet), à la place de ce qui restait dans la fenêtre.
    static BACKGROUND: AtomicU32 = AtomicU32::new(0x00FF_FFFF);

    pub fn configure(attributes: WindowAttributes, shell: isize) -> WindowAttributes {
        if shell == 0 {
            return attributes;
        }
        attributes
            .with_owner_window(shell)
            .with_skip_taskbar(true)
            .with_corner_preference(CornerPreference::Round)
    }

    fn hwnd(window: &Window) -> Option<isize> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    pub fn attach(window: &Window, shell: isize) {
        let window_scale = window.scale_factor();
        let Some(window) = hwnd(window) else { return };
        if shell == 0 {
            return;
        }
        {
            let mut list = PLACEMENTS.lock().unwrap();
            list.retain(|p| p.window != window);
            list.push(Placement {
                window,
                shell,
                rect: Rect::default(),
                holes: Vec::new(),
                applied_holes: Vec::new(),
                applied_size: (0, 0),
                scale: window_scale,
            });
        }

        // Supprime la bordure grise de 1 px dessinée par DWM sous Windows 11
        // autour des fenêtres arrondies (sinon elle traverse les menus du shell).
        unsafe {
            let none = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                window as HWND,
                DWMWA_BORDER_COLOR as u32,
                (&none as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }

        // Jamais de barre de titre dessinée par-dessus la page (voir `no_frame`).
        // SAFETY: `window` est la fenêtre vivante de ce thread ; `no_frame` est
        // une fonction statique qui se retire elle-même à sa destruction.
        unsafe {
            SetWindowSubclass(window as HWND, Some(no_frame), NO_FRAME_SUBCLASS, 0);
            // Peinte une première fois : la fenêtre ne garde jamais un ancien contenu.
            InvalidateRect(window as HWND, ptr::null(), 1);
        }

        // Suit les déplacements de la fenêtre du shell sans attendre un
        // message de sa part : pendant qu'on la fait glisser, la zone de
        // rendu reste collée. Un seul crochet suffit pour toutes les fenêtres.
        let mut installed = HOOK_INSTALLED.lock().unwrap();
        if !*installed {
            *installed = true;
            // SAFETY: `shell` est une fenêtre vivante (voir `Engine::new`) ; le
            // rappel est une fonction statique, appelée sur ce thread par la
            // boucle de messages.
            unsafe {
                let mut process = 0;
                let thread = GetWindowThreadProcessId(shell as HWND, &mut process);
                if thread != 0 {
                    SetWinEventHook(
                        EVENT_OBJECT_LOCATIONCHANGE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        ptr::null_mut(),
                        Some(on_shell_moved),
                        process,
                        thread,
                        WINEVENT_OUTOFCONTEXT,
                    );
                }
            }
        }
    }

    /// Identifiant de la sous-classe `no_frame`.
    const NO_FRAME_SUBCLASS: usize = 0x5446_4652;
    /// Messages non documentés des fenêtres à thème : dessin de la barre de
    /// titre et du cadre (traités ainsi par Chromium pour ses propres cadres).
    const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
    const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

    /// La zone de rendu n'a pas de cadre visible : winit lui garde le style
    /// d'une fenêtre à barre de titre (pour Aero Snap) mais étend sa zone
    /// cliente sur tout le cadre. Dès qu'une découpe (`SetWindowRgn`) y est
    /// posée, DWM ne dessine plus ce cadre et Windows repeint à sa place une
    /// vieille barre de titre (« TitanFox — contenu », avec ses boutons)
    /// par-dessus la page, à chaque activation ou désactivation de la
    /// fenêtre : par exemple quand une extension ouvre une fenêtre. Rien
    /// n'est donc jamais dessiné hors de la zone cliente.
    ///
    /// Le fond est peint de la couleur des pages : sans cela (winit n'en
    /// peint aucun), le temps qu'une page s'affiche au changement d'onglet,
    /// la zone montrait ce qui restait dans la fenêtre, comme une vieille
    /// fenêtre de Windows sans thème.
    unsafe extern "system" fn no_frame(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _subclass: usize,
        _data: usize,
    ) -> LRESULT {
        // SAFETY: appels de la chaîne de sous-classes pour la fenêtre qui
        // reçoit le message.
        unsafe {
            match msg {
                // -1 : change l'état actif sans repeindre le cadre.
                WM_NCACTIVATE => DefSubclassProc(hwnd, msg, wparam, -1),
                WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,
                // Alt appuyé puis relâché, page au clavier : Windows ouvrirait
                // le menu de la fenêtre, qui n'en a pas, dans une boucle dont
                // seule une autre touche sort. Tout le moteur y resterait figé.
                // GPUI simule justement cette touche pour passer au premier plan.
                WM_SYSCOMMAND if (wparam & 0xFFF0) as u32 == SC_KEYMENU => 0,
                WM_ERASEBKGND => {
                    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    GetClientRect(hwnd, &mut rect);
                    let brush = CreateSolidBrush(BACKGROUND.load(Ordering::Relaxed));
                    FillRect(wparam as HDC, &rect, brush);
                    DeleteObject(brush);
                    1
                },
                // Changer le titre ou l'icône redessine la barre de titre sans
                // passer par WM_NCPAINT : fenêtre « invisible » le temps de
                // l'appel (comme Chromium pour ses cadres).
                WM_SETTEXT | WM_SETICON => {
                    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                    if style & WS_VISIBLE as isize == 0 {
                        return DefSubclassProc(hwnd, msg, wparam, lparam);
                    }
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_VISIBLE as isize));
                    let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                    result
                },
                WM_NCDESTROY => {
                    RemoveWindowSubclass(hwnd, Some(no_frame), NO_FRAME_SUBCLASS);
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                },
                _ => DefSubclassProc(hwnd, msg, wparam, lparam),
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
        let target = hwnd as isize;
        let is_shell = PLACEMENTS.lock().is_ok_and(|list| list.iter().any(|p| p.shell == target));
        if is_shell {
            apply(None);
        }
    }

    fn apply(only: Option<isize>) {
        struct Work {
            window: isize,
            shell: isize,
            rect: Rect,
            holes: Vec<(i32, i32, i32, i32, i32)>,
            changed: bool,
        }
        let work: Vec<Work> = PLACEMENTS
            .lock()
            .ok()
            .map(|mut list| {
                list.iter_mut()
                    .filter(|p| only.is_none_or(|target| p.window == target))
                    .map(|p| {
                        let (w, h) = (p.rect.width as i32, p.rect.height as i32);
                        let menu_diameter = (24.0 * p.scale).round() as i32;
                        let tip_diameter = (8.0 * p.scale).round() as i32;
                        let tip_max_height = (44.0 * p.scale).round() as i32;
                        let holes: Vec<(i32, i32, i32, i32, i32)> = p
                            .holes
                            .iter()
                            .filter_map(|hole| {
                                let left = hole.rect.x - p.rect.x;
                                let top = hole.rect.y - p.rect.y;
                                let right = left + hole.rect.width as i32;
                                let bottom = top + hole.rect.height as i32;
                                let intersects =
                                    left < w && right > 0 && top < h && bottom > 0 && left < right && top < bottom;
                                if !intersects {
                                    return None;
                                }
                                let d = match hole.radius {
                                    Some(r) => (f64::from(r) * 2.0 * p.scale).round() as i32,
                                    None => {
                                        if bottom - top <= tip_max_height {
                                            tip_diameter
                                        } else {
                                            menu_diameter
                                        }
                                    },
                                };
                                Some((left, top, right, bottom, d.max(0)))
                            })
                            .collect();
                        let size = (p.rect.width, p.rect.height);
                        let changed = holes != p.applied_holes || (!holes.is_empty() && size != p.applied_size);
                        p.applied_holes = holes.clone();
                        p.applied_size = size;
                        Work { window: p.window, shell: p.shell, rect: p.rect, holes, changed }
                    })
                    .collect()
            })
            .unwrap_or_default();

        for Work { window, shell, rect, holes, changed } in work {
            if rect.width == 0 || rect.height == 0 {
                continue;
            }
            if changed {
                // SAFETY: les régions créées ici sont soit confiées au système
                // par `SetWindowRgn` (qui les libère), soit supprimées.
                unsafe {
                    if holes.is_empty() {
                        SetWindowRgn(window as HWND, ptr::null_mut(), 1);
                    } else {
                        let region = CreateRectRgn(0, 0, rect.width as i32, rect.height as i32);
                        for (left, top, right, bottom, d) in holes {
                            let hole = if d == 0 {
                                CreateRectRgn(left, top, right + 1, bottom + 1)
                            } else {
                                CreateRoundRectRgn(left, top, right + 1, bottom + 1, d, d)
                            };
                            CombineRgn(region, region, hole, RGN_DIFF);
                            DeleteObject(hole);
                        }
                        if SetWindowRgn(window as HWND, region, 1) == 0 {
                            DeleteObject(region);
                        }
                    }
                }
            }
            // Le verrou est relâché : `SetWindowPos` rappelle la procédure de la
            // fenêtre de façon synchrone.
            // SAFETY: les deux identifiants désignent des fenêtres ; s'ils sont
            // périmés, les appels échouent sans autre effet.
            unsafe {
                let mut origin = POINT { x: 0, y: 0 };
                if ClientToScreen(shell as HWND, &mut origin) == 0 {
                    continue;
                }
                SetWindowPos(
                    window as HWND,
                    ptr::null_mut(),
                    origin.x + rect.x,
                    origin.y + rect.y,
                    rect.width as i32,
                    rect.height as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn set_holes(holes: Vec<Rect>) {
        let converted: Vec<Hole> = holes.into_iter().map(Hole::auto).collect();
        if let Ok(mut list) = PLACEMENTS.lock() {
            for placement in list.iter_mut() {
                placement.holes = converted.clone();
            }
        }
        apply(None);
    }

    pub fn set_holes_for(window: &Window, holes: Vec<Hole>) {
        let Some(target) = hwnd(window) else { return };
        if let Ok(mut list) = PLACEMENTS.lock()
            && let Some(placement) = list.iter_mut().find(|p| p.window == target)
        {
            placement.holes = holes;
        }
        apply(Some(target));
    }

    pub fn place(window: &Window, rect: Rect) {
        let Some(target) = hwnd(window) else { return };
        if let Ok(mut list) = PLACEMENTS.lock()
            && let Some(placement) = list.iter_mut().find(|p| p.window == target)
        {
            placement.rect = rect;
            placement.scale = window.scale_factor();
        }
        apply(Some(target));
    }

    pub fn set_background(red: u8, green: u8, blue: u8) {
        let color = u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16);
        if BACKGROUND.swap(color, Ordering::Relaxed) == color {
            return;
        }
        let windows: Vec<isize> = PLACEMENTS.lock().map(|list| list.iter().map(|p| p.window).collect()).unwrap_or_default();
        for window in windows {
            // SAFETY: identifiant de fenêtre ; périmé, l'appel échoue.
            unsafe {
                InvalidateRect(window as HWND, ptr::null(), 1);
            }
        }
    }

    pub fn raise_top(window: &Window) {
        let Some(target) = hwnd(window) else { return };
        // SAFETY: `target` est la fenêtre possédée valide de `window`.
        unsafe {
            SetWindowPos(target as HWND, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn show(window: &Window, visible: bool) {
        let Some(hwnd) = hwnd(window) else { return };
        // Sans activation : afficher une page ne doit pas retirer le focus à
        // la barre d'adresse.
        // SAFETY: `hwnd` est la fenêtre de `window`.
        unsafe {
            ShowWindow(hwnd as HWND, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn focus(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        // SAFETY: idem.
        unsafe {
            SetForegroundWindow(hwnd as HWND);
        }
    }

    pub fn focus_shell() {
        let shell = PLACEMENTS.lock().ok().and_then(|list| list.first().map(|p| p.shell));
        if let Some(shell) = shell {
            // SAFETY: identifiant de fenêtre ; périmé, l'appel échoue.
            unsafe {
                SetForegroundWindow(shell as HWND);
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

    pub fn set_holes(_holes: Vec<Rect>) {}

    pub fn set_holes_for(_window: &Window, _holes: Vec<Hole>) {}

    pub fn raise_top(_window: &Window) {}

    pub fn set_background(_red: u8, _green: u8, _blue: u8) {}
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

/// Laisse voir ces zones de la fenêtre du shell à travers la zone de rendu.
pub fn set_holes(holes: Vec<Rect>) {
    imp::set_holes(holes)
}

/// Laisse voir ces zones du shell à travers une fenêtre possédée particulière.
pub fn set_holes_for(window: &Window, holes: Vec<Hole>) {
    imp::set_holes_for(window, holes)
}

/// Place la fenêtre possédée au premier plan des fenêtres du même propriétaire (sans focus).
pub fn raise_top(window: &Window) {
    imp::raise_top(window)
}

/// Couleur du fond des zones de rendu, visible le temps qu'une page s'affiche.
pub fn set_background(red: u8, green: u8, blue: u8) {
    imp::set_background(red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn holes_are_clipped_to_the_render_area() {
        let area = rect(10, 100, 800, 600);
        // Menu sous la barre d'outils, débordant au-dessus de la zone :
        // `top` reste négatif pour que l'arrondi du haut ne morde pas dans la page.
        assert_eq!(local_holes(area, &[rect(500, 80, 200, 300)]), [(490, -20, 690, 280)]);
        // Entièrement en dehors : ignoré.
        assert!(local_holes(area, &[rect(0, 0, 100, 50)]).is_empty());
        // Débordement à droite et en bas.
        assert_eq!(local_holes(area, &[rect(700, 600, 300, 300)]), [(690, 500, 990, 800)]);
        assert!(local_holes(area, &[]).is_empty());
    }
}
