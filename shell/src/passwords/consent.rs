//! Confirmation du système avant de montrer, copier ou exporter un mot de
//! passe : Windows Hello (code PIN, empreinte, visage) ou Touch ID / mot de
//! passe du Mac.
//!
//! C'est une barrière contre quelqu'un devant un ordinateur laissé ouvert,
//! pas contre un programme lancé par l'utilisateur. Sans Windows Hello
//! configuré, rien n'est demandé : l'interface le dit.

/// Réponse du système.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Consent {
    Confirmed,
    Refused,
    /// Le système n'a rien pour confirmer l'identité.
    Unavailable,
}

/// Le système peut-il confirmer l'identité ? Bloquant (un instant).
pub fn is_available() -> bool {
    system::is_available()
}

/// Demande la confirmation ; bloquant, à appeler hors du fil de l'interface.
/// `window` : fenêtre de TitanFox, devant laquelle Windows pose sa question.
pub fn ask(window: Option<isize>, reason: &str) -> Consent {
    system::ask(window, reason)
}

#[cfg(windows)]
mod system {
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows::core::{HSTRING, factory};
    use windows_future::IAsyncOperation;

    use super::Consent;

    pub fn is_available() -> bool {
        let available = UserConsentVerifier::CheckAvailabilityAsync().and_then(|check| check.join());
        matches!(available, Ok(UserConsentVerifierAvailability::Available | UserConsentVerifierAvailability::DeviceBusy))
    }

    pub fn ask(window: Option<isize>, reason: &str) -> Consent {
        if !is_available() {
            return Consent::Unavailable;
        }
        match verify(window, reason) {
            Ok(UserConsentVerificationResult::Verified) => Consent::Confirmed,
            Ok(_) => Consent::Refused,
            Err(error) => {
                log::warn!("Windows Hello n'a pas répondu : {error}");
                Consent::Refused
            },
        }
    }

    fn verify(window: Option<isize>, reason: &str) -> windows::core::Result<UserConsentVerificationResult> {
        let reason = HSTRING::from(reason);
        let Some(window) = window else {
            return UserConsentVerifier::RequestVerificationAsync(&reason)?.join();
        };
        let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
        // SAFETY: interface COM vivante ; la fenêtre est celle de TitanFox, et
        // une fenêtre disparue ne donne qu'une erreur.
        let answer: IAsyncOperation<UserConsentVerificationResult> =
            unsafe { interop.RequestVerificationForWindowAsync(HWND(window as *mut _), &reason)? };
        answer.join()
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::sync::mpsc;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, rc::Allocated};
    use objc2_foundation::{NSError, NSString};

    use super::Consent;

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}

    /// `LAPolicyDeviceOwnerAuthentication` : Touch ID, sinon le mot de passe
    /// de la session.
    const DEVICE_OWNER: isize = 2;

    /// Contexte de confirmation, si ce Mac peut en demander une.
    fn context() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"LAContext")?;
        // SAFETY: signatures de `LAContext` (LocalAuthentication).
        unsafe {
            let context: Allocated<AnyObject> = msg_send![class, alloc];
            let context: Option<Retained<AnyObject>> = msg_send![context, init];
            let context = context?;
            let possible: Bool = msg_send![&*context, canEvaluatePolicy: DEVICE_OWNER, error: std::ptr::null_mut::<*mut NSError>()];
            possible.as_bool().then_some(context)
        }
    }

    pub fn is_available() -> bool {
        context().is_some()
    }

    pub fn ask(_window: Option<isize>, reason: &str) -> Consent {
        let Some(context) = context() else { return Consent::Unavailable };
        // SAFETY: signature de `LAContext` ; le bloc est retenu par le système
        // jusqu'à sa réponse, qui n'arrive qu'une fois.
        unsafe {
            let (sender, receiver) = mpsc::channel();
            let reply = RcBlock::new(move |success: Bool, _error: *mut NSError| {
                let _ = sender.send(success.as_bool());
            });
            let reason = NSString::from_str(reason);
            let () = msg_send![&*context, evaluatePolicy: DEVICE_OWNER, localizedReason: &*reason, reply: &*reply];
            match receiver.recv() {
                Ok(true) => Consent::Confirmed,
                _ => Consent::Refused,
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::Consent;

    pub fn is_available() -> bool {
        false
    }

    pub fn ask(_window: Option<isize>, _reason: &str) -> Consent {
        Consent::Unavailable
    }
}
