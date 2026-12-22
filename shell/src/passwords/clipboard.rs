//! Copie d'un mot de passe : hors de l'historique du presse-papiers et de sa
//! synchronisation, et effacée au bout de 30 secondes si rien d'autre n'a été
//! copié entre-temps.

use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;

use super::Secret;

/// Durée de vie d'un mot de passe dans le presse-papiers.
pub const LIFE: Duration = Duration::from_secs(30);

/// Numéro d'état du presse-papiers après la dernière copie d'ici.
static COPIED: Mutex<Option<i64>> = Mutex::new(None);

fn copied() -> std::sync::MutexGuard<'static, Option<i64>> {
    COPIED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Copie `secret` ; renvoie le numéro à donner à [`clear`].
pub fn copy(secret: &Secret) -> Result<i64> {
    let serial = system::copy(secret.expose())?;
    *copied() = Some(serial);
    Ok(serial)
}

/// Efface le presse-papiers s'il contient encore la copie `serial`.
pub fn clear(serial: i64) {
    let mut copied = copied();
    if *copied == Some(serial) {
        *copied = None;
        system::clear(serial);
    }
}

/// TitanFox se ferme : ce qu'il a copié n'attend pas la fin du délai.
pub fn clear_now() {
    if let Some(serial) = copied().take() {
        system::clear(serial);
    }
}

#[cfg(windows)]
mod system {
    use anyhow::{Context, Result};
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::core::{PCWSTR, w};
    use zeroize::Zeroizing;

    const CF_UNICODETEXT: u32 = 13;
    /// Formats qui tiennent la copie à l'écart de l'historique (Windows+V), de
    /// sa synchronisation et des gestionnaires de presse-papiers.
    const PRIVATE: [PCWSTR; 3] = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];

    /// Presse-papiers ouvert, refermé dans tous les cas.
    struct Open;

    impl Open {
        fn new() -> Result<Self> {
            // Un autre programme peut le tenir un instant.
            for attempt in 0.. {
                // SAFETY: appel sans pointeur ; refermé par `Drop`.
                match unsafe { OpenClipboard(None) } {
                    Ok(()) => break,
                    Err(error) if attempt >= 10 => return Err(error).context("presse-papiers occupé"),
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
            Ok(Self)
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: ouvert par ce thread dans `new`.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// Met `data` au presse-papiers, déjà ouvert.
    fn set(format: u32, data: &[u16]) -> Result<()> {
        // SAFETY: le bloc est alloué à la bonne taille, rempli pendant qu'il
        // est verrouillé, puis appartient au presse-papiers s'il l'accepte.
        unsafe {
            let block: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, size_of_val(data))?;
            let place = GlobalLock(block).cast::<u16>();
            if place.is_null() {
                let _ = GlobalFree(Some(block));
                anyhow::bail!("mémoire du presse-papiers indisponible");
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), place, data.len());
            let _ = GlobalUnlock(block);
            if let Err(error) = SetClipboardData(format, Some(HANDLE(block.0))) {
                let _ = GlobalFree(Some(block));
                return Err(error).context("copie refusée par Windows");
            }
        }
        Ok(())
    }

    fn serial() -> i64 {
        // SAFETY: appel sans paramètre.
        i64::from(unsafe { GetClipboardSequenceNumber() })
    }

    pub fn copy(text: &str) -> Result<i64> {
        let mut wide = Zeroizing::new(Vec::with_capacity(text.len() + 1));
        wide.extend(text.encode_utf16());
        wide.push(0);
        {
            let _open = Open::new()?;
            // SAFETY: presse-papiers ouvert par ce thread.
            unsafe { EmptyClipboard()? };
            // D'abord les marques : si l'une manque, rien n'est copié.
            for name in PRIVATE {
                // SAFETY: chaîne constante terminée par zéro.
                let format = unsafe { RegisterClipboardFormatW(name) };
                anyhow::ensure!(format != 0, "format du presse-papiers refusé");
                set(format, &[0, 0])?;
            }
            set(CF_UNICODETEXT, &wide)?;
        }
        Ok(serial())
    }

    pub fn clear(copied: i64) {
        if serial() != copied {
            return;
        }
        if let Ok(_open) = Open::new() {
            // SAFETY: presse-papiers ouvert par ce thread.
            let _ = unsafe { EmptyClipboard() };
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use anyhow::Result;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::msg_send;
    use objc2_foundation::{NSString, ns_string};

    fn pasteboard() -> Result<Retained<AnyObject>> {
        let class = AnyClass::get(c"NSPasteboard").ok_or_else(|| anyhow::anyhow!("presse-papiers indisponible"))?;
        // SAFETY: méthode de classe d'AppKit, sans argument.
        let board: Option<Retained<AnyObject>> = unsafe { msg_send![class, generalPasteboard] };
        board.ok_or_else(|| anyhow::anyhow!("presse-papiers indisponible"))
    }

    fn serial(board: &AnyObject) -> i64 {
        // SAFETY: propriété entière de NSPasteboard.
        let count: isize = unsafe { msg_send![board, changeCount] };
        count as i64
    }

    pub fn copy(text: &str) -> Result<i64> {
        let board = pasteboard()?;
        let text = NSString::from_str(text);
        // SAFETY: méthodes de NSPasteboard ; « public.utf8-plain-text » est la
        // valeur de `NSPasteboardTypeString`, « org.nspasteboard.ConcealedType »
        // la marque que respectent les gestionnaires de presse-papiers.
        unsafe {
            let _: isize = msg_send![&*board, clearContents];
            let _: Bool = msg_send![&*board, setString: ns_string!(""), forType: ns_string!("org.nspasteboard.ConcealedType")];
            let done: Bool = msg_send![&*board, setString: &*text, forType: ns_string!("public.utf8-plain-text")];
            anyhow::ensure!(done.as_bool(), "copie refusée par macOS");
        }
        Ok(serial(&board))
    }

    pub fn clear(copied: i64) {
        if let Ok(board) = pasteboard()
            && serial(&board) == copied
        {
            // SAFETY: méthode de NSPasteboard, sans argument.
            let _: isize = unsafe { msg_send![&*board, clearContents] };
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    pub fn copy(_text: &str) -> anyhow::Result<i64> {
        anyhow::bail!("le presse-papiers protégé n'existe que sous Windows et macOS")
    }

    pub fn clear(_copied: i64) {}
}
