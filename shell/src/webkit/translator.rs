//! Page invisible du traducteur (WebKit) : le moteur de traduction y tourne
//! dans un worker, hors des pages (leurs politiques de sécurité l'y
//! interdiraient). Ses fichiers viennent du programme et du profil par un
//! protocole de l'application ; elle ne fait aucune requête au réseau.

use std::path::PathBuf;

use titanfox_ipc::EngineMsg;
use titanfox_translate::{SCHEME, serve};
use wry::http::{Request, Response, StatusCode, header};
use wry::{BackgroundThrottlingPolicy, WebViewBuilder};

use super::State;

impl State {
    /// Ouvre la page du traducteur, ou la ferme et rend sa mémoire.
    pub(super) fn set_translator(&mut self, dir: Option<String>) {
        self.translator = None;
        let Some(dir) = dir.map(PathBuf::from) else { return };
        let emit = self.shared.emit.clone();
        let built = WebViewBuilder::new()
            .with_custom_protocol(SCHEME.into(), move |_, request: Request<Vec<u8>>| match serve(&dir, request.uri().path()) {
                Some(file) => Response::builder().header(header::CONTENT_TYPE, file.content_type).body(file.bytes).unwrap_or_default(),
                None => {
                    let mut missing = Response::default();
                    *missing.status_mut() = StatusCode::NOT_FOUND;
                    missing
                },
            })
            .with_url(format!("{SCHEME}://localhost/"))
            .with_visible(false)
            .with_focused(false)
            // Rien à garder d'une visite à l'autre : aucune donnée de site.
            .with_incognito(true)
            // Jamais visible : sans cela, macOS finirait par l'endormir.
            .with_background_throttling(BackgroundThrottlingPolicy::Disabled)
            .with_ipc_handler(move |request| emit(EngineMsg::TranslatorReply { body: request.body().clone() }))
            .build_as_child(&self.parent);
        match built {
            Ok(view) => self.translator = Some(view),
            Err(error) => {
                log::warn!("page du traducteur : {error}");
                let body = serde_json::json!({ "erreur": error.to_string() }).to_string();
                self.emit(EngineMsg::TranslatorReply { body });
            },
        }
    }

    /// `job` : JSON écrit par le shell.
    pub(super) fn translator_job(&self, job: &str) {
        if let Some(view) = &self.translator {
            let _ = view.evaluate_script(&format!("tfTravail({job})"));
        }
    }
}
