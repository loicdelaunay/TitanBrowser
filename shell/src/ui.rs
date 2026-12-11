//! Composants Material 3 réutilisés par les écrans.

use std::sync::Arc;

use gpui::{
    App, Div, ElementId, Hsla, Image, ImageFormat, Pixels, SharedString, Stateful, Svg, Window,
    div, prelude::*, px, svg,
};

use crate::assets::Icon;
use crate::theme::{Theme, Typography, shape};

pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> Svg {
    svg().path(icon.path()).size(size).flex_none().text_color(color)
}

/// Bouton icône standard : cible de 36 px, calque d'état circulaire.
pub fn icon_button(id: impl Into<ElementId>, glyph: Icon, theme: &Theme) -> Stateful<Div> {
    let content = theme.on_surface_variant;
    let (hover, pressed) = (theme.hover(content), theme.pressed(content));
    div()
        .id(id)
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(icon(glyph, px(20.), content))
}

/// Bouton icône inactif : même encombrement, contenu atténué, sans réaction.
pub fn icon_button_disabled(glyph: Icon, theme: &Theme) -> Div {
    div()
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(glyph, px(20.), theme.on_surface.opacity(0.38)))
}

fn button_base(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(40.))
        .px(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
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
    button_base(id, label).px(px(12.)).text_color(color).hover(move |style| style.bg(hover))
}

/// Interrupteur Material 3.
pub fn switch(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let track = div().id(id).w(px(52.)).h(px(32.)).flex_none().flex().items_center().rounded_full();
    if on {
        track.bg(theme.primary).justify_end().px(px(4.)).child(
            div().size(px(24.)).rounded_full().bg(theme.on_primary),
        )
    } else {
        track
            .bg(theme.surface_container_highest)
            .border_2()
            .border_color(theme.outline)
            .px(px(6.))
            .child(div().size(px(16.)).rounded_full().bg(theme.outline))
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
        .h(px(40.))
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
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .label_large()
            .text_color(content)
            .on_click(move |_, window, cx| on_select(value, window, cx));
        if is_selected {
            segment = segment
                .bg(theme.secondary_container)
                .child(icon(Icon::Check, px(18.), content));
        } else {
            segment = segment.hover(move |style| style.bg(hover));
        }
        if index < last {
            segment = segment.border_r_1().border_color(theme.outline);
        }
        row = row.child(segment.child(label));
    }
    row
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
        .h(px(32.))
        .px(px(12.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(shape::SMALL)
        .label_large()
        .text_color(content);
    if selected {
        chip = chip.bg(theme.secondary_container).child(icon(Icon::Check, px(18.), content));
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
        .min_h(px(56.))
        .px(px(16.))
        .py(px(10.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(16.))
        .child(text)
}

/// Séparateur horizontal entre deux lignes d'une carte.
pub fn divider(theme: &Theme) -> Div {
    div().w_full().h(px(1.)).flex_none().bg(theme.outline_variant)
}

/// Image PNG pour l'élément `img()` ; `None` si les octets sont vides.
pub fn png_image(bytes: &[u8]) -> Option<Arc<Image>> {
    (!bytes.is_empty()).then(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
}
