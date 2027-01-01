//! Téléchargements demandés par une page.
//!
//! WebView2 attend (`GetDeferral`) que l'interface choisisse : son
//! gestionnaire (segments, reprise), qui redemande l'adresse avec les cookies
//! de la page, ou un téléchargement classique, que WebView2 écrit lui-même à
//! l'endroit indiqué.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use webview2_com::{BytesReceivedChangedEventHandler, StateChangedEventHandler};

use super::*;

const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Formulaires envoyés dont on se souvient.
const POSTED: usize = 16;

struct Waiting {
    args: ICoreWebView2DownloadStartingEventArgs,
    deferral: ICoreWebView2Deferral,
    operation: ICoreWebView2DownloadOperation,
}

#[derive(Default)]
pub(super) struct Downloads {
    next_ticket: Cell<u64>,
    waiting: RefCell<HashMap<u64, Waiting>>,
    running: RefCell<HashMap<u64, ICoreWebView2DownloadOperation>>,
    /// Adresses des derniers formulaires envoyés : les redemander sans leur
    /// contenu ne donnerait pas le même fichier.
    posted: RefCell<VecDeque<String>>,
}

impl Downloads {
    /// Une page (ou un cadre) va s'ouvrir : note l'envoi d'un formulaire,
    /// reconnu au type de son contenu.
    pub(super) fn navigation(&self, args: &ICoreWebView2NavigationStartingEventArgs) {
        // SAFETY: arguments passés par WebView2, vivants pendant le rappel.
        let posted = unsafe {
            let mut has_body = Default::default();
            args.RequestHeaders().and_then(|headers| headers.Contains(&HSTRING::from("Content-Type"), &mut has_body)).is_ok()
                && has_body.as_bool()
        };
        let mut uri = PWSTR::null();
        // SAFETY: idem.
        if !posted || unsafe { args.Uri(&mut uri) }.is_err() {
            return;
        }
        let mut last = self.posted.borrow_mut();
        last.push_back(take_pwstr(uri));
        if last.len() > POSTED {
            last.pop_front();
        }
    }

    /// Seul le moteur peut-il obtenir ce fichier ?
    fn engine_only(&self, url: &str) -> bool {
        !is_web(url) || self.posted.borrow().iter().any(|posted| posted == url)
    }
}

fn is_web(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// Taille annoncée ; `None` : inconnue.
fn total(operation: &ICoreWebView2DownloadOperation) -> Option<u64> {
    let mut total = 0i64;
    // SAFETY: opération vivante.
    let _ = unsafe { operation.TotalBytesToReceive(&mut total) };
    u64::try_from(total).ok().filter(|total| *total > 0)
}

fn received(operation: &ICoreWebView2DownloadOperation) -> u64 {
    let mut received = 0i64;
    // SAFETY: opération vivante.
    let _ = unsafe { operation.BytesReceived(&mut received) };
    u64::try_from(received).unwrap_or(0)
}

/// Pourquoi WebView2 a interrompu un téléchargement.
fn interruption(operation: &ICoreWebView2DownloadOperation) -> String {
    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
    // SAFETY: opération vivante.
    let _ = unsafe { operation.InterruptReason(&mut reason) };
    match reason {
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE => "Le disque est plein.".into(),
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED => "Écriture refusée dans ce dossier.".into(),
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_BLOCKED_BY_POLICY => "Windows a bloqué ce fichier, jugé dangereux.".into(),
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN => {
            "Téléchargement interrompu.".into()
        },
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED => "La connexion a été coupée.".into(),
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNAUTHORIZED | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FORBIDDEN => {
            "Le site a refusé ce fichier.".into()
        },
        other => format!("Le site ou la connexion a interrompu le téléchargement (code {}).", other.0),
    }
}

impl Shared {
    /// La page de l'onglet `id` télécharge un fichier : demande à l'interface.
    pub(super) fn download_starting(
        self: &Rc<Self>,
        id: TabId,
        core: &ICoreWebView2,
        args: &ICoreWebView2DownloadStartingEventArgs,
    ) -> windows::core::Result<()> {
        // SAFETY: objets passés par WebView2, sur le fil de la boucle.
        let (operation, url, path, referrer, user_agent, deferral) = unsafe {
            let operation = args.DownloadOperation()?;
            let (mut uri, mut path) = (PWSTR::null(), PWSTR::null());
            operation.Uri(&mut uri)?;
            args.ResultFilePath(&mut path)?;
            // TitanFox affiche ses propres téléchargements.
            args.SetHandled(true)?;
            let user_agent = core.Settings().ok().and_then(|settings| {
                let settings = settings.cast::<ICoreWebView2Settings2>().ok()?;
                let mut agent = PWSTR::null();
                settings.UserAgent(&mut agent).ok()?;
                Some(take_pwstr(agent))
            });
            (operation, take_pwstr(uri), take_pwstr(path), Some(source(core)).filter(|s| !s.is_empty()), user_agent, args.GetDeferral()?)
        };
        let ticket = self.downloads.next_ticket.get() + 1;
        self.downloads.next_ticket.set(ticket);
        let size = total(&operation);
        let engine_only = self.downloads.engine_only(&url) || self.logins.is_protected(&url);
        self.downloads.waiting.borrow_mut().insert(ticket, Waiting { args: args.clone(), deferral, operation });
        let filename = Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned());
        let (shared, address) = (self.clone(), url.clone());
        let send = move |cookies: Option<String>| {
            shared.send(&EngineMsg::Download {
                id,
                url: url.clone(),
                referrer: referrer.clone(),
                cookies,
                user_agent: user_agent.clone(),
                filename: filename.clone(),
                size,
                ticket: Some(ticket),
                engine_only,
            });
        };
        if engine_only {
            send(None);
            return Ok(());
        }
        // Les cookies de la page, pour les fichiers réservés aux connectés.
        let send_with = send.clone();
        // SAFETY: appels COM sur une WebView vivante.
        let asked = unsafe {
            core.cast::<ICoreWebView2_2>().and_then(|core| core.CookieManager()).and_then(|manager| {
                manager.GetCookies(
                    &HSTRING::from(address.as_str()),
                    &GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                        send_with(result.ok().and(list).map(|list| cookie_header(&list)).filter(|cookies| !cookies.is_empty()));
                        Ok(())
                    })),
                )
            })
        };
        if asked.is_err() {
            send(None);
        }
        Ok(())
    }

    /// Réponse de l'interface : WebView2 écrit le fichier dans `path`, ou l'abandonne.
    pub(super) fn save_download(self: &Rc<Self>, ticket: u64, path: Option<String>) {
        let Some(Waiting { args, deferral, operation }) = self.downloads.waiting.borrow_mut().remove(&ticket) else {
            if path.is_some() {
                self.send(&EngineMsg::DownloadEnded { ticket, error: Some("La page a été fermée.".into()) });
            }
            return;
        };
        // SAFETY: arguments gardés vivants par leur report.
        let accepted = unsafe {
            match &path {
                Some(path) => args.SetResultFilePath(&HSTRING::from(path.as_str())).and_then(|()| self.follow(ticket, &operation)),
                None => args.SetCancel(true),
            }
        };
        if let Err(error) = accepted {
            // SAFETY: idem.
            let _ = unsafe { args.SetCancel(true) };
            self.downloads.running.borrow_mut().remove(&ticket);
            self.send(&EngineMsg::DownloadEnded { ticket, error: Some(format!("WebView2 : {error}")) });
        }
        // SAFETY: idem.
        let _ = unsafe { deferral.Complete() };
    }

    fn follow(self: &Rc<Self>, ticket: u64, operation: &ICoreWebView2DownloadOperation) -> windows::core::Result<()> {
        let (shared, last) = (self.clone(), Cell::new(None::<Instant>));
        let mut token = Default::default();
        // SAFETY: appels COM sur une opération vivante, gardée jusqu'à sa fin.
        unsafe {
            operation.add_BytesReceivedChanged(
                &BytesReceivedChangedEventHandler::create(Box::new(move |operation, _| {
                    let Some(operation) = operation else { return Ok(()) };
                    if last.get().is_none_or(|last| last.elapsed() >= PROGRESS_EVERY) {
                        last.set(Some(Instant::now()));
                        shared.send(&EngineMsg::DownloadProgress { ticket, received: received(&operation), total: total(&operation) });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let shared = self.clone();
            operation.add_StateChanged(
                &StateChangedEventHandler::create(Box::new(move |operation, _| {
                    let Some(operation) = operation else { return Ok(()) };
                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                    operation.State(&mut state)?;
                    if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS || shared.downloads.running.borrow_mut().remove(&ticket).is_none() {
                        return Ok(());
                    }
                    let error = (state != COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED).then(|| interruption(&operation));
                    shared.send(&EngineMsg::DownloadEnded { ticket, error });
                    Ok(())
                })),
                &mut token,
            )?;
        }
        self.downloads.running.borrow_mut().insert(ticket, operation.clone());
        Ok(())
    }

    /// Retiré de la liste par l'utilisateur.
    pub(super) fn cancel_download(&self, ticket: u64) {
        let operation = self.downloads.running.borrow_mut().remove(&ticket);
        if let Some(operation) = operation {
            // SAFETY: opération vivante ; WebView2 efface le fichier commencé.
            let _ = unsafe { operation.Cancel() };
        }
    }
}
