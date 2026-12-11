//! Composants Material 3 réutilisés par les écrans.

use std::sync::Arc;

use gpui::{
    App, Div, ElementId, Hsla, Image, ImageFormat, Pixels, SharedString, Stateful, Svg, Window,
    AnyView, div, prelude::*, px, svg,
};

use crate::assets::Icon;
use crate::theme::{Theme, Typography, ic, shape, sp};

pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> Svg {
    svg().path(icon.path()).size(size).flex_none().text_color(color)
}

/// Bouton icône standard : cible de 36 px, calque d'état circulaire.
pub fn icon_button(id: impl Into<ElementId>, glyph: Icon, theme: &Theme) -> Stateful<Div> {
    let content = theme.on_surface_variant;
    let (hover, pressed) = (theme.hover(content), theme.pressed(content));
    div()
        .id(id)
        .size(sp(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(icon(glyph, ic(20.), content))
}

/// Bouton icône inactif : même encombrement, contenu atténué, sans réaction.
pub fn icon_button_disabled(glyph: Icon, theme: &Theme) -> Div {
    div()
        .size(sp(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, ic(20.), theme.on_surface.opacity(0.38)))
}

fn button_base(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(sp(40.))
        .px(sp(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(sp(8.))
        .rounded_full()
        .label_large()
        .child(label.into())
}

/// Bouton plein : action principale.
pub fn filled_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.hovered(theme.primary, theme.on_primary);
    button_base(id, label)
        .bg(theme.primary)
        .text_color(theme.on_primary)
        .hover(move |style| style.bg(hover))
}

/// Bouton texte : action discrète ; `color` permet la variante « erreur ».
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    color: Hsla,
) -> Stateful<Div> {
    let hover = color.opacity(0.08);
    button_base(id, label).px(sp(12.)).text_color(color).hover(move |style| style.bg(hover))
}

/// Interrupteur Material 3.
pub fn switch(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let track = div().id(id).w(sp(52.)).h(sp(32.)).flex_none().flex().items_center().rounded_full();
    if on {
        track.bg(theme.primary).justify_end().px(sp(4.)).child(
            div().size(sp(24.)).rounded_full().bg(theme.on_primary),
        )
    } else {
        track
            .bg(theme.surface_container_highest)
            .border_2()
            .border_color(theme.outline)
            .px(sp(6.))
            .child(div().size(sp(16.)).rounded_full().bg(theme.outline))
    }
}

/// Boutons segmentés : un choix parmi quelques options.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    theme: &Theme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let last = options.len().saturating_sub(1);
    let mut row = div()
        .flex()
        .flex_none()
        .h(sp(40.))
        .rounded_full()
        .border_1()
        .border_color(theme.outline)
        .overflow_hidden();
    for (index, (value, label)) in options.iter().copied().enumerate() {
        let is_selected = value == selected;
        let content = if is_selected { theme.on_secondary_container } else { theme.on_surface };
        let hover = theme.hover(content);
        let on_select = on_select.clone();
        let mut segment = div()
            .id((id, index))
            .h_full()
            .px(sp(16.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .label_large()
            .text_color(content)
            .on_click(move |_, window, cx| on_select(value, window, cx));
        if is_selected {
            segment = segment
                .bg(theme.secondary_container)
                .child(icon(Icon::Check, ic(18.), content));
        } else {
            segment = segment.hover(move |style| style.bg(hover));
        }
        if index < last {
            segment = segment.border_r_1().border_color(theme.outline);
        }
        row = row.child(segment.child(label));
    }
    // Dans une ligne flexible, le groupe garde sa largeur naturelle au lieu
    // de s'étirer sur toute la carte.
    div().flex().child(row)
}

/// Puce de filtre : option activable dans un groupe.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let content = if selected { theme.on_secondary_container } else { theme.on_surface_variant };
    let hover = theme.hover(content);
    let mut chip = div()
        .id(id)
        .h(sp(32.))
        .px(sp(12.))
        .flex_none()
        .flex()
        .items_center()
        .gap(sp(6.))
        .rounded(shape::SMALL)
        .label_large()
        .text_color(content);
    if selected {
        chip = chip.bg(theme.secondary_container).child(icon(Icon::Check, ic(18.), content));
    } else {
        chip = chip.border_1().border_color(theme.outline_variant).hover(move |s| s.bg(hover));
    }
    chip.child(label.into())
}

/// Carte : regroupe un ensemble de réglages ou une liste.
pub fn card(theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(shape::MEDIUM)
        .bg(theme.surface_container_low)
        .overflow_hidden()
}

/// Ligne de réglage : libellé et description à gauche, commande à droite.
pub fn setting_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    theme: &Theme,
) -> Div {
    let description: SharedString = description.into();
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().body_large().text_color(theme.on_surface).child(title.into()));
    if !description.is_empty() {
        text = text.child(div().body_medium().text_color(theme.on_surface_variant).child(description));
    }
    div()
        .w_full()
        .min_h(sp(56.))
        .px(sp(16.))
        .py(sp(10.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(sp(16.))
        .child(text)
}

/// Séparateur horizontal entre deux lignes d'une carte.
pub fn divider(theme: &Theme) -> Div {
    div().w_full().h(px(1.)).flex_none().bg(theme.outline_variant)
}

/// Infobulle : texte court affiché au survol (`.tooltip(tooltip("…"))`).
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        // Infobulle Material 3 « simple » : fond inversé, texte court.
        div()
            .max_w(px(360.))
            .px(sp(8.))
            .py(sp(4.))
            .rounded(px(4.))
            .bg(theme.inverse_surface)
            .text_color(theme.inverse_on_surface)
            .body_small()
            .child(self.0.clone())
    }
}

/// Image PNG pour l'élément `img()` ; `None` si les octets sont vides.
pub fn png_image(bytes: &[u8]) -> Option<Arc<Image>> {
    (!bytes.is_empty()).then(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
}
