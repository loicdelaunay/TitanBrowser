//! Page invisible du traducteur (WebView2) : le moteur de traduction y tourne
//! dans un worker, hors des pages (leurs politiques de sécurité l'y
//! interdiraient). Ses fichiers viennent du programme et du profil par un
//! protocole de l'application ; elle ne fait aucune requête au réseau.

use std::path::PathBuf;

use titanfox_ipc::EngineMsg;
use titanfox_translate::{SCHEME, serve};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::http::{Request, Response, StatusCode, header};
use wry::{WebContext, WebViewBuilder, WebViewBuilderExtWindows};

use super::{Engine, browser_args};

impl Engine {
    /// Ouvre la page du traducteur, ou la ferme et rend sa mémoire.
    pub(super) fn set_translator(&mut self, dir: Option<String>) {
        self.translator = None;
        let Some(dir) = dir.map(PathBuf::from) else { return };
        if self.context.is_none() {
            self.context = Some(WebContext::new(Some(self.config.profile_dir.join(self.webview_folder()))));
        }
        // Mêmes options que les pages : WebView2 en refuse d'autres sur le même dossier.
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        let incognito = self.shared.incognito;
        let shared = self.shared.clone();
        let Some(context) = self.context.as_mut() else { return };
        let built = WebViewBuilder::new_with_web_context(context)
            .with_custom_protocol(SCHEME.into(), move |_, request: Request<Vec<u8>>| match serve(&dir, request.uri().path()) {
                Some(file) => Response::builder().header(header::CONTENT_TYPE, file.content_type).body(file.bytes).unwrap_or_default(),
                None => {
                    let mut missing = Response::default();
                    *missing.status_mut() = StatusCode::NOT_FOUND;
                    missing
                },
            })
            .with_url(format!("{SCHEME}://localhost/"))
            .with_bounds(wry::Rect { position: PhysicalPosition::new(0, 0).into(), size: PhysicalSize::new(1, 1).into() })
            .with_visible(false)
            .with_focused(false)
            .with_incognito(incognito)
            .with_browser_extensions_enabled(!incognito)
            .with_additional_browser_args(args)
            .with_ipc_handler(move |request| shared.send(&EngineMsg::TranslatorReply { body: request.body().clone() }))
            .build_as_child(&*self.window);
        match built {
            Ok(view) => self.translator = Some(view),
            Err(error) => {
                eprintln!("titanfox-webview : page du traducteur : {error}");
                let body = serde_json::json!({ "erreur": error.to_string() }).to_string();
                self.shared.send(&EngineMsg::TranslatorReply { body });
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
