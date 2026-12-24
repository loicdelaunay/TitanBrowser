//! Optimisation réseau : les images, et les pages des sites sans cookie, sont
//! demandées au serveur de synchronisation, qui les réduit.
//!
//! La requête est mise en attente (`GetDeferral`) : WebView2 continue, et la
//! réponse arrive par la boucle du moteur. Sans réponse posée, il charge la
//! ressource en direct, comme si rien ne s'était passé.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use titanfox_optimize::{Config, Kind, Optimizer, Reply, Request, Trouble};

use super::*;

const REPORT_EVERY: Duration = Duration::from_secs(2);

type Waiting = (ICoreWebView2WebResourceRequestedEventArgs, ICoreWebView2Deferral);

pub(super) struct Optimizing {
    optimizer: Arc<Optimizer>,
    waiting: RefCell<HashMap<u64, Waiting>>,
    next_ticket: Cell<u64>,
    reported: Cell<Option<Instant>>,
    trouble: Cell<Option<Trouble>>,
}

impl Optimizing {
    pub(super) fn new(profile_dir: &Path) -> Self {
        Self {
            optimizer: Optimizer::new(Some(profile_dir.join("optimisation"))),
            waiting: RefCell::default(),
            next_ticket: Cell::new(1),
            reported: Cell::new(None),
            trouble: Cell::new(None),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.optimizer.enabled()
    }

    pub(super) fn clear_cache(&self) {
        self.optimizer.clear_cache();
    }
}

/// Soumet (ou non) les images d'une page à `Shared::on_request`. Avec le
/// bloqueur intégré au moteur, seules les pages y passent d'ordinaire.
pub(super) fn watch_images(core: &ICoreWebView2, watch: bool) {
    if watch {
        let mode = std::env::var("SONDE_MODE").unwrap_or_default();
        let filter = HSTRING::from("*");
        // SAFETY: WebView vivante.
        let _ = unsafe {
            match mode.as_str() {
                "sources" => core.cast::<ICoreWebView2_22>().and_then(|core| {
                    core.AddWebResourceRequestedFilterWithRequestSourceKinds(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)
                }),
                "ancien" => core.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE),
                _ => native_blocker::add_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE),
            }
        };
    } else {
        native_blocker::remove_request_filter(core, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE);
    }
}

impl Shared {
    /// Ressource que le serveur pourrait réduire.
    pub(super) fn optimizes(&self, url: &str, method: &str, context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT, main_frame: bool) -> Option<Kind> {
        if !self.optimizing.enabled() || !method.eq_ignore_ascii_case("GET") {
            return None;
        }
        let kind = match context {
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Kind::Image,
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT if main_frame => Kind::Document,
            _ => return None,
        };
        self.optimizing.optimizer.wants(url, kind).then_some(kind)
    }

    /// Met la requête en attente et la demande au serveur.
    pub(super) fn optimize(&self, kind: Kind, url: &str, core: &ICoreWebView2, args: &ICoreWebView2WebResourceRequestedEventArgs) {
        // SAFETY: objets COM valides pendant le rappel ; les textes reçus sont
        // libérés par `take_pwstr`.
        let header = |name: &str| unsafe {
            let headers = args.Request().ok()?.Headers().ok()?;
            let mut value = PWSTR::null();
            headers.GetHeader(&HSTRING::from(name), &mut value).ok()?;
            Some(take_pwstr(value)).filter(|value| !value.is_empty())
        };
        // Morceau d'un fichier, ou rechargement forcé (Ctrl+F5) : en direct.
        eprintln!("SONDE demande {url} range={:?} cache={:?} origin={:?}", header("Range"), header("Cache-Control"), header("Origin"));
        if header("Range").is_some() || header("Cache-Control").is_some_and(|control| control.contains("no-cache")) {
            return;
        }
        let request = Request {
            url: url.to_owned(),
            user_agent: header("User-Agent").unwrap_or_default(),
            accept_language: header("Accept-Language").unwrap_or_default(),
            referer: header("Referer"),
            origin: header("Origin"),
        };
        // SAFETY: idem ; le report est toujours terminé par `on_optimized`.
        let Ok(deferral) = (unsafe { args.GetDeferral() }) else { return };
        let ticket = self.optimizing.next_ticket.replace(self.optimizing.next_ticket.get() + 1);
        self.optimizing.waiting.borrow_mut().insert(ticket, (args.clone(), deferral));
        let proxy = self.proxy.clone();
        let answer = move |reply| drop(proxy.send_event(UserEvent::Optimized { ticket, reply }));
        let optimizer = self.optimizing.optimizer.clone();
        if kind == Kind::Image {
            optimizer.submit(kind, request, answer);
            return;
        }
        // Page : jamais par le serveur si le site a déjà un cookie. Elle peut
        // dépendre d'un compte, que le serveur n'a pas à connaître.
        let pending = Cell::new(Some((request, answer.clone())));
        let asked = read_cookies(core, url, move |cookies| {
            let Some((request, answer)) = pending.take() else { return };
            if cookies.is_ok_and(|cookies| cookies.is_empty()) {
                optimizer.submit(Kind::Document, request, answer);
            } else {
                answer(None);
            }
        });
        if asked.is_err() {
            answer(None);
        }
    }

    /// Réponse du serveur : posée sur la requête, qui reprend son cours.
    pub(super) fn on_optimized(&self, ticket: u64, reply: Option<Reply>) {
        let Some((args, deferral)) = self.optimizing.waiting.borrow_mut().remove(&ticket) else { return };
        // Page redirigée : WebView2 suit lui-même, en direct.
        if let Some(reply) = reply.filter(|reply| reply.location.is_none())
            && let Some(environment) = self.environment.borrow().as_ref()
        {
            let headers: String = reply.headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
            // SAFETY: objets COM gardés vivants par l'attente, sur leur fil ; le
            // flux copie le contenu. L'onglet a pu se fermer : échec sans effet.
            unsafe {
                let stream = SHCreateMemStream(Some(&reply.body));
                if let Ok(response) = environment.CreateWebResourceResponse(
                    stream.as_ref(),
                    200,
                    &HSTRING::from("OK"),
                    &HSTRING::from(headers.trim_end()),
                ) {
                    let _ = args.SetResponse(&response);
                }
            }
        }
        // SAFETY: idem.
        let _ = unsafe { deferral.Complete() };
        self.report_optimized(false);
    }

    /// Économies et état, au plus toutes les deux secondes pendant un chargement.
    fn report_optimized(&self, force: bool) {
        let optimizing = &self.optimizing;
        let trouble = optimizing.optimizer.trouble();
        let quiet = optimizing.waiting.borrow().is_empty();
        let due = optimizing.reported.get().is_none_or(|last| last.elapsed() >= REPORT_EVERY);
        if !(force || quiet || due || trouble != optimizing.trouble.get()) {
            return;
        }
        let savings = optimizing.optimizer.take_savings();
        if !force && savings.original == 0 && trouble == optimizing.trouble.get() {
            return;
        }
        optimizing.reported.set(Some(Instant::now()));
        optimizing.trouble.set(trouble);
        self.send(&EngineMsg::OptimizeReport {
            original: savings.original,
            received: savings.received,
            trouble: trouble.map(|trouble| trouble.name().to_owned()),
        });
    }
}

impl Engine {
    pub(super) fn set_optimize(&mut self, config: Option<titanfox_ipc::OptimizeConfig>) {
        let was = self.shared.optimizing.enabled();
        let enabled = config.is_some();
        self.shared.optimizing.optimizer.configure(config.map(|config| Config {
            server: config.server,
            token: config.token,
            quality: config.quality,
            max_width: config.max_width,
            documents: config.documents,
        }));
        if was != enabled {
            for tab in self.tabs.values() {
                watch_images(&tab.core, enabled);
            }
        }
        self.shared.report_optimized(true);
    }
}
