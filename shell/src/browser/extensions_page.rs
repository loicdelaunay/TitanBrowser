//! Page `titanfox://extensions` : extensions Chrome pour le WebView du
//! système, installées depuis le Chrome Web Store, un fichier ou un dossier.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    Anchor, AnyElement, ClickEvent, Context, Div, MouseButton, MouseDownEvent, PathPromptOptions, Pixels, Stateful,
    Window, div, img, point, prelude::*, px,
};
use titanfox_ipc::ShellMsg;

use super::Browser;
use super::overlay::OverlayKind;
use super::settings_page::{Block, Row};
use crate::assets::Icon;
use crate::extensions::{self, ExtensionInfo};
use crate::omnibox::InternalPage;
use crate::settings::EngineKind;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, icon_button, switch, text_button};

/// Accueil du Chrome Web Store.
const STORE_URL: &str = "https://chromewebstore.google.com/category/extensions";

/// État des extensions dans cette fenêtre.
#[derive(Default)]
pub(super) struct ExtensionsState {
    pub list: Vec<ExtensionInfo>,
    /// Identifiant d'exécution WebView2 (`chrome-extension://<id>`) par dossier d'extension.
    pub runtime_ids: HashMap<String, String>,
    /// Extension dont le popup flottant est ouvert.
    pub open_popup: Option<String>,
    /// Installation en cours (nom affiché).
    pub busy: Option<String>,
    /// Dernier message : (succès, texte).
    pub message: Option<(bool, String)>,
}

/// Période de relecture des réglages synchronisés des extensions.
const EXTENSION_SETTINGS_PERIOD: std::time::Duration = std::time::Duration::from_secs(5 * 60);

impl Browser {
    fn extensions_profile(&self) -> PathBuf {
        self.profile.data_dir.clone()
    }

    /// Les réglages des extensions sont-ils synchronisés ici (compte, réglage) ?
    fn syncs_extension_settings(&self, cx: &Context<Self>) -> bool {
        let sync = &self.settings().sync;
        self.mode == super::Mode::Main
            && sync.extensions
            && sync.extension_settings
            && crate::sync::hub::hub(cx).is_some_and(|hub| hub.read(cx).signed_in())
    }

    /// Demande au moteur les réglages synchronisés d'une extension chargée
    /// (et y écrit d'abord ceux reçus d'un autre appareil).
    pub(super) fn request_extension_settings(&mut self, folder: &str, cx: &Context<Self>) {
        if !extensions::is_store_id(folder) || !self.syncs_extension_settings(cx) {
            return;
        }
        let Some(runtime_id) = self.extensions.runtime_ids.get(folder).cloned() else { return };
        let write = crate::sync::extensions_bridge::pending(&self.extensions_profile(), folder).map(|v| v.to_string());
        self.send(ShellMsg::ExtensionSettings { folder: folder.to_owned(), runtime_id, write });
    }

    /// Relit régulièrement les réglages des extensions chargées.
    pub(super) fn refresh_extension_settings(&mut self, cx: &Context<Self>) {
        let due = self.extension_settings_read.is_none_or(|at| at.elapsed() >= EXTENSION_SETTINGS_PERIOD);
        if !due || !self.syncs_extension_settings(cx) {
            return;
        }
        self.extension_settings_read = Some(std::time::Instant::now());
        let folders: Vec<String> = self.extensions.runtime_ids.keys().cloned().collect();
        for folder in folders {
            self.request_extension_settings(&folder, cx);
        }
    }

    /// Réglages lus dans le moteur : gardés, et envoyés s'ils ont changé.
    pub(super) fn on_extension_settings(&mut self, folder: String, json: Option<String>, cx: &mut Context<Self>) {
        let Some(value) = json.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else {
            log::warn!("réglages de l'extension {folder} illisibles");
            return;
        };
        let profile = self.extensions_profile();
        crate::sync::extensions_bridge::clear_pending(&profile, &folder);
        if crate::sync::extensions_bridge::store_settings(&profile, &folder, &value)
            && let Some(hub) = crate::sync::hub::hub(cx)
        {
            hub.update(cx, |hub, cx| hub.schedule(cx));
        }
    }

    /// Réglages › Extensions et addons › Extensions.
    pub(super) fn extensions_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let (on, system) = (self.settings().webview_extensions, self.settings().engine == EngineKind::System);
        let folder = self.extensions_profile().join("extensions");
        let mut list = div().w_full().flex().flex_col().gap(px(4.));
        for (index, extension) in self.extensions.list.iter().enumerate() {
            let (id, enabled) = (extension.id.clone(), extension.enabled);
            let image = extension.icon_png.as_deref().and_then(crate::ui::png_image);
            list = list.child(
                div()
                    .min_h(px(48.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(match image {
                        Some(image) => img(image).size(px(24.)).flex_none().into_any_element(),
                        None => icon(Icon::Extension, px(24.), theme.on_surface_variant).into_any_element(),
                    })
                    .child(div().flex_1().min_w_0().truncate().body_large().text_color(theme.on_surface).child(extension.name.clone()))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(extension.version.clone()))
                    .child(switch(("extension-row", index), enabled, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.set_extension_enabled(&id, !enabled, window, cx),
                    ))),
            );
        }
        if self.extensions.list.is_empty() {
            list = list.child(div().body_medium().text_color(theme.on_surface_variant).child("Aucune pour l'instant."));
        }
        let manage = text_button("manage-extensions", "Ajouter ou retirer…", theme.primary).on_click(cx.listener(
            |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::Extensions, window, cx),
        ));
        let shown = folder.display().to_string();
        Block {
            id: "extensions",
            title: "Extensions",
            rows: vec![
                Row::new(
                    "Extensions",
                    if system {
                        "Celles du Chrome Web Store : Bitwarden, uBlock Origin Lite… Changer ce réglage redémarre le moteur."
                    } else {
                        "Elles demandent le moteur « WebView du système » (Performance › Moteur de rendu)."
                    },
                )
                .keywords("extension chrome edge ublock bitwarden module webstore")
                .control(switch("webview-extensions", on, theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.update_settings(cx, |s| s.webview_extensions = !s.webview_extensions);
                    if this.settings().engine == EngineKind::System {
                        this.restart_engine(window, cx);
                    }
                }))),
                Row::new("Extensions installées", "").keywords("extension installer activer desactiver").wide(list.child(div().flex().child(manage))),
            ],
            advanced: vec![Row::new("Dossier des extensions", shown).control(
                text_button("open-extensions", "Ouvrir", theme.primary).on_click(move |_, _, _| {
                    let _ = std::fs::create_dir_all(&folder);
                    crate::platform::open_folder(&folder);
                }),
            )],
        }
    }

    fn set_extension_enabled(&mut self, id: &str, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = extensions::set_enabled(&self.extensions_profile(), id, enabled) {
            self.extensions.message = Some((false, format!("Modification impossible : {error:#}")));
        }
        self.extensions_changed(window, cx);
    }

    /// Relit les extensions installées.
    pub(super) fn refresh_extensions(&mut self) {
        self.extensions.list = extensions::list(&self.extensions_profile());
    }

    pub(super) fn is_extension_pinned(&self, id: &str) -> bool {
        self.settings().pinned_extensions.iter().any(|pinned| pinned == id)
    }

    /// Épingle ou désépingle une extension dans la barre d'outils.
    pub(super) fn toggle_pin_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.update_settings(cx, |s| {
            if let Some(pos) = s.pinned_extensions.iter().position(|p| *p == id) {
                s.pinned_extensions.remove(pos);
            } else {
                s.pinned_extensions.push(id.clone());
            }
        });
    }

    /// Ferme le popup flottant d'extension s'il est ouvert.
    pub(super) fn close_extension_popup(&mut self, cx: &mut Context<Self>) {
        if self.extensions.open_popup.take().is_some() {
            self.send(ShellMsg::CloseExtensionPopup);
            cx.notify();
        }
    }

    /// Adresse `chrome-extension://<id>/<page>` du popup ou des options, et si c'est un popup.
    pub(super) fn extension_page_url(&self, info: &ExtensionInfo) -> Option<(String, bool)> {
        let runtime_id = match self.extensions.runtime_ids.get(&info.id) {
            Some(id) => id.clone(),
            // WebView2 n'a pas annoncé l'identifiant : celui que Chromium
            // donne à ce dossier (l'extension y est installée d'une session
            // précédente).
            None if cfg!(windows) && self.settings().engine == EngineKind::System => {
                let id = crate::extensions::chromium_unpacked_id(&info.path);
                log::warn!("extension {} : identifiant non annoncé par le moteur, essai avec {id}", info.id);
                id
            },
            None => return None,
        };
        if let Some(popup) = &info.popup_path {
            Some((format!("chrome-extension://{runtime_id}/{popup}"), true))
        } else {
            info.options_path.as_ref().map(|options| (format!("chrome-extension://{runtime_id}/{options}"), false))
        }
    }

    /// Clic sur une extension (épinglée ou dans le panneau Extensions) : ouvre son
    /// popup flottant sous la barre d'outils, ou sa page dans un onglet.
    pub(super) fn trigger_extension(
        &mut self,
        id: &str,
        right_x_logical: Pixels,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !in_tab && self.extensions.open_popup.as_deref() == Some(id) {
            self.close_extension_popup(cx);
            return;
        }
        self.close_overlay(cx);
        if self.settings().engine != EngineKind::System || !self.settings().webview_extensions {
            log::info!("extension {id} : page des extensions (moteur sans extensions)");
            self.show_page(InternalPage::Extensions, window, cx);
            return;
        }
        let Some(info) = self.extensions.list.iter().find(|e| e.id == id && e.enabled).cloned() else {
            log::warn!("extension {id} : absente ou désactivée");
            self.show_page(InternalPage::Extensions, window, cx);
            return;
        };
        if let Some((url, is_popup)) = self.extension_page_url(&info) {
            if is_popup && !in_tab && self.shows_web_content() {
                let scale = window.scale_factor();
                let right_x = (f32::from(right_x_logical) * scale).round() as i32 - self.content_rect.get().x;
                self.extensions.open_popup = Some(id.to_owned());
                self.send(ShellMsg::OpenExtensionPopup { url, right_x });
                cx.notify();
            } else if self.is_app() {
                // Fenêtre d'application : pas d'onglet pour la page de l'extension.
                self.close_extension_popup(cx);
                self.show_page(InternalPage::Extensions, window, cx);
            } else {
                self.close_extension_popup(cx);
                self.open_url_in_new_tab(url, window, cx);
            }
        } else if info.popup_path.is_some() || info.options_path.is_some() {
            // Le moteur WebView2 n'a pas encore chargé d'onglet web (donc pas encore synchronisé les extensions).
            log::warn!(
                "extension {id} : identifiant inconnu du moteur ({} extension(s) chargée(s) : {:?})",
                self.extensions.runtime_ids.len(),
                self.extensions.runtime_ids.keys().collect::<Vec<_>>()
            );
            self.notice = Some("Ouvrez une page web ou redémarrez le moteur pour charger les extensions.".into());
            self.show_page(InternalPage::Extensions, window, cx);
        } else {
            self.show_page(InternalPage::Extensions, window, cx);
        }
    }

    /// Boutons des extensions épinglées dans la barre d'outils.
    pub(super) fn render_pinned_extensions(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Theme::get(cx);
        let pinned = self.settings().pinned_extensions.clone();
        let mut buttons = Vec::new();
        for (index, id) in pinned.into_iter().enumerate() {
            let Some(ext) = self.extensions.list.iter().find(|e| e.id == id && e.enabled).cloned() else {
                continue;
            };
            let active = self.extensions.open_popup.as_deref() == Some(id.as_str());
            let image = ext.icon_png.as_deref().and_then(crate::ui::png_image);
            let hover = theme.hover(theme.on_surface_variant);
            let click_id = id.clone();
            let menu_id = id.clone();
            let mut button = div()
                .id(("pinned-ext", index))
                .occlude()
                .size(sp(34.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .tooltip(crate::ui::tooltip(ext.name.clone()))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.trigger_extension(&click_id, event.position().x + sp(17.), false, window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.open_overlay(
                            OverlayKind::ExtensionItem(menu_id.clone()),
                            point(event.position.x, event.position.y + sp(12.)),
                            Anchor::TopRight,
                            cx,
                        );
                    }),
                )
                .child(match image {
                    Some(image) => img(image).size(ic(18.)).flex_none().into_any_element(),
                    None => icon(Icon::Extension, ic(18.), theme.on_surface_variant).into_any_element(),
                });
            button = if active {
                button.bg(theme.secondary_container)
            } else {
                button.hover(move |s| s.bg(hover))
            };
            buttons.push(button.into_any_element());
        }
        buttons
    }

    /// Bouton « Extensions » (pièce de puzzle) dans la barre d'outils.
    pub(super) fn render_extensions_button(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.settings().engine != EngineKind::System && self.extensions.list.is_empty() {
            return None;
        }
        let theme = Theme::get(cx);
        Some(
            icon_button("extensions-button", Icon::Extension, &theme)
                .occlude()
                .tooltip(crate::ui::tooltip("Extensions"))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.refresh_extensions();
                    let position = event.position();
                    this.toggle_overlay(
                        OverlayKind::Extensions,
                        point(position.x + sp(18.), position.y + sp(20.)),
                        Anchor::TopRight,
                        cx,
                    );
                })),
        )
    }

    /// Panneau rapide du bouton « Extensions » : liste, ouverture et épinglage.
    pub(super) fn render_extensions_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let system = self.settings().engine == EngineKind::System;
        let enabled_list: Vec<ExtensionInfo> = self.extensions.list.iter().filter(|e| e.enabled).cloned().collect();
        let disabled_count = self.extensions.list.len().saturating_sub(enabled_list.len());

        let mut body = div().w(px(340.)).flex().flex_col().py(sp(8.)).child(
            div()
                .px(sp(16.))
                .py(sp(6.))
                .flex()
                .items_center()
                .child(div().flex_1().title_small().child("Extensions"))
                .child(text_button("extensions-panel-manage", "Gérer", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.close_overlay(cx);
                        this.show_page(InternalPage::Extensions, window, cx);
                    },
                ))),
        );

        if !system {
            body = body.child(
                div()
                    .mx(sp(12.))
                    .my(sp(4.))
                    .p(sp(10.))
                    .rounded(shape::SMALL)
                    .bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
                    .body_small()
                    .child("Les extensions fonctionnent avec le WebView du système (Réglages › Performance › Moteur de rendu)."),
            );
        }

        if enabled_list.is_empty() {
            body = body.child(
                div()
                    .px(sp(16.))
                    .py(sp(12.))
                    .flex()
                    .flex_col()
                    .gap(sp(8.))
                    .child(
                        div()
                            .body_medium()
                            .text_color(theme.on_surface_variant)
                            .child("Aucune extension active."),
                    )
                    .child(
                        text_button("extensions-panel-store", "Parcourir le Chrome Web Store", theme.primary).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_overlay(cx);
                                this.open_url_in_new_tab(STORE_URL.to_owned(), window, cx);
                            }),
                        ),
                    ),
            );
        }

        let hover = theme.hover(theme.on_surface);
        for (index, ext) in enabled_list.into_iter().enumerate() {
            let pinned = self.is_extension_pinned(&ext.id);
            let image = ext.icon_png.as_deref().and_then(crate::ui::png_image);
            let open_id = ext.id.clone();
            let pin_id = ext.id.clone();
            let pin_icon = if pinned { Icon::KeepFill } else { Icon::Keep };
            let pin_color = if pinned { theme.primary } else { theme.on_surface_variant };
            let pin_tip = if pinned { "Désépingler de la barre d'outils" } else { "Épingler dans la barre d'outils" };
            let pin_hover = theme.hover(pin_color);
            body = body.child(
                div()
                    .id(("ext-panel-row", index))
                    .w_full()
                    .px(sp(12.))
                    .py(sp(6.))
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .rounded(shape::SMALL)
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.trigger_extension(&open_id, event.position().x + sp(120.), false, window, cx);
                    }))
                    .child(match image {
                        Some(image) => img(image).size(ic(22.)).flex_none().into_any_element(),
                        None => icon(Icon::Extension, ic(22.), theme.on_surface_variant).into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().body_medium().text_color(theme.on_surface).child(ext.name))
                            .children((!ext.version.is_empty()).then(|| {
                                div().truncate().body_small().text_color(theme.on_surface_variant).child(ext.version)
                            })),
                    )
                    .child(
                        div()
                            .id(("ext-panel-pin", index))
                            .size(sp(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(move |s| s.bg(pin_hover))
                            .tooltip(crate::ui::tooltip(pin_tip))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.toggle_pin_extension(&pin_id, cx);
                            }))
                            .child(icon(pin_icon, ic(18.), pin_color)),
                    ),
            );
        }

        if disabled_count > 0 {
            body = body.child(
                div()
                    .px(sp(16.))
                    .pt(sp(6.))
                    .pb(sp(2.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(format!(
                        "{disabled_count} extension{} désactivée{}",
                        if disabled_count > 1 { "s" } else { "" },
                        if disabled_count > 1 { "s" } else { "" },
                    )),
            );
        }

        body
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
            let (pin_id, toggle_id, remove_id) = (extension.id.clone(), extension.id.clone(), extension.id.clone());
            let enabled = extension.enabled;
            let pinned = self.is_extension_pinned(&extension.id);
            let store = extension.store_url.clone();
            let pin_color = if pinned { theme.primary } else { theme.on_surface_variant };
            let pin_hover = theme.hover(pin_color);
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
                    .children(enabled.then(|| {
                        div()
                            .id(("extension-pin", index))
                            .size(sp(34.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(move |s| s.bg(pin_hover))
                            .tooltip(crate::ui::tooltip(if pinned {
                                "Désépingler de la barre d'outils"
                            } else {
                                "Épingler dans la barre d'outils"
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_pin_extension(&pin_id, cx);
                            }))
                            .child(icon(if pinned { Icon::KeepFill } else { Icon::Keep }, ic(18.), pin_color))
                    }))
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
                        move |this, _: &ClickEvent, window, cx| this.set_extension_enabled(&toggle_id, !enabled, window, cx),
                    ))),
            );
        }
        let note = div().w_full().pb(px(24.)).body_small().text_color(theme.on_surface_variant).child(
            "Épinglez une extension (icône épingle ou bouton Extensions de la barre d'outils) pour accéder directement à son interface.",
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
