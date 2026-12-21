//! Installation forcée d'une mise à jour préparée, avec les droits
//! d'administrateur (Windows).
//!
//! TitanFox se relance lui-même avec ces droits (`--forcer-mise-a-jour=<pid>`,
//! après l'accord demandé par Windows), puis s'arrête. Cette instance :
//! 1. attend la fin de celle qui l'a lancée ;
//! 2. arrête les processus de TitanFox restés en route depuis ce dossier
//!    (un ancien moteur garde ses fichiers ouverts) ;
//! 3. met les fichiers en place ;
//! 4. relance TitanFox par l'explorateur, donc sans les droits
//!    d'administrateur : un navigateur ne doit pas les avoir.
//!
//! Elle n'accepte aucun chemin : seulement la version préparée dans le
//! dossier de données de sa propre installation.

const FLAG: &str = "--forcer-mise-a-jour=";

/// Le bouton « Forcer » a-t-il un sens ici ?
pub const AVAILABLE: bool = cfg!(windows);

/// Processus à attendre, si ce lancement est une installation forcée.
pub fn requested(args: impl IntoIterator<Item = String>) -> Option<u32> {
    args.into_iter().find_map(|arg| arg.strip_prefix(FLAG)?.parse().ok())
}

#[cfg(windows)]
pub use imp::{run, start};

#[cfg(not(windows))]
pub fn start() -> anyhow::Result<()> {
    anyhow::bail!("seulement sous Windows")
}

#[cfg(not(windows))]
pub fn run(_: u32) {}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use anyhow::{Context as _, Result, bail};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL};
    use windows::core::{HSTRING, PWSTR, w};

    use super::FLAG;
    use crate::profile::{self, Profile};
    use crate::update::{self, Version};

    /// Délai laissé à l'instance appelante pour enregistrer et s'arrêter.
    const PARENT_TIMEOUT_MS: u32 = 30_000;

    /// Demande les droits à Windows et lance l'installation. En cas de
    /// succès, l'appelant doit s'arrêter.
    pub fn start() -> Result<()> {
        let exe = std::env::current_exe()?;
        let parameters = HSTRING::from(format!("{FLAG}{}", std::process::id()));
        // SAFETY: chaînes valides le temps de l'appel.
        let result = unsafe { ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), &parameters, None, SW_SHOWNORMAL) };
        match result.0 as isize {
            33.. => Ok(()),
            // SE_ERR_ACCESSDENIED : fenêtre de Windows refusée ou fermée.
            5 => bail!("les droits d'administrateur ont été refusés"),
            code => bail!("Windows n'a pas pu demander les droits d'administrateur (code {code})"),
        }
    }

    /// Instance lancée avec les droits : installe, puis relance TitanFox.
    pub fn run(parent: u32) {
        let Some(dir) = profile::exe_dir() else { return };
        if let Err(error) = install(parent, &dir) {
            let text = HSTRING::from(format!("La mise à jour de TitanFox n'a pas pu être installée.\n\n{error:#}"));
            // SAFETY: chaînes valides le temps de l'appel.
            unsafe { MessageBoxW(None, &text, w!("TitanFox"), MB_OK | MB_ICONERROR) };
        }
        // Avec ou sans la nouvelle version, l'utilisateur retrouve son navigateur.
        let _ = std::process::Command::new("explorer.exe").arg(update::shell_path(&dir)).spawn();
    }

    fn install(parent: u32, dir: &Path) -> Result<()> {
        wait(parent);
        stop_leftovers(dir);
        let staging = Profile::portable(dir).data_dir.join(update::STAGING_DIR);
        update::apply_staged(&staging, dir, &Version::current())?.context("aucune mise à jour préparée").map(|_| ())
    }

    fn wait(pid: u32) {
        // SAFETY: descripteur valide jusqu'à sa fermeture.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, PARENT_TIMEOUT_MS);
                let _ = CloseHandle(process);
            }
        }
    }

    /// Arrête les processus dont l'exécutable (`titanfox*`) est dans `dir`,
    /// sauf celui-ci.
    fn stop_leftovers(dir: &Path) {
        for pid in processes() {
            if pid == std::process::id() {
                continue;
            }
            // SAFETY: descripteur valide jusqu'à sa fermeture.
            unsafe {
                let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
                let Ok(process) = OpenProcess(access, false, pid) else { continue };
                if image(process).is_some_and(|path| is_ours(Path::new(&path), dir)) {
                    let _ = TerminateProcess(process, 0);
                    WaitForSingleObject(process, 5_000);
                }
                let _ = CloseHandle(process);
            }
        }
    }

    pub(super) fn is_ours(image: &Path, dir: &Path) -> bool {
        let same_dir = image.parent().is_some_and(|parent| {
            parent.as_os_str().to_string_lossy().eq_ignore_ascii_case(&dir.as_os_str().to_string_lossy())
        });
        same_dir && image.file_name().is_some_and(|name| name.to_string_lossy().to_ascii_lowercase().starts_with("titanfox"))
    }

    fn image(process: HANDLE) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        // SAFETY: tampon de la longueur annoncée.
        unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length) }.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }

    fn processes() -> Vec<u32> {
        let mut found = Vec::new();
        // SAFETY: structure initialisée avec sa taille, instantané fermé à la fin.
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                found.push(entry.th32ProcessID);
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_forced_launch_is_recognised() {
        assert_eq!(requested(["--forcer-mise-a-jour=4242".to_owned()]), Some(4242));
        assert_eq!(requested(["https://exemple.fr".to_owned(), "--background".to_owned()]), None);
        assert_eq!(requested(["--forcer-mise-a-jour=x".to_owned()]), None);
    }

    #[cfg(windows)]
    #[test]
    fn only_titanfox_processes_of_this_folder_are_stopped() {
        use std::path::Path;
        let dir = Path::new(r"E:\Projects\TitanFox");
        assert!(imp::is_ours(Path::new(r"e:\projects\titanfox\titanfox-webview.exe.old"), dir));
        assert!(!imp::is_ours(Path::new(r"E:\Projects\TitanFox\autre.exe"), dir));
        assert!(!imp::is_ours(Path::new(r"E:\Autre\titanfox.exe"), dir));
    }
}
