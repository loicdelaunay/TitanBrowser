//! Ce qui dépend du système d'exploitation : identifiant natif de la fenêtre,
//! focus clavier, choix du GPU, couleur d'accentuation.
//!
//! Seul Windows est implémenté. Les autres systèmes compilent avec des
//! fonctions neutres, pour que le reste du code n'ait pas à s'en soucier.

use std::path::PathBuf;

use gpui::Window;
use serde::{Deserialize, Serialize};

/// GPU demandé pour TitanFox. Le système applique ce choix au lancement des
/// processus : il prend effet au prochain démarrage du navigateur.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuPreference {
    /// Laisser le système choisir.
    #[default]
    Auto,
    /// GPU économe (en général le circuit intégré).
    PowerSaving,
    /// GPU le plus puissant (en général la carte dédiée).
    HighPerformance,
}

/// Dossier des données de l'utilisateur. `TITANFOX_PROFILE_DIR` permet d'en
/// utiliser un autre (tests, profils séparés).
pub fn profile_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TITANFOX_PROFILE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("TitanFox")
}

#[cfg(windows)]
mod imp {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows_registry::CURRENT_USER;

    use super::*;

    const GPU_PREFERENCES_KEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

    pub fn window_id(window: &Window) -> Option<isize> {
        // `Window::window_handle` (GPUI) masque la méthode du trait.
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    pub fn focus_window(id: isize) {
        let hwnd = HWND(id as *mut _);
        // SAFETY: `id` désigne la fenêtre du shell, créée par ce thread ;
        // un identifiant périmé fait seulement échouer l'appel.
        unsafe {
            if GetFocus() != hwnd {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    pub fn gpu_names() -> Vec<String> {
        let mut names = Vec::new();
        // SAFETY: appels COM sans pointeur fourni par nous ; les structures
        // renvoyées sont possédées par les objets `windows`.
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return names };
            for index in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(index) else { break };
                let Ok(desc) = adapter.GetDesc1() else { continue };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let name = String::from_utf16_lossy(&desc.Description);
                let name = name.trim_end_matches('\0').trim().to_owned();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Windows lit ce réglage par exécutable dans le registre de
    /// l'utilisateur ; c'est celui de Paramètres > Affichage > Graphiques.
    pub fn apply_gpu_preference(preference: GpuPreference, executables: &[PathBuf]) -> anyhow::Result<()> {
        let key = CURRENT_USER.create(GPU_PREFERENCES_KEY)?;
        for executable in executables {
            let name = executable.to_string_lossy();
            match preference {
                GpuPreference::Auto => {
                    // Absente, la valeur laisse le choix au système.
                    let _ = key.remove_value(&*name);
                },
                GpuPreference::PowerSaving => key.set_string(&*name, "GpuPreference=1;")?,
                GpuPreference::HighPerformance => key.set_string(&*name, "GpuPreference=2;")?,
            }
        }
        Ok(())
    }

    /// Couleur d'accentuation de Windows, en 0xRRGGBB.
    pub fn accent_color() -> Option<u32> {
        let key = CURRENT_USER.open(r"Software\Microsoft\Windows\DWM").ok()?;
        // Stockée en 0xAABBGGRR.
        let abgr = key.get_u32("AccentColor").ok()?;
        let (r, g, b) = (abgr & 0xff, (abgr >> 8) & 0xff, (abgr >> 16) & 0xff);
        Some((r << 16) | (g << 8) | b)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn window_id(_window: &Window) -> Option<isize> {
        None
    }

    pub fn focus_window(_id: isize) {}

    pub fn gpu_names() -> Vec<String> {
        Vec::new()
    }

    pub fn apply_gpu_preference(_: GpuPreference, _: &[PathBuf]) -> anyhow::Result<()> {
        anyhow::bail!("le choix du GPU n'est pas encore disponible sur ce système")
    }

    pub fn accent_color() -> Option<u32> {
        None
    }
}

/// Identifiant natif de la fenêtre (HWND), transmis au moteur.
pub fn window_id(window: &Window) -> Option<isize> {
    imp::window_id(window)
}

/// Rend le focus clavier à la fenêtre du shell quand il est dans la page.
pub fn focus_window(id: isize) {
    imp::focus_window(id)
}

/// Noms des GPU présents, pour information dans les réglages.
pub fn gpu_names() -> Vec<String> {
    imp::gpu_names()
}

/// Enregistre le GPU demandé pour les exécutables de TitanFox.
pub fn apply_gpu_preference(preference: GpuPreference, executables: &[PathBuf]) -> anyhow::Result<()> {
    imp::apply_gpu_preference(preference, executables)
}

/// Couleur d'accentuation du système (0xRRGGBB), si elle est connue.
pub fn accent_color() -> Option<u32> {
    imp::accent_color()
}
