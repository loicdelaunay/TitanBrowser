//! Ce qui dépend du système d'exploitation : identifiant natif de la fenêtre,
//! focus clavier, choix du GPU, couleur d'accentuation, lancement avec le
//! système, raccourcis.
//!
//! Seul Windows est implémenté. Les autres systèmes compilent avec des
//! fonctions neutres, pour que le reste du code n'ait pas à s'en soucier.

use std::path::{Path, PathBuf};

use gpui::Window;

pub use titanfox_core::store::GpuPreference;

#[cfg(windows)]
mod imp {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Sur batterie (secteur débranché) ou économiseur d'énergie de Windows actif.
    pub fn memory_pressure() -> bool {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: simple lecture dans une structure locale dont la taille est renseignée.
        if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
            return false;
        }
        super::low_memory(status.ullTotalPhys, status.ullAvailPhys)
    }

    pub fn power_saving() -> Option<super::PowerSaving> {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: simple lecture dans une structure locale.
        unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
        if status.SystemStatusFlag & 1 != 0 {
            Some(super::PowerSaving::EnergySaver)
        } else if status.ACLineStatus == 0 {
            Some(super::PowerSaving::Battery)
        } else {
            None
        }
    }

    pub fn copy_image(png: &[u8], bitmap: &[u8]) -> anyhow::Result<()> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
        use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
        const DIB: u32 = 8;
        struct Open;
        impl Drop for Open {
            fn drop(&mut self) {
                // SAFETY: ouvert par ce thread, juste en dessous.
                let _ = unsafe { CloseClipboard() };
            }
        }
        // SAFETY: presse-papiers ouvert par ce thread jusqu'à la fin ; chaque
        // bloc a la taille copiée, et Windows en devient propriétaire.
        unsafe {
            // Un autre programme peut le tenir un instant.
            let mut tries = 0;
            while let Err(error) = OpenClipboard(None) {
                tries += 1;
                anyhow::ensure!(tries < 10, "occupé : {error}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let _open = Open;
            EmptyClipboard()?;
            for (format, bytes) in [(RegisterClipboardFormatW(windows::core::w!("PNG")), png), (DIB, bitmap)] {
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let target = GlobalLock(block);
                anyhow::ensure!(!target.is_null(), "mémoire indisponible");
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
                let _ = GlobalUnlock(block);
                SetClipboardData(format, Some(HANDLE(block.0)))?;
            }
        }
        Ok(())
    }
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
        if std::env::var_os("TITANFOX_NO_ACTIVATE").is_some() {
            return;
        }
        use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
        let hwnd = HWND(id as *mut _);
        // SAFETY: `id` désigne la fenêtre du shell, créée par ce thread ;
        // un identifiant périmé fait seulement échouer l'appel.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            if GetFocus() != hwnd {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    pub fn cursor_position() -> Option<(i32, i32)> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT::default();
        // SAFETY: `pt` est une variable locale valide.
        unsafe { GetCursorPos(&mut pt).ok()? };
        Some((pt.x, pt.y))
    }

    /// Cherche la fenêtre TitanFox la plus haute dans l'ordre Z sous le point
    /// écran `screen_px`, en ignorant `exclude` (et sa fenêtre moteur enfant).
    /// Renvoie `(hwnd, (client_x, client_y))` en pixels physiques si trouvée.
    pub fn find_window_at(
        screen_px: (i32, i32),
        candidates: &[isize],
        exclude: Option<isize>,
    ) -> Option<(isize, (i32, i32))> {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{LPARAM, POINT, RECT};
        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowRect,
            IsIconic, IsWindowVisible, WS_EX_TRANSPARENT,
        };
        use windows::core::BOOL;

        if candidates.is_empty() {
            return None;
        }

        struct Search<'a> {
            px: (i32, i32),
            candidates: &'a [isize],
            exclude: Option<isize>,
            found: Option<(isize, (i32, i32))>,
        }

        unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` pointe vers `Search` vivant le temps d'`EnumWindows`.
            let state = unsafe { &mut *(lparam.0 as *mut Search<'_>) };
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                    return BOOL(1);
                }
                let mut cloaked: u32 = 0;
                if DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut u32).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                )
                .is_ok()
                    && cloaked != 0
                {
                    return BOOL(1);
                }
                let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if ex_style & WS_EX_TRANSPARENT.0 != 0 {
                    return BOOL(1);
                }
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_err()
                    || rect.right <= rect.left
                    || rect.bottom <= rect.top
                {
                    return BOOL(1);
                }
                let (x, y) = state.px;
                if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
                    return BOOL(1);
                }
                let hwnd_id = hwnd.0 as isize;
                let owner_id = GetWindow(hwnd, GW_OWNER)
                    .ok()
                    .map(|owner| owner.0 as isize)
                    .filter(|&id| id != 0);

                // Si la fenêtre sous le curseur est un candidat (ou sa fenêtre moteur WebView2/Servo) : trouvé !
                let target = if state.candidates.contains(&hwnd_id) {
                    Some(hwnd_id)
                } else if let Some(owner) = owner_id
                    && state.candidates.contains(&owner)
                {
                    Some(owner)
                } else {
                    None
                };
                if let Some(target_id) = target {
                    let mut pt = POINT { x, y };
                    let _ = ScreenToClient(HWND(target_id as *mut _), &mut pt);
                    state.found = Some((target_id, (pt.x, pt.y)));
                    return BOOL(0);
                }
                // Si une autre fenêtre visible (source `exclude`, ou une autre application au-dessus)
                // couvre ce point, on s'arrête : ne pas déposer dans une fenêtre masquée derrière.
                let _ = state.exclude;
                BOOL(0)
            }
        }

        let mut search = Search { px: screen_px, candidates, exclude, found: None };
        // SAFETY: `search` vit pendant toute la durée de l'énumération synchrone.
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search<'_> as isize));
        }
        search.found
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

    /// Préférence enregistrée pour un exécutable (Auto si aucune).
    pub fn gpu_preference_of(executable: &Path) -> GpuPreference {
        let value = CURRENT_USER
            .open(GPU_PREFERENCES_KEY)
            .and_then(|key| key.get_string(&*executable.to_string_lossy()))
            .unwrap_or_default();
        parse_gpu_preference(&value)
    }

    pub fn show_window(id: isize, visible: bool) {
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };
        let hwnd = HWND(id as *mut _);
        // SAFETY: identifiant de la fenêtre du shell ; périmé, l'appel échoue.
        unsafe {
            if visible {
                let command = if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW };
                let _ = ShowWindow(hwnd, command);
                let _ = SetForegroundWindow(hwnd);
            } else {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_VALUE: &str = "TitanFox";

    pub fn set_launch_at_login(command: Option<&str>) -> anyhow::Result<()> {
        let key = CURRENT_USER.create(RUN_KEY)?;
        match command {
            Some(command) => key.set_string(RUN_VALUE, command)?,
            None => {
                let _ = key.remove_value(RUN_VALUE);
            },
        }
        Ok(())
    }

    pub fn launch_at_login() -> Option<String> {
        CURRENT_USER.open(RUN_KEY).ok()?.get_string(RUN_VALUE).ok()
    }

    pub fn create_shortcut(
        path: &Path,
        target: &Path,
        arguments: &str,
        icon: &Path,
        description: &str,
        app_user_model_id: Option<&str>,
    ) -> anyhow::Result<()> {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            IPersistFile,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface};

        // SAFETY: appels COM classiques ; les chaînes vivent jusqu'à la fin
        // des appels. COM peut déjà être initialisé sur ce thread (GPUI) : le
        // résultat de CoInitializeEx est alors ignoré.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            link.SetArguments(&HSTRING::from(arguments))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
            link.SetDescription(&HSTRING::from(description))?;
            // Même identité que la fenêtre de l'application : le raccourci et
            // la fenêtre ouverte forment un seul bouton dans la barre des tâches.
            if let Some(id) = app_user_model_id {
                use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
                use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
                let store: IPropertyStore = link.cast()?;
                let mut value = string_variant(id);
                store.SetValue(&PKEY_AppUserModel_ID, &value)?;
                let _ = windows::Win32::System::Com::StructuredStorage::PropVariantClear(&mut value);
                store.Commit()?;
            }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)?;
        }
        Ok(())
    }

    /// Chaîne dans un PROPVARIANT (VT_LPWSTR), à libérer par `PropVariantClear`.
    ///
    /// # Safety
    /// La mémoire de la chaîne est allouée par COM ; l'appelant libère la variante.
    unsafe fn string_variant(value: &str) -> windows::Win32::System::Com::StructuredStorage::PROPVARIANT {
        use windows::Win32::System::Com::CoTaskMemAlloc;
        use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use windows::Win32::System::Variant::VT_LPWSTR;
        use windows::core::PWSTR;

        let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let mut variant = PROPVARIANT::default();
        // SAFETY: tampon alloué à la bonne taille puis rempli ; la variante
        // en devient propriétaire.
        unsafe {
            let buffer = CoTaskMemAlloc(wide.len() * 2).cast::<u16>();
            if buffer.is_null() {
                return variant;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), buffer, wide.len());
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VT_LPWSTR;
            inner.Anonymous.pwszVal = PWSTR(buffer);
        }
        variant
    }

    /// WebView2 demande lui-même d'ouvrir une autre application.
    pub fn app_for_scheme(_: &str) -> Option<String> {
        None
    }

    /// Progression des téléchargements sur le bouton de la barre des tâches.
    pub fn show_downloads(window: Option<isize>, count: usize, progress: Option<f32>) {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList};
        thread_local! {
            // SAFETY: COM est initialisé sur le fil de l'interface par GPUI.
            static TASKBAR: Option<ITaskbarList3> = unsafe {
                CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                    .and_then(|taskbar| taskbar.HrInit().map(|()| taskbar))
                    .inspect_err(|error| log::warn!("progression dans la barre des tâches : {error}"))
                    .ok()
            };
        }
        let Some(window) = window else { return };
        let hwnd = HWND(window as *mut core::ffi::c_void);
        // SAFETY: fenêtre de ce processus ; un échec (barre des tâches
        // relancée) est sans conséquence.
        TASKBAR.with(|taskbar| unsafe {
            let Some(taskbar) = taskbar else { return };
            let _ = match (count, progress) {
                (0, _) => taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS),
                (_, None) => taskbar.SetProgressState(hwnd, TBPF_INDETERMINATE),
                (_, Some(progress)) => taskbar
                    .SetProgressState(hwnd, TBPF_NORMAL)
                    .and_then(|()| taskbar.SetProgressValue(hwnd, (progress * 1000.) as u64, 1000)),
            };
        });
    }

    /// Fenêtre d'une application web : identité propre dans la barre des
    /// tâches (bouton séparé du navigateur, avec l'icône de l'application),
    /// et épinglage autonome : le raccourci épinglé relance l'application.
    pub fn set_app_identity(window: isize, app_user_model_id: &str, relaunch: &str, name: &str, icon: &Path, icon_png: &[u8]) -> anyhow::Result<()> {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
            PKEY_AppUserModel_RelaunchIconResource,
        };
        use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
        use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateIconFromResourceEx, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, SendMessageW, WM_SETICON,
        };

        let hwnd = HWND(window as *mut core::ffi::c_void);
        let icon_resource = format!("{},0", icon.display());
        // SAFETY: fenêtre vivante de ce processus ; chaque variante est
        // libérée après usage ; les icônes créées restent à la fenêtre.
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
            for (key, value) in [
                (&PKEY_AppUserModel_ID, app_user_model_id),
                (&PKEY_AppUserModel_RelaunchCommand, relaunch),
                (&PKEY_AppUserModel_RelaunchDisplayNameResource, name),
                (&PKEY_AppUserModel_RelaunchIconResource, icon_resource.as_str()),
            ] {
                let mut variant = string_variant(value);
                let result = store.SetValue(key, &variant);
                let _ = PropVariantClear(&mut variant);
                result?;
            }
            store.Commit()?;
            // Icône de la fenêtre (barre de titre, Alt+Tab, barre des tâches) ;
            // Windows accepte directement une image PNG.
            for (kind, size) in [(ICON_BIG, 32), (ICON_SMALL, 16)] {
                if let Ok(handle) = CreateIconFromResourceEx(icon_png, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR) {
                    SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(handle.0 as isize)));
                }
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

    const REGISTERED_APPS_KEY: &str = r"Software\RegisteredApplications";
    const APP_NAME: &str = "TitanFox";
    const CAPABILITIES_KEY: &str = r"Software\Clients\StartMenuInternet\TitanFox\Capabilities";
    const URL_PROG_ID: &str = "TitanFoxURL";
    const HTML_PROG_ID: &str = "TitanFoxHTML";

    fn user_choice_prog_id(scheme: &str) -> Option<String> {
        // Windows 11 24H2+ utilise `UserChoiceLatest\ProgId` ; Windows 10/11 antérieurs utilisent `UserChoice`.
        let latest = format!(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{scheme}\UserChoiceLatest\ProgId"
        );
        if let Ok(prog_id) = CURRENT_USER.open(&latest).and_then(|k| k.get_string("ProgId"))
            && !prog_id.is_empty()
        {
            return Some(prog_id);
        }
        let classic = format!(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{scheme}\UserChoice"
        );
        CURRENT_USER.open(&classic).and_then(|k| k.get_string("ProgId")).ok().filter(|s| !s.is_empty())
    }

    pub fn is_default_browser() -> bool {
        let http = user_choice_prog_id("http");
        let https = user_choice_prog_id("https");
        http.as_deref() == Some(URL_PROG_ID) && https.as_deref() == Some(URL_PROG_ID)
    }

    /// Inscrit TitanFox comme navigateur capable dans HKCU (sans privilèges administrateur).
    pub fn register_default_browser(exe: &Path) -> anyhow::Result<()> {
        use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

        let exe_str = exe.to_string_lossy();
        let icon = format!("{exe_str},0");
        let open_cmd = format!("\"{exe_str}\" \"%1\"");
        let launch_cmd = format!("\"{exe_str}\"");

        // 1. ProgID pour les liens http / https.
        let url_key = CURRENT_USER.create(format!(r"Software\Classes\{URL_PROG_ID}"))?;
        url_key.set_string("", "Lien TitanFox")?;
        url_key.set_string("URL Protocol", "")?;
        CURRENT_USER
            .create(format!(r"Software\Classes\{URL_PROG_ID}\DefaultIcon"))?
            .set_string("", &icon)?;
        CURRENT_USER
            .create(format!(r"Software\Classes\{URL_PROG_ID}\shell\open\command"))?
            .set_string("", &open_cmd)?;
        let url_app = CURRENT_USER.create(format!(r"Software\Classes\{URL_PROG_ID}\Application"))?;
        url_app.set_string("ApplicationName", APP_NAME)?;
        url_app.set_string("ApplicationDescription", "Navigateur web TitanFox")?;
        url_app.set_string("ApplicationIcon", &icon)?;

        // 2. ProgID pour les fichiers web locaux (.html, .htm, .pdf…).
        let html_key = CURRENT_USER.create(format!(r"Software\Classes\{HTML_PROG_ID}"))?;
        html_key.set_string("", "Document web TitanFox")?;
        CURRENT_USER
            .create(format!(r"Software\Classes\{HTML_PROG_ID}\DefaultIcon"))?
            .set_string("", &icon)?;
        CURRENT_USER
            .create(format!(r"Software\Classes\{HTML_PROG_ID}\shell\open\command"))?
            .set_string("", &open_cmd)?;
        let html_app = CURRENT_USER.create(format!(r"Software\Classes\{HTML_PROG_ID}\Application"))?;
        html_app.set_string("ApplicationName", APP_NAME)?;
        html_app.set_string("ApplicationDescription", "Navigateur web TitanFox")?;
        html_app.set_string("ApplicationIcon", &icon)?;

        // 3. Déclaration du navigateur dans StartMenuInternet + Capabilities.
        let client_base = r"Software\Clients\StartMenuInternet\TitanFox";
        CURRENT_USER.create(client_base)?.set_string("", APP_NAME)?;
        CURRENT_USER.create(format!(r"{client_base}\DefaultIcon"))?.set_string("", &icon)?;
        CURRENT_USER.create(format!(r"{client_base}\shell\open\command"))?.set_string("", &launch_cmd)?;

        let caps = CURRENT_USER.create(CAPABILITIES_KEY)?;
        caps.set_string("ApplicationName", APP_NAME)?;
        caps.set_string("ApplicationDescription", "Navigateur web rapide, léger et respectueux de la vie privée.")?;
        caps.set_string("ApplicationIcon", &icon)?;

        let urls = CURRENT_USER.create(format!(r"{CAPABILITIES_KEY}\URLAssociations"))?;
        urls.set_string("http", URL_PROG_ID)?;
        urls.set_string("https", URL_PROG_ID)?;

        let files = CURRENT_USER.create(format!(r"{CAPABILITIES_KEY}\FileAssociations"))?;
        for ext in [".htm", ".html", ".shtml", ".xhtml", ".xht", ".pdf"] {
            files.set_string(ext, HTML_PROG_ID)?;
        }

        CURRENT_USER
            .create(format!(r"{CAPABILITIES_KEY}\Startmenu"))?
            .set_string("StartMenuInternet", APP_NAME)?;

        // 4. Référencement dans RegisteredApplications.
        CURRENT_USER.create(REGISTERED_APPS_KEY)?.set_string(APP_NAME, CAPABILITIES_KEY)?;

        // Prévenir l'Explorateur / Paramètres Windows immédiatement.
        // SAFETY: appel Win32 standard sans pointeur.
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }

    pub fn refresh_default_browser_registration() {
        let registered = CURRENT_USER
            .open(REGISTERED_APPS_KEY)
            .and_then(|k| k.get_string(APP_NAME))
            .is_ok();
        if !registered {
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let expected = format!("\"{}\" \"%1\"", exe.to_string_lossy());
        let current = CURRENT_USER
            .open(format!(r"Software\Classes\{URL_PROG_ID}\shell\open\command"))
            .and_then(|k| k.get_string(""))
            .ok();
        if current.as_deref() != Some(expected.as_str()) {
            let _ = register_default_browser(&exe);
        }
    }

    pub fn open_default_apps_settings() -> anyhow::Result<()> {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};

        let exe = std::env::current_exe()?;
        register_default_browser(&exe)?;

        let deep_link = HSTRING::from(format!("ms-settings:defaultapps?registeredAppUser={APP_NAME}"));
        // SAFETY: chaînes nul-terminées valides le temps de l'appel.
        let res = unsafe { ShellExecuteW(None, w!("open"), &deep_link, None, None, SW_SHOWNORMAL) };
        if (res.0 as isize) <= 32 {
            let fallback = w!("ms-settings:defaultapps");
            let res = unsafe { ShellExecuteW(None, w!("open"), fallback, None, None, SW_SHOWNORMAL) };
            if (res.0 as isize) <= 32 {
                anyhow::bail!("impossible d'ouvrir les paramètres d'applications par défaut de Windows");
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    /// Mode économie d'énergie de macOS, ou Mac débranché.
    #[cfg(target_os = "macos")]
    pub fn power_saving() -> Option<super::PowerSaving> {
        #[link(name = "IOKit", kind = "framework")]
        unsafe extern "C" {
            /// Secondes restantes ; -1 : pas encore estimé, -2 : sur secteur.
            fn IOPSGetTimeRemainingEstimate() -> f64;
        }
        if objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled() {
            return Some(super::PowerSaving::EnergySaver);
        }
        // SAFETY: simple lecture, sans argument.
        (unsafe { IOPSGetTimeRemainingEstimate() } != -2.0).then_some(super::PowerSaving::Battery)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn power_saving() -> Option<super::PowerSaving> {
        None
    }

    /// macOS : niveau de pression mémoire du noyau (1 normal, 2 avertissement,
    /// 4 critique), celui qui déclenche les avertissements des applications.
    #[cfg(target_os = "macos")]
    pub fn memory_pressure() -> bool {
        let mut level: libc::c_int = 0;
        let mut size = std::mem::size_of::<libc::c_int>();
        // SAFETY: lecture d'un entier dans une variable locale de la bonne taille.
        let read = unsafe {
            libc::sysctlbyname(
                c"kern.memorystatus_vm_pressure_level".as_ptr(),
                (&raw mut level).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        read == 0 && level >= 2
    }

    #[cfg(not(target_os = "macos"))]
    pub fn memory_pressure() -> bool {
        false
    }

    pub fn window_id(_window: &Window) -> Option<isize> {
        None
    }

    pub fn focus_window(_id: isize) {}

    pub fn cursor_position() -> Option<(i32, i32)> {
        None
    }

    pub fn find_window_at(
        _screen_px: (i32, i32),
        _candidates: &[isize],
        _exclude: Option<isize>,
    ) -> Option<(isize, (i32, i32))> {
        None
    }

    pub fn gpu_names() -> Vec<String> {
        Vec::new()
    }

    pub fn gpu_preference_of(_: &Path) -> GpuPreference {
        GpuPreference::Auto
    }

    pub fn apply_gpu_preference(_: GpuPreference, _: &[PathBuf]) -> anyhow::Result<()> {
        anyhow::bail!("le choix du GPU n'est pas encore disponible sur ce système")
    }

    pub fn accent_color() -> Option<u32> {
        None
    }

    pub fn show_window(_id: isize, _visible: bool) {}

    pub fn set_launch_at_login(_command: Option<&str>) -> anyhow::Result<()> {
        anyhow::bail!("le lancement avec le système n'est pas encore disponible ici")
    }

    pub fn launch_at_login() -> Option<String> {
        None
    }

    pub fn create_shortcut(_: &Path, _: &Path, _: &str, _: &Path, _: &str, _: Option<&str>) -> anyhow::Result<()> {
        anyhow::bail!("les raccourcis d'application ne sont pas encore disponibles ici")
    }

    pub fn set_app_identity(_: isize, _: &str, _: &str, _: &str, _: &Path, _: &[u8]) -> anyhow::Result<()> {
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn app_for_scheme(_: &str) -> Option<String> {
        None
    }

    #[cfg(not(target_os = "macos"))]
    pub fn show_downloads(_: Option<isize>, _: usize, _: Option<f32>) {}

    #[cfg(not(target_os = "macos"))]
    pub fn is_default_browser() -> bool {
        false
    }

    #[cfg(not(target_os = "macos"))]
    pub fn refresh_default_browser_registration() {}

    #[cfg(not(target_os = "macos"))]
    pub fn open_default_apps_settings() -> anyhow::Result<()> {
        anyhow::bail!("le réglage du navigateur par défaut n'est pas encore disponible sur ce système")
    }

    #[cfg(target_os = "macos")]
    pub use super::mac_dock::show_downloads;
    #[cfg(target_os = "macos")]
    pub use super::mac_default_browser::{app_for_scheme, is_default_browser, open_default_apps_settings, refresh_default_browser_registration};
}

/// Icône du Dock pendant les téléchargements : leur nombre, et un cercle qui
/// se remplit, comme Chrome.
#[cfg(target_os = "macos")]
mod mac_dock {
    use std::cell::Cell;

    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2::runtime::Bool;
    use objc2_app_kit::{NSApplication, NSBezierPath, NSColor, NSImage, NSImageView, NSLineCapStyle};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    const SIDE: f64 = 128.;

    pub fn show_downloads(_: Option<isize>, count: usize, progress: Option<f32>) {
        thread_local!(static SHOWN: Cell<(usize, i32)> = const { Cell::new((0, 0)) });
        // Chaque fenêtre l'appelle : redessinée seulement si quelque chose change.
        let state = if count == 0 { (0, 0) } else { (count, progress.map_or(-1, |progress| (progress * 100.) as i32)) };
        let Some(mtm) = MainThreadMarker::new().filter(|_| SHOWN.replace(state) != state) else { return };
        let app = NSApplication::sharedApplication(mtm);
        let tile = app.dockTile();
        if count == 0 {
            tile.setContentView(None);
            tile.setBadgeLabel(None);
            tile.display();
            return;
        }
        tile.setBadgeLabel(Some(&NSString::from_str(&count.to_string())));
        // SAFETY: lecture d'une propriété sur le fil principal.
        #[allow(unused_unsafe)]
        let icon = unsafe { app.applicationIconImage() };
        let draw = RcBlock::new(move |rect: NSRect| {
            if let Some(icon) = &icon {
                icon.drawInRect(rect);
            }
            let center = NSPoint::new(SIDE / 2., SIDE * 0.3);
            let radius = SIDE * 0.19;
            let disc = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(center.x - radius - 8., center.y - radius - 8.),
                NSSize::new(2. * radius + 16., 2. * radius + 16.),
            ));
            NSColor::colorWithSRGBRed_green_blue_alpha(0., 0., 0., 0.6).setFill();
            disc.fill();
            let arc = |turns: f64, color: &NSColor| {
                let path = NSBezierPath::bezierPath();
                path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(center, radius, 90., 90. - 360. * turns, true);
                path.setLineWidth(9.);
                path.setLineCapStyle(NSLineCapStyle::Round);
                color.setStroke();
                path.stroke();
            };
            arc(0.9999, &NSColor::colorWithSRGBRed_green_blue_alpha(1., 1., 1., 0.3));
            if let Some(progress) = progress.filter(|progress| *progress > 0.) {
                arc(f64::from(progress).min(0.9999), &NSColor::colorWithSRGBRed_green_blue_alpha(1., 1., 1., 1.));
            }
            Bool::YES
        });
        let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(SIDE, SIDE), false, &draw);
        tile.setContentView(Some(&NSImageView::imageViewWithImage(&image, mtm)));
        tile.display();
    }
}

/// Écran de la fenêtre, encoche et barre des menus (bord à bord).
#[cfg(target_os = "macos")]
mod mac_screen {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use dispatch2::{DispatchQueue, DispatchTime, MainThreadBound};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{MainThreadMarker, Message, sel};
    use objc2_app_kit::{
        NSApplication, NSApplicationDidResignActiveNotification, NSApplicationPresentationOptions, NSEvent, NSMainMenuWindowLevel,
        NSNormalWindowLevel, NSScreen, NSView, NSWindow, NSWindowLevel, NSWindowStyleMask,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSString, NSUserDefaults};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{Battery, Notch, SystemWindow, Usual, Window, system_overlay};

    fn native_view(window: &Window) -> Option<Retained<NSView>> {
        let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        // SAFETY: vue de la fenêtre de GPUI, vivante, sur le fil principal.
        let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        Some(view.retain())
    }

    fn native(window: &Window) -> Option<Retained<NSWindow>> {
        native_view(window)?.window()
    }

    pub fn notch(window: &Window) -> Option<Notch> {
        let window = native(window)?;
        let screen = window.screen()?;
        // macOS 12 et suivants ; aucun Mac à encoche n'est plus ancien.
        if !screen.respondsToSelector(sel!(auxiliaryTopLeftArea)) {
            return None;
        }
        let (height, left, right) = (screen.safeAreaInsets().top, screen.auxiliaryTopLeftArea(), screen.auxiliaryTopRightArea());
        let start = left.size.width;
        let end = right.origin.x - screen.frame().origin.x;
        // Le Dock, à gauche de l'écran, peut décaler la fenêtre.
        let shift = window.frame().origin.x - screen.frame().origin.x;
        (height > 0. && start > 0. && end > start).then_some(Notch {
            left: (start - shift).max(0.) as f32,
            width: (end - start) as f32,
            height: height as f32,
        })
    }

    /// Tout l'écran, ou jusqu'au bord du Dock (en bas ou sur un côté).
    fn area(screen: &NSScreen, keep_dock: bool) -> NSRect {
        let mut area = screen.frame();
        if keep_dock {
            let free = screen.visibleFrame();
            area.size.height += area.origin.y - free.origin.y;
            (area.origin, area.size.width) = (free.origin, free.size.width);
        }
        area
    }

    pub fn fill_screen(window: &Window, keep_dock: bool) {
        let (Some(window), Some(mtm)) = (native(window), MainThreadMarker::new()) else { return };
        let Some(frame) = window.screen().map(|screen| area(&screen, keep_dock)) else { return };
        if window.frame() == frame {
            return;
        }
        // Hors de l'affichage en cours : GPUI suit le changement de taille.
        let window = MainThreadBound::new(window, mtm);
        DispatchQueue::main().exec_async(move || {
            if let Some(mtm) = MainThreadMarker::new() {
                window.get(mtm).setFrame_display(frame, true);
            }
        });
    }

    /// Devant la barre des menus et ses icônes, derrière les menus déroulés.
    fn above_menu_bar() -> NSWindowLevel {
        NSMainMenuWindowLevel + 3
    }

    // --- Céder la place au système ---------------------------------------
    //
    // macOS range ses éléments par niveaux : Dock et ⌘Tab 20, recherche
    // (Spotlight) 23, barre des menus 24. Devant celle-ci, la fenêtre couvre
    // aussi les autres, et macOS ne l'annonce pas : une ronde regarde où est la
    // souris et ce qui vient de s'ouvrir, et rend sa place à la fenêtre ensuite.

    const ROUND: Duration = Duration::from_millis(100);
    /// Après un clic dans le Dock (pile dépliée), au plus tard.
    const LINGER: Duration = Duration::from_secs(8);

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        /// Tableau à libérer par l'appelant (interchangeable avec `NSArray`).
        fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> *mut NSArray<NSDictionary<NSString, AnyObject>>;
        fn CGEventSourceCounterForEventType(state: i32, event: u32) -> u32;
    }

    #[derive(Default)]
    struct Guard {
        /// Fenêtre placée devant la barre des menus.
        window: Option<Retained<NSWindow>>,
        yielding: bool,
        running: bool,
        usual: Usual,
        dock: Option<Dock>,
        overlay: bool,
        round: u32,
        /// Souris dans le Dock : nombre de clics à son arrivée.
        in_dock: Option<u32>,
        /// Clic dans le Dock : nombre de clics, et quand la souris en est sortie.
        clicked: Option<(u32, Instant)>,
    }

    thread_local!(static GUARD: RefCell<Guard> = RefCell::default());

    fn clicks() -> u32 {
        // SAFETY: simple lecture (session de l'utilisateur, bouton gauche enfoncé).
        unsafe { CGEventSourceCounterForEventType(0, 1) }
    }

    /// Fenêtres à l'écran des autres programmes.
    fn system_windows() -> Vec<SystemWindow> {
        // SAFETY: fenêtres à l'écran ; le tableau rendu nous appartient.
        let Some(list) = (unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(1, 0)) }) else { return Vec::new() };
        let own = i64::from(std::process::id());
        let number = |window: &NSDictionary<NSString, AnyObject>, key: &str| -> Option<i64> {
            window.objectForKey(&NSString::from_str(key))?.downcast_ref::<NSNumber>().map(|number| number.as_i64())
        };
        list.iter()
            .filter_map(|window| {
                if number(&window, "kCGWindowOwnerPID")? == own {
                    return None;
                }
                let owner = window.objectForKey(&NSString::from_str("kCGWindowOwnerName"));
                let dock = owner.is_some_and(|name| name.downcast_ref::<NSString>().is_some_and(|name| name.to_string() == "Dock"));
                Some(SystemWindow { id: number(&window, "kCGWindowNumber")?, layer: number(&window, "kCGWindowLayer")?, dock })
            })
            .collect()
    }

    /// Réglages du Dock.
    #[derive(Clone, Copy)]
    struct Dock {
        side: Side,
        hides: bool,
        /// Jusqu'où montent ses icônes, grossies au passage de la souris.
        reach: f64,
    }

    #[derive(Clone, Copy)]
    enum Side {
        Left,
        Right,
        Bottom,
    }

    fn dock_settings() -> Dock {
        let dock = NSUserDefaults::standardUserDefaults().persistentDomainForName(&NSString::from_str("com.apple.dock"));
        let read = |key: &str| dock.as_ref()?.objectForKey(&NSString::from_str(key));
        let number = |key: &str| read(key)?.downcast_ref::<NSNumber>().map(|number| number.as_f64());
        let side = read("orientation").and_then(|side| side.downcast_ref::<NSString>().map(|side| side.to_string()));
        let tile = number("tilesize").unwrap_or(48.).clamp(16., 256.);
        let larger = if number("magnification").unwrap_or(0.) == 0. { 0. } else { (number("largesize").unwrap_or(128.) - tile).max(0.) };
        Dock {
            side: match side.as_deref() {
                Some("left") => Side::Left,
                Some("right") => Side::Right,
                _ => Side::Bottom,
            },
            hides: number("autohide").unwrap_or(0.) != 0.,
            reach: tile + larger + 30.,
        }
    }

    impl Guard {
        /// Un tour de ronde : faut-il céder la place ?
        fn must_yield(&mut self, window: &NSWindow) -> bool {
            if self.round.is_multiple_of(2) {
                self.overlay = system_overlay(&system_windows(), &mut self.usual);
            }
            self.round = self.round.wrapping_add(1);
            // Les réglages du Dock changent rarement : relus toutes les cinq secondes.
            let dock = match self.dock {
                Some(dock) if !self.round.is_multiple_of(50) => dock,
                _ => *self.dock.insert(dock_settings()),
            };
            let (mouse, frame) = (NSEvent::mouseLocation(), window.frame());
            // De la souris et de la fenêtre au bord de l'écran où est le Dock.
            let gaps = window.screen().map(|screen| screen.frame()).filter(|screen| contains(*screen, mouse)).map(|screen| match dock.side {
                Side::Bottom => (mouse.y - screen.origin.y, frame.origin.y - screen.origin.y),
                Side::Left => (mouse.x - screen.origin.x, frame.origin.x - screen.origin.x),
                Side::Right => {
                    let edge = screen.origin.x + screen.size.width;
                    (edge - mouse.x, edge - frame.origin.x - frame.size.width)
                },
            });
            if gaps.is_some_and(|(mouse, window)| mouse < window || (dock.hides && mouse < 3.)) {
                self.in_dock.get_or_insert_with(clicks);
                self.clicked = None;
                return true;
            }
            if let Some(before) = self.in_dock {
                // Encore sur une icône grossie, au-dessus du bord du Dock.
                if gaps.is_some_and(|(mouse, window)| mouse < dock.reach.max(window)) {
                    return true;
                }
                self.in_dock = None;
                let now = clicks();
                self.clicked = (now != before).then(|| (now, Instant::now()));
            }
            // Une pile du Dock (Téléchargements) reste dépliée jusqu'au clic suivant.
            if self.clicked.is_some_and(|(count, since)| clicks() != count || since.elapsed() > LINGER) {
                self.clicked = None;
            }
            self.overlay || self.clicked.is_some()
        }
    }

    fn contains(area: NSRect, point: NSPoint) -> bool {
        // Bords compris : au ras de l'écran, la souris est sur sa limite.
        (area.origin.x..=area.origin.x + area.size.width).contains(&point.x) && (area.origin.y..=area.origin.y + area.size.height).contains(&point.y)
    }

    fn patrol() {
        let mut change = None;
        let again = GUARD.with_borrow_mut(|guard| {
            let Some(window) = guard.window.clone() else {
                guard.running = false;
                return false;
            };
            let yielding = guard.must_yield(&window);
            if std::mem::replace(&mut guard.yielding, yielding) != yielding {
                change = Some((window, if yielding { NSNormalWindowLevel } else { above_menu_bar() }));
            }
            true
        });
        if let Some((window, level)) = change {
            window.setLevel(level);
        }
        if again && let Ok(when) = DispatchTime::try_from(ROUND) {
            let _ = DispatchQueue::main().after(when, patrol);
        }
    }

    /// La fenêtre passe devant la barre des menus, sous la garde de la ronde ;
    /// `None` : plus aucune. Rend le niveau à lui donner.
    fn watch_over(window: Option<&NSWindow>) -> NSWindowLevel {
        let (level, start) = GUARD.with_borrow_mut(|guard| {
            let Some(window) = window else {
                *guard = Guard { running: guard.running, ..Guard::default() };
                return (NSNormalWindowLevel, false);
            };
            if guard.window.as_deref() != Some(window) {
                *guard = Guard { running: guard.running, window: Some(window.retain()), ..Guard::default() };
            }
            (if guard.yielding { NSNormalWindowLevel } else { above_menu_bar() }, !std::mem::replace(&mut guard.running, true))
        });
        if start {
            // Hors de cet appel : la fenêtre a d'abord son niveau.
            DispatchQueue::main().exec_async(patrol);
        }
        level
    }

    /// Une autre application passe devant : aucune fenêtre de TitanFox ne doit
    /// rester au-dessus d'elle.
    fn lower_when_inactive() {
        thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if DONE.replace(true) {
            return;
        }
        let block = RcBlock::new(|_| {
            let Some(mtm) = MainThreadMarker::new() else { return };
            watch_over(None);
            for window in NSApplication::sharedApplication(mtm).windows() {
                if window.level() == above_menu_bar() {
                    window.setLevel(NSNormalWindowLevel);
                }
            }
        });
        // SAFETY: notification d'AppKit, remise sur le fil principal ; l'observateur
        // vit autant que TitanFox.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(NSApplicationDidResignActiveNotification),
                None,
                None,
                &block,
            )
        };
        std::mem::forget(observer);
    }

    fn set_menu_bar_hidden(app: &NSApplication, hidden: bool) {
        let current = app.presentationOptions();
        let ours = NSApplicationPresentationOptions::HideDock | NSApplicationPresentationOptions::HideMenuBar;
        if hidden {
            app.setPresentationOptions(ours);
        } else if current.contains(ours) {
            // Seulement ce que TitanFox a caché : macOS gère son plein écran.
            app.setPresentationOptions(NSApplicationPresentationOptions::Default);
        }
    }

    /// Barre des menus et Dock d'une fenêtre bord à bord. `None` : elle ne l'est plus.
    ///
    /// GPUI laisse la barre des menus revenir quand la souris touche le haut
    /// de l'écran, où sont les onglets : cachée pour de bon. macOS impose d'en
    /// faire autant du Dock ; pour le garder, rien n'est caché, et la fenêtre
    /// passe devant la barre des menus tant qu'elle a le clavier.
    pub fn edge_screen(window: &Window, keep_dock: Option<bool>) {
        let (Some(window), Some(mtm)) = (native(window), MainThreadMarker::new()) else { return };
        let window = MainThreadBound::new(window, mtm);
        // Hors de l'événement en cours : la fenêtre au clavier est alors connue.
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let (window, app) = (window.get(mtm), NSApplication::sharedApplication(mtm));
            let (mut level, mut watched) = (NSNormalWindowLevel, false);
            if keep_dock == Some(true) {
                lower_when_inactive();
                // Les bulles des extensions ont le clavier, mais lui appartiennent.
                let front = app.isActive()
                    && app.keyWindow().is_some_and(|key| {
                        key == *window || key.parentWindow().is_some_and(|parent| parent == *window) || key.sheetParent().is_some_and(|parent| parent == *window)
                    });
                if front {
                    (level, watched) = (watch_over(Some(window)), true);
                    let automatic = NSApplicationPresentationOptions::AutoHideDock | NSApplicationPresentationOptions::AutoHideMenuBar;
                    let current = app.presentationOptions();
                    // Ce que GPUI a demandé en entrant dans le mode.
                    if current.contains(automatic) && !current.contains(NSApplicationPresentationOptions::FullScreen) {
                        app.setPresentationOptions(NSApplicationPresentationOptions::Default);
                    }
                    set_menu_bar_hidden(&app, false);
                }
            } else {
                set_menu_bar_hidden(&app, keep_dock.is_some());
            }
            // Fenêtre qui quitte le mode, ou n'a plus le clavier.
            if !watched && GUARD.with_borrow(|guard| guard.window.as_deref() == Some(&**window)) {
                watch_over(None);
            }
            if window.level() != level {
                window.setLevel(level);
            }
        });
    }

    /// Réduit dans le Dock une fenêtre sans bordure. macOS le refuse sans le
    /// style correspondant, et le Dock doit revenir pour qu'on l'y retrouve :
    /// TitanFox reste l'application active.
    pub fn minimize_borderless(window: &Window) {
        let (Some(view), Some(mtm)) = (native_view(window), MainThreadMarker::new()) else { return };
        let view = MainThreadBound::new(view, mtm);
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let view = view.get(mtm);
            let Some(window) = view.window() else { return };
            set_menu_bar_hidden(&NSApplication::sharedApplication(mtm), false);
            window.setStyleMask(window.styleMask() | NSWindowStyleMask::Miniaturizable);
            // Changer de style retire le clavier à la page.
            window.makeFirstResponder(Some(view));
            window.miniaturize(None);
        });
    }

    pub fn battery() -> Option<Battery> {
        let output = std::process::Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().ok()?;
        super::parse_battery(&String::from_utf8_lossy(&output.stdout))
    }
}

/// Navigateur par défaut de macOS, par les Services de lancement : TitanFox y
/// est inscrit avec les adresses et documents de son `Info.plist`.
#[cfg(target_os = "macos")]
mod mac_default_browser {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use anyhow::Context as _;
    use block2::RcBlock;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSError, NSString, NSURL};

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        /// `CFURLRef` est interchangeable avec `NSURL`.
        fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
    }

    /// Paquet TitanFox.app en cours d'exécution.
    fn bundle() -> Option<PathBuf> {
        crate::profile::app_bundle(&crate::profile::exe_dir()?)
    }

    /// Nom de l'application qui ouvre les liens de ce schéma (« Claude »).
    pub fn app_for_scheme(scheme: &str) -> Option<String> {
        let link = NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://")))
            .or_else(|| NSURL::URLWithString(&NSString::from_str(&format!("{scheme}:a"))))?;
        let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link)?.path()?.to_string();
        std::path::Path::new(&app).file_stem().map(|name| name.to_string_lossy().into_owned())
    }

    fn file_url(path: &std::path::Path) -> objc2::rc::Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
    }

    fn register(bundle: &std::path::Path) {
        let url = file_url(bundle);
        // SAFETY: NSURL vivante, que CoreServices lit comme une CFURL.
        let status = unsafe { LSRegisterURL((&raw const *url).cast(), 1) };
        if status != 0 {
            log::warn!("inscription de TitanFox auprès de macOS : erreur {status}");
        }
    }

    /// Demandé à chaque dessin des réglages : la réponse vaut deux secondes.
    pub fn is_default_browser() -> bool {
        thread_local!(static LAST: Cell<Option<(Instant, bool)>> = const { Cell::new(None) });
        if let Some((at, answer)) = LAST.get()
            && at.elapsed() < Duration::from_secs(2)
        {
            return answer;
        }
        let answer = (|| {
            let web = NSURL::URLWithString(&NSString::from_str("https://exemple.fr/"))?;
            let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&web)?.path()?.to_string();
            Some(PathBuf::from(app).canonicalize().ok()? == bundle()?.canonicalize().ok()?)
        })()
        .unwrap_or(false);
        LAST.set(Some((Instant::now(), answer)));
        answer
    }

    /// Nouvelle version ou application déplacée : macOS relit ce qu'elle sait ouvrir.
    pub fn refresh_default_browser_registration() {
        if let Some(bundle) = bundle() {
            std::thread::spawn(move || register(&bundle));
        }
    }

    /// Demande à macOS de faire de TitanFox le navigateur par défaut : le
    /// système pose lui-même la question. Déjà fait : ouvre ses réglages.
    pub fn open_default_apps_settings() -> anyhow::Result<()> {
        if is_default_browser() {
            let settings = NSURL::URLWithString(&NSString::from_str("x-apple.systempreferences:com.apple.Desktop-Settings.extension"));
            let opened = settings.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
            anyhow::ensure!(opened, "les Réglages Système ne s'ouvrent pas");
            return Ok(());
        }
        let bundle = bundle().context("TitanFox n'est pas lancé depuis son application")?;
        // Ouverte sans avoir été rangée, l'application tourne depuis une copie
        // provisoire que macOS efface ensuite.
        anyhow::ensure!(
            !bundle.to_string_lossy().contains("/AppTranslocation/"),
            "rangez d'abord TitanFox dans le dossier Applications, puis relancez-le"
        );
        register(&bundle);
        let app = file_url(&bundle);
        // `http` suffit : macOS change `https` avec lui.
        let done = RcBlock::new(|error: *mut NSError| {
            // SAFETY: nul, ou une erreur valide pendant le rappel.
            if let Some(error) = unsafe { error.as_ref() } {
                log::info!("navigateur par défaut inchangé : {}", error.localizedDescription());
            }
        });
        NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
            &app,
            &NSString::from_str("http"),
            Some(&done),
        );
        Ok(())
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

/// Affiche (et met au premier plan) ou masque la fenêtre.
pub fn show_window(id: isize, visible: bool) {
    imp::show_window(id, visible)
}

/// Lance `command` à l'ouverture de session, ou ne lance plus rien (`None`).
pub fn set_launch_at_login(command: Option<&str>) -> anyhow::Result<()> {
    imp::set_launch_at_login(command)
}

/// Commande lancée à l'ouverture de session, si TitanFox y est inscrit.
pub fn launch_at_login() -> Option<String> {
    imp::launch_at_login()
}

/// Crée un raccourci (.lnk) vers `target`, avec l'identité de barre des
/// tâches `app_user_model_id` (application web).
pub fn create_shortcut(
    path: &Path,
    target: &Path,
    arguments: &str,
    icon: &Path,
    description: &str,
    app_user_model_id: Option<&str>,
) -> anyhow::Result<()> {
    imp::create_shortcut(path, target, arguments, icon, description, app_user_model_id)
}

/// Identité de barre des tâches d'une fenêtre d'application web (Windows) :
/// son propre bouton, son icône, et un épinglage qui relance `relaunch`.
pub fn set_app_identity(
    window: isize,
    app_user_model_id: &str,
    relaunch: &str,
    name: &str,
    icon: &Path,
    icon_png: &[u8],
) -> anyhow::Result<()> {
    imp::set_app_identity(window, app_user_model_id, relaunch, name, icon, icon_png)
}

/// Lit une valeur « GpuPreference=N; » du registre de Windows.
fn parse_gpu_preference(value: &str) -> GpuPreference {
    let number = value
        .split(';')
        .find_map(|part| part.trim().strip_prefix("GpuPreference="))
        .and_then(|n| n.trim().parse::<u32>().ok());
    match number {
        Some(1) => GpuPreference::PowerSaving,
        Some(2) => GpuPreference::HighPerformance,
        _ => GpuPreference::Auto,
    }
}

/// Préférence de GPU enregistrée dans le système pour un exécutable.
pub fn gpu_preference_of(executable: &Path) -> GpuPreference {
    imp::gpu_preference_of(executable)
}

/// Exécutable du moteur à lancer pour un GPU donné.
///
/// Windows retient le GPU par chemin d'exécutable : pour qu'une application
/// web ait son propre GPU, son moteur est lancé depuis un lien physique
/// (même fichier, autre chemin) rangé dans `data/gpu/`, auquel la préférence
/// est attachée.
pub fn engine_for_gpu(engine: &Path, data_dir: &Path, gpu: GpuPreference) -> PathBuf {
    let folder = match gpu {
        GpuPreference::Auto => return engine.to_path_buf(),
        GpuPreference::PowerSaving => "power-saving",
        GpuPreference::HighPerformance => "high-performance",
    };
    let Some(name) = engine.file_name() else { return engine.to_path_buf() };
    let alias = data_dir.join("gpu").join(folder).join(name);
    let result = (|| -> anyhow::Result<()> {
        let source = std::fs::metadata(engine)?;
        let current = std::fs::metadata(&alias).ok();
        // Après une mise à jour, le lien désigne encore l'ancien fichier.
        let stale = current.is_none_or(|meta| {
            meta.len() != source.len() || meta.modified().ok() != source.modified().ok()
        });
        if stale {
            std::fs::create_dir_all(alias.parent().unwrap_or(data_dir))?;
            let _ = std::fs::remove_file(&alias);
            if std::fs::hard_link(engine, &alias).is_err() {
                std::fs::copy(engine, &alias)?;
            }
        }
        apply_gpu_preference(gpu, std::slice::from_ref(&alias))
    })();
    match result {
        Ok(()) => alias,
        Err(error) => {
            log::warn!("moteur dédié au GPU indisponible : {error:#}");
            engine.to_path_buf()
        },
    }
}

/// Encoche de l'écran, en points depuis son coin haut gauche.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Notch {
    pub left: f32,
    pub width: f32,
    pub height: f32,
}

/// Fenêtre à l'écran d'un autre programme (Mac).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
struct SystemWindow {
    id: i64,
    layer: i64,
    dock: bool,
}

/// Ce qui est à l'écran d'habitude, et ne compte donc pas.
#[derive(Default)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
struct Usual {
    others: Option<std::collections::HashSet<i64>>,
    /// Fenêtres du Dock quand rien n'est ouvert. Par leur nombre : caché
    /// (plein écran) puis remontré, il en change.
    docks: usize,
}

/// Quelque chose du système vient-il de s'ouvrir sous la barre des menus
/// (recherche, ⌘Tab, Mission Control, lanceur d'une autre application) ?
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn system_overlay(windows: &[SystemWindow], usual: &mut Usual) -> bool {
    const DOCK: i64 = 20;
    const MENU_BAR: i64 = 24;
    // Le Dock laisse au niveau 18 un fond après Mission Control.
    let docks = windows.iter().filter(|window| window.dock && window.layer == DOCK).count();
    if docks > 0 && (usual.docks == 0 || docks < usual.docks) {
        usual.docks = docks;
    }
    // En dessous de 8, ce sont des fenêtres flottantes ordinaires.
    let others: std::collections::HashSet<i64> =
        windows.iter().filter(|window| !window.dock && (8..MENU_BAR).contains(&window.layer)).map(|window| window.id).collect();
    let known = usual.others.get_or_insert_with(|| others.clone());
    // Refermé, il comptera la prochaine fois.
    known.retain(|id| others.contains(id));
    docks > usual.docks || others.iter().any(|id| !known.contains(id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Réponse de `pmset -g batt` ; `None` : pas de batterie.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn parse_battery(text: &str) -> Option<Battery> {
    let line = text.lines().find(|line| line.contains("InternalBattery"))?;
    let percent = line.split('%').next()?.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse::<u8>().ok()?;
    Some(Battery { percent: percent.min(100), charging: text.contains("'AC Power'") })
}

#[cfg(target_os = "macos")]
pub use mac_screen::{battery, edge_screen, fill_screen, minimize_borderless, notch};

#[cfg(not(target_os = "macos"))]
pub fn notch(_: &Window) -> Option<Notch> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn fill_screen(_: &Window, _keep_dock: bool) {}

#[cfg(not(target_os = "macos"))]
pub fn edge_screen(_: &Window, _keep_dock: Option<bool>) {}

#[cfg(not(target_os = "macos"))]
pub fn minimize_borderless(_: &Window) {}

/// Ailleurs, le mode n'existe que simulé (voir `browser::edge`).
#[cfg(not(target_os = "macos"))]
pub fn battery() -> Option<Battery> {
    // `TITANFOX_ENERGIE=secteur` : branché.
    Some(Battery { percent: 82, charging: std::env::var("TITANFOX_ENERGIE").is_ok_and(|state| state == "secteur") })
}

/// Raison d'économiser la mémoire et l'énergie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub enum PowerSaving {
    /// Ordinateur sur batterie.
    Battery,
    /// Économiseur d'énergie de Windows, mode économie d'énergie de macOS.
    EnergySaver,
}

/// Sur batterie ou en économie d'énergie (`None` : sur secteur, ou inconnu).
///
/// `TITANFOX_ENERGIE=batterie` ou `economie` simule cet état (essais).
pub fn power_saving() -> Option<PowerSaving> {
    match std::env::var("TITANFOX_ENERGIE").as_deref() {
        Ok("batterie") => Some(PowerSaving::Battery),
        Ok("economie") => Some(PowerSaving::EnergySaver),
        Ok("secteur") => None,
        _ => imp::power_saving(),
    }
}

/// Copie une image. Windows : en PNG, et dans le format qu'attendent les
/// programmes plus anciens (Paint, Word), que GPUI n'écrit pas.
pub fn copy_image(png: &[u8], image: &image::RgbaImage, cx: &gpui::App) {
    #[cfg(windows)]
    match imp::copy_image(png, &bitmap(image)) {
        Ok(()) => return,
        Err(error) => log::warn!("presse-papiers : {error}"),
    }
    let _ = image;
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(gpui::ImageFormat::Png, png.to_vec())));
}

/// Image « DIB » de Windows : en-tête, puis lignes de bas en haut en bleu,
/// vert, rouge, alignées sur quatre octets. La transparence devient du blanc.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn bitmap(image: &image::RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let row = (width as usize * 3).next_multiple_of(4);
    let size = row * height as usize;
    let mut out = Vec::with_capacity(40 + size);
    for value in [40, width, height, 1 | (24 << 16), 0, size as u32, 3780, 3780, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for line in image.rows().rev() {
        for image::Rgba([red, green, blue, alpha]) in line {
            let over = |color: &u8| ((u32::from(*color) * u32::from(*alpha) + 255 * (255 - u32::from(*alpha))) / 255) as u8;
            out.extend_from_slice(&[over(blue), over(green), over(red)]);
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// Version du système (« 26.1 », « 26200 »), pour les rapports.
pub fn os_version() -> String {
    #[cfg(windows)]
    let version = windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_string("CurrentBuild"))
        .ok();
    #[cfg(target_os = "macos")]
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    #[cfg(not(any(windows, target_os = "macos")))]
    let version = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok().map(|text| text.trim().to_owned());
    version.unwrap_or_else(|| "?".into())
}

/// La mémoire vive manque (décharger des onglets en libère). Windows : voir
/// [`low_memory`] ; macOS : niveau de pression du noyau ; ailleurs : jamais.
pub fn memory_pressure() -> bool {
    imp::memory_pressure()
}

/// Seuils de « pression modérée » de Chrome sous Windows : moins de 1 000 Mo
/// disponibles sur une machine d'au moins 3 Go, moins de 500 Mo en dessous.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn low_memory(total_bytes: u64, available_bytes: u64) -> bool {
    const MB: u64 = 1024 * 1024;
    let threshold = if total_bytes >= 3 * 1024 * MB { 1000 * MB } else { 500 * MB };
    total_bytes > 0 && available_bytes < threshold
}

/// Position actuelle du curseur à l'écran (pixels physiques), si disponible.
pub fn cursor_position() -> Option<(i32, i32)> {
    imp::cursor_position()
}

/// Fenêtre candidate la plus haute (ordre Z) sous `screen_px`, et coordonnées
/// locales client en pixels physiques.
pub fn find_window_at(
    screen_px: (i32, i32),
    candidates: &[isize],
    exclude: Option<isize>,
) -> Option<(isize, (i32, i32))> {
    imp::find_window_at(screen_px, candidates, exclude)
}

/// Application qui ouvre les liens d'un schéma (macOS), par son nom.
pub fn app_for_scheme(scheme: &str) -> Option<String> {
    imp::app_for_scheme(scheme)
}

/// Téléchargements en cours sur l'icône du système : bouton de la barre des
/// tâches (Windows), icône du Dock avec leur nombre (macOS). `progress` :
/// inconnue si `None`.
pub fn show_downloads(window: Option<isize>, count: usize, progress: Option<f32>) {
    imp::show_downloads(window, count, progress);
}

/// Indique si TitanFox est actuellement le navigateur par défaut du système (`http` et `https`).
pub fn is_default_browser() -> bool {
    imp::is_default_browser()
}

/// Enregistre TitanFox dans le système puis ouvre les paramètres d'applications par défaut.
pub fn open_default_apps_settings() -> anyhow::Result<()> {
    imp::open_default_apps_settings()
}

/// Met à jour le chemin inscrit dans le registre si l'exécutable portable a été déplacé.
pub fn refresh_default_browser_registration() {
    imp::refresh_default_browser_registration();
}

/// Dossier « Téléchargements » de l'utilisateur.
pub fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    home.map(|home| home.join("Downloads")).unwrap_or_else(std::env::temp_dir)
}

/// Ouvre un fichier avec l'application associée.
pub fn open_file(path: &Path) {
    #[cfg(windows)]
    let result = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(path).spawn();
    if let Err(error) = result {
        log::warn!("ouverture de {} : {error}", path.display());
    }
}

/// Montre un fichier dans le gestionnaire de fichiers (sélectionné).
pub fn reveal_file(path: &Path) {
    if cfg!(windows) && path.exists() {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        if let Err(error) = std::process::Command::new("explorer").arg(select).spawn() {
            log::warn!("ouverture de {} : {error}", path.display());
        }
    } else if let Some(dir) = path.parent() {
        open_folder(dir);
    }
}

/// Ouvre un dossier dans le gestionnaire de fichiers du système.
pub fn open_folder(path: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(program).arg(path).spawn() {
        log::warn!("ouverture de {} : {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_bitmaps_are_bottom_up_and_aligned() {
        let mut image = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]));
        image.put_pixel(0, 1, image::Rgba([200, 100, 50, 0]));
        let bitmap = bitmap(&image);
        // 40 octets d'en-tête, puis deux lignes de 9 octets portées à 12.
        assert_eq!(bitmap.len(), 40 + 24);
        assert_eq!(&bitmap[40..46], [255, 255, 255, 30, 20, 10], "ligne du bas d'abord, transparence en blanc");
        assert_eq!(&bitmap[52..55], [30, 20, 10]);
    }

    /// Niveaux relevés sous macOS 15 et 26.
    #[test]
    fn search_and_app_switcher_are_noticed() {
        let window = |id, layer, dock| SystemWindow { id, layer, dock };
        let calm = [window(1, 20, true), window(2, 24, false), window(3, 25, false), window(4, 0, false)];
        let mut usual = Usual::default();
        let mut opened = |extra: &[SystemWindow]| system_overlay(&[&calm, extra].concat(), &mut usual);
        assert!(!opened(&[]));
        assert!(opened(&[window(9, 23, false)]), "recherche");
        assert!(!opened(&[]), "refermée");
        assert!(opened(&[window(10, 20, true)]), "⌘Tab");
        assert!(!opened(&[window(11, 18, true)]), "fond laissé par Mission Control");
        assert!(!opened(&[window(12, 3, false), window(13, 25, false)]), "vidéo flottante, icône de la barre");
        // Présent dès le départ : ne compte qu'une fois refermé puis rouvert.
        let mut usual = Usual::default();
        let busy = [window(1, 20, true), window(9, 23, false)];
        assert!(!system_overlay(&busy, &mut usual));
        assert!(!system_overlay(&busy[..1], &mut usual));
        assert!(system_overlay(&busy, &mut usual));
        // Sortie d'un plein écran : le Dock revient, avec une autre fenêtre.
        let mut usual = Usual::default();
        assert!(!system_overlay(&[], &mut usual));
        assert!(!system_overlay(&[window(30, 20, true)], &mut usual));
        assert!(!system_overlay(&[window(31, 20, true)], &mut usual));
        assert!(system_overlay(&[window(31, 20, true), window(32, 20, true)], &mut usual));
    }

    #[test]
    fn battery_of_a_mac() {
        let text = |source: &str, line: &str| format!("Now drawing from '{source}'\n -InternalBattery-0 (id=21364835)\t{line} present: true\n");
        let parsed = |percent, charging| Some(super::Battery { percent, charging });
        assert_eq!(super::parse_battery(&text("Battery Power", "85%; discharging; 4:32 remaining")), parsed(85, false));
        assert_eq!(super::parse_battery(&text("AC Power", "100%; charged; 0:00 remaining")), parsed(100, true));
        // Mac de bureau.
        assert_eq!(super::parse_battery("Now drawing from 'AC Power'\n"), None);
    }

    #[test]
    fn low_memory_follows_chrome_thresholds() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert!(low_memory(16 * GB, GB / 2));
        assert!(!low_memory(16 * GB, 2 * GB));
        // Petite machine : seuil plus bas.
        assert!(!low_memory(2 * GB, 700 * 1024 * 1024));
        assert!(low_memory(2 * GB, 400 * 1024 * 1024));
        // Mesure impossible : pas de pression.
        assert!(!low_memory(0, 0));
    }

    #[test]
    fn registry_values_are_parsed() {
        assert_eq!(parse_gpu_preference("GpuPreference=1;"), GpuPreference::PowerSaving);
        assert_eq!(parse_gpu_preference("SwapEffectUpgradeEnable=1;GpuPreference=2;"), GpuPreference::HighPerformance);
        assert_eq!(parse_gpu_preference("GpuPreference=0;"), GpuPreference::Auto);
        assert_eq!(parse_gpu_preference(""), GpuPreference::Auto);
    }
}
