//! Même magasin de site que les onglets, sans onglet, historique du shell,
//! raccourcis, téléchargements, nouvelles fenêtres ou API d'onglet.
#[cfg(target_os = "macos")]
use super::State as Host;
#[cfg(windows)]
use super::{Engine as Host, browser_args};
use titanfox_ipc::EngineMsg;
#[cfg(target_os = "macos")]
use wry::{BackgroundThrottlingPolicy, WebViewBuilderExtDarwin};
use wry::{NewWindowResponse, WebViewBuilder};
#[cfg(windows)]
use wry::{WebContext, WebViewBuilderExtWindows};

impl Host {
    pub(super) fn set_workers(&mut self, jobs: Vec<(String, String, String)>) {
        self.workers.retain(|key, _| jobs.iter().any(|(id, _, _)| id == key));
        for (id, url, script) in jobs {
            if self.workers.contains_key(&id) {
                continue;
            }
            let Ok(site) = url::Url::parse(&url) else { continue };
            if site.scheme() != "https" {
                continue;
            }
            #[cfg(windows)]
            let (builder, parent, emit) = {
                if self.shared.incognito {
                    return;
                }
                let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
                let shared = self.shared.clone();
                if self.context.is_none() {
                    self.context = Some(WebContext::new(Some(self.config.profile_dir.join(self.webview_folder()))));
                }
                (
                    WebViewBuilder::new_with_web_context(self.context.as_mut().unwrap())
                        .with_browser_extensions_enabled(true)
                        .with_additional_browser_args(args),
                    &*self.window,
                    move |msg: EngineMsg| {
                        shared.send(&msg);
                    },
                )
            };
            #[cfg(target_os = "macos")]
            let (builder, parent, emit) = {
                if self.private {
                    return;
                }
                let mut builder = WebViewBuilder::new().with_background_throttling(BackgroundThrottlingPolicy::Disabled);
                if let Some(store) = crate::profiles::store_identifier(crate::profiles::current_id()) {
                    builder = builder.with_data_store_identifier(store);
                }
                (builder, &self.parent, self.shared.emit.clone())
            };
            let worker = id.clone();
            let prefix = format!("{id}:");
            let origin = site.origin();
            let result = builder
                .with_visible(false)
                .with_focused(false)
                .with_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(0, 0).into(),
                    size: wry::dpi::PhysicalSize::new(1200, 800).into(),
                })
                .with_navigation_handler(move |address| url::Url::parse(&address).is_ok_and(|u| u.origin() == origin))
                .with_download_started_handler(|_, _| false)
                .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
                .with_ipc_handler(move |request| {
                    let Some(body) = request.body().strip_prefix(&prefix) else { return };
                    if body.len() <= 16384 {
                        emit(EngineMsg::AddonCard { worker: worker.clone(), body: body.to_owned() });
                    }
                })
                .with_initialization_script(script)
                .with_url(url)
                .build_as_child(parent);
            match result {
                Ok(view) => {
                    self.workers.insert(id, view);
                }
                Err(error) => log::warn!("Vue de fond indisponible : {error}"),
            }
        }
    }
}
