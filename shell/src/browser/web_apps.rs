//! Applications web installées (PWA) hors des réglages : lignes de la barre
//! de recherche et carte de la page d'accueil. Un même signe
//! ([`Icon::SelectWindow`]) dit partout « s'ouvre dans sa propre fenêtre ».

use std::sync::Arc;

use gpui::{App, Context, Div, Image, Pixels, div, img, prelude::*, px};

use super::Browser;
use crate::assets::Icon;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::icon;

/// Une application, avec son icône prête à être affichée.
#[derive(Clone)]
pub(super) struct WebApp {
    pub id: i64,
    pub name: String,
    pub start_url: String,
    pub image: Option<Arc<Image>>,
}

/// Icône de l'application, ou un symbole si elle n'en a pas.
fn app_image(app: &WebApp, size: Pixels, theme: &Theme) -> gpui::AnyElement {
    match &app.image {
        Some(image) => img(image.clone()).size(size).rounded(size * 0.2).flex_none().into_any_element(),
        None => icon(Icon::Web, size, theme.primary).into_any_element(),
    }
}

/// Ouvre l'application dans sa fenêtre (ou la ramène devant), une fois la
/// fenêtre courante rendue.
pub(super) fn open(id: i64, cx: &mut App) {
    cx.defer(move |cx| crate::open_app_window(id, cx));
}

impl Browser {
    /// Relit les applications installées (une autre fenêtre ou la
    /// synchronisation peut en avoir ajouté).
    pub(super) fn refresh_web_apps(&mut self) {
        let Some(store) = &self.store else { return };
        match store.apps() {
            Ok(apps) => {
                self.web_apps = apps
                    .into_iter()
                    .map(|app| WebApp {
                        id: app.id,
                        image: crate::ui::png_image(&app.icon_png),
                        name: app.name,
                        start_url: app.start_url,
                    })
                    .collect();
            },
            Err(error) => log::error!("lecture des applications : {error:#}"),
        }
    }

    /// Icône d'une ligne « application » de la barre de recherche.
    pub(super) fn web_app_icon(&self, id: i64, theme: &Theme) -> gpui::AnyElement {
        match self.web_apps.iter().find(|app| app.id == id) {
            Some(app) => app_image(app, ic(18.), theme),
            None => icon(Icon::Web, ic(18.), theme.primary).into_any_element(),
        }
    }

    /// Carte « Applications » de l'accueil ; absente sans application.
    pub(super) fn render_apps_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        if self.web_apps.is_empty() {
            return None;
        }
        let hover = theme.hover(theme.on_surface);
        let mut tiles = div().w_full().flex().flex_wrap().gap(px(4.));
        for app in &self.web_apps {
            let id = app.id;
            tiles = tiles.child(
                div()
                    .id(("home-app", id as u64))
                    .w(px(104.))
                    .py(px(8.))
                    .px(px(6.))
                    .rounded(shape::MEDIUM)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .tooltip(crate::ui::tooltip("Ouvrir l'application dans sa fenêtre"))
                    .on_click(cx.listener(move |_, _, _, cx| open(id, cx)))
                    .child(
                        div()
                            .relative()
                            .size(px(48.))
                            .rounded(px(14.))
                            .bg(theme.surface_container_high)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(app_image(app, px(32.), theme))
                            .child(
                                // Le signe « fenêtre », dans le coin.
                                div()
                                    .absolute()
                                    .bottom(px(-5.))
                                    .right(px(-5.))
                                    .size(px(20.))
                                    .rounded_full()
                                    .bg(theme.primary_container)
                                    .border_2()
                                    .border_color(theme.surface_container_low)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::SelectWindow, px(11.), theme.on_primary_container)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child(app.name.clone()),
                    ),
            );
        }
        Some(
            Self::bento_card(theme)
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(Icon::SelectWindow, px(16.), theme.on_surface_variant))
                        .child(div().title_small().text_color(theme.on_surface).child("Applications")),
                )
                .child(tiles),
        )
    }
}

/// Étiquette « Application » à droite d'une ligne de la barre de recherche.
pub(super) fn badge(theme: &Theme) -> Div {
    div()
        .ml_auto()
        .flex_none()
        .h(sp(22.))
        .px(sp(8.))
        .flex()
        .items_center()
        .gap(sp(5.))
        .rounded_full()
        .bg(theme.primary_container)
        .text_color(theme.on_primary_container)
        .label_medium()
        .child(icon(Icon::SelectWindow, ic(14.), theme.on_primary_container))
        .child("Application")
}
