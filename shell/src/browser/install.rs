//! Installation d'une application web (PWA) : boîte de dialogue avec aperçu
//! de l'icône, nom modifiable et réglages avancés repliables (GPU).

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{Context, Div, Entity, Image, ImageFormat, Stateful, Subscription, Task, Window, div, img, prelude::*, px, rgb};

use super::{Browser, TabContent};
use super::tools::Pending;
use crate::apps::{self, Candidate};
use crate::assets::Icon;
use crate::platform::GpuPreference;
use crate::store::InstalledApp;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, segmented, text_button};
use titanfox_ipc::ShellMsg;

enum Stage {
    /// Lecture du manifeste et de l'icône.
    Reading,
    Ready(Candidate),
    Done { app: InstalledApp, shortcut: Option<PathBuf> },
}

pub(super) struct InstallDialog {
    stage: Stage,
    name: Entity<TextInput>,
    icon: Option<Arc<Image>>,
    advanced_open: bool,
    gpu: GpuPreference,
    error: Option<String>,
    _task: Option<Task<()>>,
    _subscription: Subscription,
}

impl InstallDialog {
    pub(super) fn fail(&mut self, error: String) {
        self.error = Some(error);
        if matches!(self.stage, Stage::Reading) {
            self._task = None;
        }
    }
}

impl Browser {
    /// Ouvre la boîte de dialogue pour l'onglet actif.
    pub(super) fn start_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.content == TabContent::Web && tab.in_engine) else {
            return;
        };
        let id = tab.id;
        let name = cx.new(|cx| TextInput::new("Nom de l'application", window, cx));
        let subscription = cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
            TextInputEvent::Submit(_) => this.confirm_install(window, cx),
            TextInputEvent::Cancel => this.close_install(window, cx),
            _ => {},
        });
        self.install = Some(InstallDialog {
            stage: Stage::Reading,
            name,
            icon: None,
            advanced_open: false,
            gpu: GpuPreference::Auto,
            error: None,
            _task: None,
            _subscription: subscription,
        });
        self.request(Pending::PageInfo, |request| ShellMsg::EvalJs {
            id,
            request,
            script: apps::PAGE_INFO_SCRIPT.to_owned(),
        });
        // Le moteur est dessiné au-dessus de la fenêtre : on le masque
        // pendant que la boîte de dialogue est ouverte.
        self.sync_content();
        cx.notify();
    }

    pub(super) fn on_page_info(&mut self, result: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.install.as_mut() else { return };
        let info = match result.and_then(|json| apps::parse_page_info(&json).map_err(|e| format!("{e:#}"))) {
            Ok(info) => info,
            Err(error) => {
                dialog.fail(format!("Impossible de lire la page : {error}"));
                cx.notify();
                return;
            },
        };
        let job = cx.background_executor().spawn(async move { apps::prepare(&info) });
        dialog._task = Some(cx.spawn_in(window, async move |this, cx| {
            let candidate = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(dialog) = this.install.as_mut() else { return };
                dialog.icon = candidate.icon_png.clone().map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                let name = candidate.name.clone();
                dialog.name.update(cx, |input, cx| input.set_text(name, cx));
                dialog.stage = Stage::Ready(candidate);
                cx.notify();
            });
        }));
    }

    fn confirm_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.install.as_mut() else { return };
        let Stage::Ready(candidate) = &dialog.stage else { return };
        let name = dialog.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            dialog.error = Some("Donnez un nom à l'application.".into());
            cx.notify();
            return;
        }
        let icon_png = candidate
            .icon_png
            .clone()
            .unwrap_or_else(|| apps::placeholder_icon(candidate.theme_color.unwrap_or(crate::theme::BASELINE_SEED)));
        let mut app = InstalledApp {
            id: 0,
            name,
            start_url: candidate.start_url.clone(),
            icon_png,
            theme_color: candidate.theme_color,
            gpu: dialog.gpu,
            created: super::now(),
        };
        let Some(store) = self.store.as_ref() else {
            dialog.error = Some("Base de données indisponible.".into());
            cx.notify();
            return;
        };
        match store.save_app(&app) {
            Ok(id) => app.id = id,
            Err(error) => {
                dialog.error = Some(format!("Installation impossible : {error:#}"));
                cx.notify();
                return;
            },
        }
        // Sans raccourci, l'application reste ouvrable depuis les réglages.
        let shortcut = match apps::write_shortcut(&self.profile.data_dir, app.id, &app.name, &app.icon_png) {
            Ok(path) => Some(path),
            Err(error) => {
                log::warn!("raccourci non créé : {error:#}");
                dialog.error = Some(format!("Application installée, mais le raccourci n'a pas pu être créé : {error}"));
                None
            },
        };
        dialog.stage = Stage::Done { app, shortcut };
        let _ = window;
        cx.notify();
    }

    fn close_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.install = None;
        self.sync_content();
        self.focus_content(window, cx);
        cx.notify();
    }

    pub(super) fn render_install_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let theme = Theme::get(cx);
        let dialog = self.install.as_ref()?;

        let preview = |name: &str| -> Div {
            let frame = div().size(px(96.)).flex_none().flex().items_center().justify_center();
            match &dialog.icon {
                Some(image) => frame.child(img(image.clone()).size(px(96.)).rounded(px(22.))),
                None => frame.rounded(px(22.)).bg(theme.primary_container).child(
                    div()
                        .display_small()
                        .text_color(theme.on_primary_container)
                        .child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
                ),
            }
        };

        let mut body = div()
            .w(px(440.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .rounded(px(28.))
            .bg(theme.surface_container_high)
            .text_color(theme.on_surface);

        match &dialog.stage {
            Stage::Reading => {
                body = body
                    .child(div().headline_small().child("Installer l'application"))
                    .child(
                        div()
                            .h(px(140.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(12.))
                            .text_color(theme.on_surface_variant)
                            .child(icon(Icon::Progress, px(32.), theme.primary))
                            .child(div().body_medium().child("Lecture du manifeste et de l'icône…")),
                    )
                    .children(dialog.error.clone().map(|error| div().body_medium().text_color(theme.error).child(error)))
                    .child(div().flex().justify_end().child(
                        text_button("install-cancel", "Annuler", theme.primary)
                            .on_click(cx.listener(|this, _, window, cx| this.close_install(window, cx))),
                    ));
            },
            Stage::Ready(candidate) => {
                let name = dialog.name.read(cx).text().to_owned();
                let origin = url::Url::parse(&candidate.start_url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| candidate.start_url.clone());
                let advanced_open = dialog.advanced_open;
                let hover = theme.hover(theme.on_surface_variant);
                let mut advanced = div()
                    .flex()
                    .flex_col()
                    .rounded(shape::MEDIUM)
                    .bg(theme.surface_container)
                    .child(
                        div()
                            .id("install-advanced")
                            .h(px(44.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(shape::MEDIUM)
                            .label_large()
                            .text_color(theme.on_surface_variant)
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(dialog) = this.install.as_mut() {
                                    dialog.advanced_open = !dialog.advanced_open;
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::Settings, px(18.), theme.on_surface_variant))
                            .child(div().flex_1().child("Réglages avancés"))
                            .child(icon(if advanced_open { Icon::ExpandLess } else { Icon::ExpandMore }, px(20.), theme.on_surface_variant)),
                    );
                if advanced_open {
                    let gpu = segmented(
                        "install-gpu",
                        &[
                            (GpuPreference::Auto, "Automatique"),
                            (GpuPreference::PowerSaving, "Économie"),
                            (GpuPreference::HighPerformance, "Performances"),
                        ],
                        dialog.gpu,
                        &theme,
                        Self::setter(cx, |this, gpu, _, cx| {
                            if let Some(dialog) = this.install.as_mut() {
                                dialog.gpu = gpu;
                            }
                            cx.notify();
                        }),
                    );
                    advanced = advanced.child(
                        div()
                            .px(px(12.))
                            .pb(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(div().body_medium().text_color(theme.on_surface).child("Processeur graphique"))
                            .child(gpu)
                            .child(div().body_small().text_color(theme.on_surface_variant).child(
                                "Le moteur de cette application tourne sur ce GPU, indépendamment du navigateur.",
                            )),
                    );
                }
                let swatch = candidate.theme_color.map(|color| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .body_small()
                        .text_color(theme.on_surface_variant)
                        .child(div().size(px(12.)).rounded_full().bg(rgb(color)))
                        .child("Couleur du site")
                });
                body = body
                    .child(div().headline_small().child("Installer l'application"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(20.))
                            .child(preview(&name))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(div().label_medium().text_color(theme.on_surface_variant).child("Nom"))
                                    .child(
                                        div()
                                            .h(px(40.))
                                            .px(px(12.))
                                            .flex()
                                            .items_center()
                                            .rounded(shape::SMALL)
                                            .border_2()
                                            .border_color(theme.primary)
                                            .body_large()
                                            .child(dialog.name.clone()),
                                    )
                                    .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(origin))
                                    .children(swatch),
                            ),
                    )
                    .child(div().body_small().text_color(theme.on_surface_variant).child(if candidate.has_manifest {
                        "Le site fournit un manifeste d'application : nom et icône en proviennent."
                    } else {
                        "Le site ne déclare pas d'application : TitanFox utilise son titre et son icône."
                    }))
                    .child(advanced)
                    .children(dialog.error.clone().map(|error| div().body_medium().text_color(theme.error).child(error)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                text_button("install-cancel", "Annuler", theme.primary)
                                    .on_click(cx.listener(|this, _, window, cx| this.close_install(window, cx))),
                            )
                            .child(
                                filled_button("install-confirm", "Installer", &theme)
                                    .on_click(cx.listener(|this, _, window, cx| this.confirm_install(window, cx))),
                            ),
                    );
            },
            Stage::Done { app, shortcut } => {
                let id = app.id;
                body = body
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(12.))
                            .child(preview(&app.name))
                            .child(div().headline_small().text_center().child(format!("« {} » est installée", app.name)))
                            .child(div().body_medium().text_center().text_color(theme.on_surface_variant).child(
                                if shortcut.is_some() {
                                    "Elle est dans le menu Démarrer, dossier TitanFox, et dans Réglages › Extensions et addons › Applications web."
                                } else {
                                    "Elle est dans Réglages › Extensions et addons › Applications web."
                                },
                            )),
                    )
                    .children(dialog.error.clone().map(|error| div().body_small().text_color(theme.error).child(error)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                text_button("install-close", "Fermer", theme.primary)
                                    .on_click(cx.listener(|this, _, window, cx| this.close_install(window, cx))),
                            )
                            .child(filled_button("install-open", "Ouvrir", &theme).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.close_install(window, cx);
                                    crate::open_app_window(id, cx);
                                },
                            ))),
                    );
            },
        }

        Some(
            div()
                .id("install-scrim")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.on_surface.opacity(0.32))
                .child(body),
        )
    }
}
