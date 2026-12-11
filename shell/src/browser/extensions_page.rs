//! Page `titanfox://extensions` : extensions Chrome pour le WebView du
//! système, installées depuis le Chrome Web Store, un fichier ou un dossier.

use std::path::PathBuf;

use gpui::{ClickEvent, Context, Div, PathPromptOptions, div, img, prelude::*, px};

use super::Browser;
use crate::assets::Icon;
use crate::extensions::{self, ExtensionInfo};
use crate::settings::EngineKind;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, switch, text_button};

/// Accueil du Chrome Web Store.
const STORE_URL: &str = "https://chromewebstore.google.com/category/extensions";

/// État de la page des extensions.
#[derive(Default)]
pub(super) struct ExtensionsState {
    pub list: Vec<ExtensionInfo>,
    /// Installation en cours (nom affiché).
    pub busy: Option<String>,
    /// Dernier message : (succès, texte).
    pub message: Option<(bool, String)>,
}

impl Browser {
    fn extensions_profile(&self) -> PathBuf {
        self.profile.data_dir.clone()
    }

    /// Relit les extensions installées.
    pub(super) fn refresh_extensions(&mut self) {
        self.extensions.list = extensions::list(&self.extensions_profile());
    }

    /// Les extensions ont changé : le WebView du système les recharge au
    /// redémarrage de son moteur (les onglets se rechargent).
    fn extensions_changed(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.refresh_extensions();
        if self.settings().engine == EngineKind::System && self.settings().webview_extensions {
            self.restart_engine(window, cx);
        }
        cx.notify();
    }

    /// Installe depuis le Chrome Web Store (adresse d'une fiche ou identifiant).
    pub(super) fn install_extension_from_store(&mut self, input: String, cx: &mut Context<Self>) {
        if extensions::store_id(&input).is_none() {
            self.extensions.message = Some((false, "Adresse non reconnue : collez l'adresse d'une fiche du Chrome Web Store.".into()));
            cx.notify();
            return;
        }
        let profile = self.extensions_profile();
        self.extensions.busy = Some("Téléchargement depuis le Chrome Web Store…".into());
        self.extensions.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { extensions::install_from_store(&profile, &input) }).await;
            let _ = this.update(cx, |this, cx| this.on_extension_installed(result, cx));
        })
        .detach();
    }

    /// Installe depuis un fichier .crx / .zip ou un dossier.
    fn install_extension_from_disk(&mut self, directory: bool, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: !directory, directories: directory, multiple: false, prompt: None });
        let profile = self.extensions_profile();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                this.extensions.busy = Some("Installation…".into());
                cx.notify();
            });
            let result = cx.background_spawn(async move { extensions::install_from_path(&profile, &path) }).await;
            let _ = this.update(cx, |this, cx| this.on_extension_installed(result, cx));
        })
        .detach();
    }

    fn on_extension_installed(&mut self, result: anyhow::Result<ExtensionInfo>, cx: &mut Context<Self>) {
        self.extensions.busy = None;
        self.extensions.message = Some(match &result {
            Ok(info) => (true, format!("« {} » {} est installée.", info.name, info.version)),
            Err(error) => (false, format!("Installation impossible : {error:#}")),
        });
        if result.is_ok() {
            self.extension_input.update(cx, |input, cx| input.set_text("", cx));
            if !self.settings().webview_extensions {
                // Installer une extension, c'est vouloir s'en servir.
                self.update_settings(cx, |s| s.webview_extensions = true);
            }
            self.pending_extensions_restart = true;
        }
        self.refresh_extensions();
        cx.notify();
    }

    pub(super) fn render_extensions_page(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let settings = self.settings().clone();
        let system = settings.engine == EngineKind::System;

        let header = div()
            .w_full()
            .pt(px(28.))
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().headline_small().text_color(theme.on_surface).child("Extensions"))
            .child(div().flex_1())
            .child(div().body_medium().text_color(theme.on_surface_variant).child("Activer les extensions"))
            .child(switch("extensions-enabled", settings.webview_extensions, &theme).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.update_settings(cx, |s| s.webview_extensions = !s.webview_extensions);
                    this.extensions_changed(window, cx);
                },
            )));

        let engine_note = (!system).then(|| {
            div()
                .w_full()
                .mb(px(16.))
                .p(px(16.))
                .flex()
                .items_center()
                .gap(px(14.))
                .rounded(shape::MEDIUM)
                .bg(theme.secondary_container)
                .text_color(theme.on_secondary_container)
                .child(icon(Icon::Info, px(24.), theme.on_secondary_container).flex_none())
                .child(div().flex_1().min_w_0().body_medium().child(
                    "Les extensions Chrome fonctionnent avec le WebView du système (WebView2). Servo ne les prend pas en charge.",
                ))
                .child(filled_button("extensions-switch-engine", "Utiliser le WebView du système", &theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.switch_engine(EngineKind::System, window, cx),
                )))
        });

        let restart_note = (self.pending_extensions_restart && system && settings.webview_extensions).then(|| {
            div()
                .w_full()
                .mb(px(16.))
                .p(px(14.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(shape::MEDIUM)
                .bg(theme.primary_container)
                .text_color(theme.on_primary_container)
                .child(div().flex_1().min_w_0().body_medium().child("Les extensions installées seront chargées au redémarrage du moteur (les onglets se rechargent)."))
                .child(filled_button("extensions-restart", "Redémarrer le moteur", &theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.pending_extensions_restart = false;
                        this.restart_engine(window, cx);
                    },
                )))
        });

        let install = div()
            .w_full()
            .pb(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(44.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded_full()
                    .bg(theme.surface_container_high)
                    .child(icon(Icon::Extension, px(18.), theme.on_surface_variant))
                    .child(self.extension_input.clone()),
            )
            .child(filled_button("extension-install", "Installer", &theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    let input = this.extension_input.read(cx).text().trim().to_owned();
                    this.install_extension_from_store(input, cx);
                },
            )));
        let sources = div()
            .w_full()
            .pb(px(16.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(text_button("extensions-store", "Parcourir le Chrome Web Store", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.open_url_in_new_tab(STORE_URL.to_owned(), window, cx),
            )))
            .child(text_button("extensions-file", "Depuis un fichier .crx ou .zip…", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.install_extension_from_disk(false, cx),
            )))
            .child(text_button("extensions-folder", "Depuis un dossier décompressé…", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.install_extension_from_disk(true, cx),
            )));
        let status = match (&self.extensions.busy, &self.extensions.message) {
            (Some(busy), _) => Some((theme.on_surface_variant, busy.clone())),
            (None, Some((ok, text))) => Some((if *ok { theme.primary } else { theme.error }, text.clone())),
            _ => None,
        }
        .map(|(color, text)| div().w_full().pb(px(16.)).body_medium().text_color(color).child(text));

        let mut list = div().w_full().flex().flex_col().gap(px(8.)).pb(px(24.));
        if self.extensions.list.is_empty() {
            list = list.child(Self::empty_state(
                &theme,
                Icon::Extension,
                "Aucune extension. Collez l'adresse d'une extension du Chrome Web Store ci-dessus.",
            ));
        }
        for (index, extension) in self.extensions.list.clone().into_iter().enumerate() {
            let image = extension.icon_png.as_deref().and_then(crate::ui::png_image);
            let (toggle_id, remove_id) = (extension.id.clone(), extension.id.clone());
            let enabled = extension.enabled;
            let store = extension.store_url.clone();
            list = list.child(
                div()
                    .w_full()
                    .p(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .rounded(shape::MEDIUM)
                    .bg(theme.surface_container_low)
                    .when(!enabled, |row| row.opacity(0.6))
                    .child(match image {
                        Some(image) => img(image).size(px(40.)).flex_none().into_any_element(),
                        None => icon(Icon::Extension, px(40.), theme.on_surface_variant).into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().title_small().text_color(theme.on_surface).child(extension.name.clone()))
                                    .child(div().body_small().text_color(theme.on_surface_variant).child(extension.version.clone())),
                            )
                            .child(div().body_small().text_color(theme.on_surface_variant).truncate().child(extension.description.clone()))
                            .children((extension.manifest_version < 3).then(|| {
                                div().body_small().text_color(theme.error).child("Manifest V2 : Chrome ne le prend plus en charge, elle peut ne pas fonctionner.")
                            })),
                    )
                    .children(store.map(|url| {
                        text_button(("extension-store", index), "Fiche", theme.primary).on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| this.open_url_in_new_tab(url.clone(), window, cx),
                        ))
                    }))
                    .child(text_button(("extension-remove", index), "Supprimer", theme.error).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if let Err(error) = extensions::remove(&this.extensions_profile(), &remove_id) {
                                this.extensions.message = Some((false, format!("Suppression impossible : {error:#}")));
                            }
                            this.extensions_changed(window, cx);
                        },
                    )))
                    .child(switch(("extension-enabled", index), enabled, &theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if let Err(error) = extensions::set_enabled(&this.extensions_profile(), &toggle_id, !enabled) {
                                this.extensions.message = Some((false, format!("Modification impossible : {error:#}")));
                            }
                            this.extensions_changed(window, cx);
                        },
                    ))),
            );
        }
        let note = div().w_full().pb(px(24.)).body_small().text_color(theme.on_surface_variant).child(
            "Les extensions bloquent, modifient ou complètent les pages (uBlock Origin, gestionnaires de mots de passe…). \
             Leurs boutons et fenêtres surgissantes ne sont pas encore affichés par TitanFox.",
        );

        div().size_full().child(
            div().id("extensions-page").size_full().overflow_y_scroll().flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(920.))
                    .px(px(24.))
                    .flex()
                    .flex_col()
                    .child(header)
                    .children(engine_note)
                    .children(restart_note)
                    .child(install)
                    .child(sources)
                    .children(status)
                    .child(list)
                    .child(note),
            ),
        )
    }
}
