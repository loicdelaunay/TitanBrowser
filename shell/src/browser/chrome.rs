//! Le cadre de la fenêtre : onglets (en haut ou dans un rail), barre
//! d'outils, barre de favoris, boutons de la fenêtre, zone de page et
//! inspecteur.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, DragMoveEvent,
    Hsla, Image, MouseButton, MouseDownEvent, PathBuilder, Pixels, ScrollEvent, SharedString, Stateful,
    Transformation, Window, WindowControlArea, canvas, div, img, point, prelude::*, px, rgb,
};
use titanfox_ipc::{Rect, Shortcut};

use super::groups::{GroupColor, GroupId};
use super::overlay::OverlayKind;
use super::{
    Frozen,
    Browser, DragPayload, EngineState, Fullscreen, Mode, Tab, TabContent, TabDrop, TabSlotRect,
    UpdateStatus, is_web_url,
};

/// Où un onglet est dessiné.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabPlace {
    /// Barre du haut ; `fill_height` : la zone cliquable remplit la barre.
    Strip { fill_height: bool },
    /// Barre unique : à côté de la barre d'adresse.
    Merged,
    /// Rail latéral.
    Rail,
    /// Rail latéral réduit aux icônes.
    RailCompact,
}

/// Onglet(s) ou groupe en cours de glisser-déposer.
#[derive(Clone)]
pub(super) struct DraggedTab {
    payload: DragPayload,
    title: SharedString,
    count: usize,
    group_color: Option<GroupColor>,
    favicon: Option<Arc<Image>>,
    vertical: bool,
}

/// Image de l'onglet (ou du lot/groupe) qui suit la souris.
struct TabDragPreview(DraggedTab);

impl Render for TabDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let tab = &self.0;
        let (bg, fg) = match tab.group_color {
            Some(color) => (color.swatch(theme.dark), color.on_swatch(theme.dark)),
            None => (theme.secondary_container, theme.on_secondary_container),
        };
        let badge = (tab.count > 1).then(|| {
            div()
                .h(sp(20.))
                .min_w(sp(20.))
                .px(sp(6.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(if tab.group_color.is_some() { fg.opacity(0.2) } else { theme.primary })
                .text_color(if tab.group_color.is_some() { fg } else { theme.on_primary })
                .label_small()
                .child(tab.count.to_string())
        });
        div()
            .w(if tab.vertical { sp(220.) } else { sp(210.) })
            .h(sp(32.))
            .px(sp(10.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .rounded(shape::MEDIUM)
            .bg(bg)
            .text_color(fg)
            .shadow_lg()
            .opacity(0.94)
            .children((tab.group_color.is_none()).then(|| match &tab.favicon {
                Some(image) => img(image.clone()).size(ic(16.)).flex_none().into_any_element(),
                None => icon(Icon::Public, ic(16.), fg).into_any_element(),
            }))
            .child(div().flex_1().min_w_0().truncate().label_large().child(tab.title.clone()))
            .children(badge)
    }
}
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::{SidePanelPlacement, SidePanelVisibility, TabLayout, TabsSide};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, icon_button, icon_button_disabled, text_button};

/// Peint une « oreille » concave (quart de cercle inversé, style Chrome / M3)
/// reliant le bas de l'onglet actif à la barre d'outils.
fn tab_bottom_ear(right_side: bool, fill: Hsla, stroke: Option<Hsla>) -> AnyElement {
    const RADIUS: f32 = 9.0;
    const OVERLAP: f32 = 1.5;
    const KAPPA: f32 = 0.552_284_8;
    let ear = canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let x0 = bounds.origin.x;
            let y0 = bounds.origin.y;
            let x1 = x0 + bounds.size.width;
            let y1 = y0 + bounds.size.height;
            let overlap = px(OVERLAP);
            let r_y = bounds.size.height;

            let mut path = PathBuilder::fill();
            if right_side {
                let x_arc = x0 + overlap;
                let r_x = x1 - x_arc;
                path.move_to(point(x1, y1));
                path.line_to(point(x0, y1));
                path.line_to(point(x0, y0));
                path.line_to(point(x_arc, y0));
                path.cubic_bezier_to(
                    point(x1, y1),
                    point(x_arc, y0 + r_y * KAPPA),
                    point(x1 - r_x * KAPPA, y1),
                );
            } else {
                let x_arc = x1 - overlap;
                let r_x = x_arc - x0;
                path.move_to(point(x0, y1));
                path.line_to(point(x1, y1));
                path.line_to(point(x1, y0));
                path.line_to(point(x_arc, y0));
                path.cubic_bezier_to(
                    point(x0, y1),
                    point(x_arc, y0 + r_y * KAPPA),
                    point(x0 + r_x * KAPPA, y1),
                );
            }
            path.close();
            if let Ok(built) = path.build() {
                window.paint_path(built, fill);
            }
            if let Some(stroke_color) = stroke {
                let mut arc = PathBuilder::stroke(px(1.));
                if right_side {
                    let x_arc = x0 + overlap;
                    let r_x = x1 - x_arc;
                    arc.move_to(point(x_arc, y0));
                    arc.cubic_bezier_to(
                        point(x1, y1),
                        point(x_arc, y0 + r_y * KAPPA),
                        point(x1 - r_x * KAPPA, y1),
                    );
                } else {
                    let x_arc = x1 - overlap;
                    let r_x = x_arc - x0;
                    arc.move_to(point(x_arc, y0));
                    arc.cubic_bezier_to(
                        point(x0, y1),
                        point(x_arc, y0 + r_y * KAPPA),
                        point(x0 + r_x * KAPPA, y1),
                    );
                }
                if let Ok(built) = arc.build() {
                    window.paint_path(built, stroke_color);
                }
            }
        },
    )
    .absolute()
    .bottom_0()
    .w(px(RADIUS + OVERLAP))
    .h(px(RADIUS));
    if right_side {
        ear.right(px(-RADIUS)).into_any_element()
    } else {
        ear.left(px(-RADIUS)).into_any_element()
    }
}

/// Barre d'onglets du haut : l'onglet relié (36 de haut) garde cet espace
/// sous son contenu…
const STRIP_TAB_GAP: f32 = 2.;
/// Largeur minimale d'un onglet de la barre (icône et début du titre) ;
/// l'onglet actif garde aussi sa croix. Au-delà, la barre défile.
const STRIP_TAB_MIN_WIDTH: f32 = 72.;
const STRIP_ACTIVE_TAB_MIN_WIDTH: f32 = 100.;
/// macOS : bord gauche du premier bouton de la fenêtre (fermer), en points.
const MAC_WINDOW_BUTTONS_LEFT: f32 = 14.;
/// macOS : taille d'un bouton de la fenêtre, en points.
#[cfg(target_os = "macos")]
const MAC_WINDOW_BUTTON_SIZE: f32 = 14.;
/// macOS : fin des trois boutons de la fenêtre, plus une marge, en points.
const MAC_WINDOW_BUTTONS_END: f32 = MAC_WINDOW_BUTTONS_LEFT + 3. * 14. + 2. * 6. + 4.;
/// … et les autres onglets (30 de haut) celui-ci sous leur pastille : les
/// titres sont ainsi exactement à la même hauteur, actif ou non.
const STRIP_PILL_GAP: f32 = (36. - 30.) / 2. + STRIP_TAB_GAP / 2.;
/// Part de la couleur du site mêlée au cadre (onglet actif, barre d'outils,
/// favoris), en thème sombre puis clair : une teinte unie et légère.
const FRAME_TINT_DARK: f32 = 0.16;
const FRAME_TINT_LIGHT: f32 = 0.12;
/// Teinte, unie elle aussi, des onglets de fond colorés.
const TAB_TINT_INACTIVE: f32 = 0.15;

/// Fond du cadre teinté par la couleur `color` du site : assez léger pour
/// garder le contraste du thème (texte et icônes restent ceux du thème).
fn tinted_frame(base: Hsla, color: u32, dark: bool) -> Hsla {
    let alpha = if dark { FRAME_TINT_DARK } else { FRAME_TINT_LIGHT };
    base.blend(Hsla::from(rgb(color)).opacity(alpha))
}

/// Luminance approximative (0 noir, 1 blanc).
fn luminance(color: Hsla) -> f32 {
    let c = gpui::Rgba::from(color);
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// Calque d'un onglet (fond, contour) : posé sous le contenu, il ne décale rien.
/// Séparation de la barre unique, pendant qu'on la glisse.
struct MergedDivider;

/// Barre unique : place gardée pour attraper la fenêtre.
const MERGED_GRIP: f32 = 32.;
const TABS_SHARE_MIN: u8 = 20;
const TABS_SHARE_MAX: u8 = 75;

/// Largeur de l'adresse et de ses outils dans la barre unique large de
/// `room` ; `unit` : un point à l'échelle de l'interface.
fn merged_tools_width(room: f32, unit: f32, tabs_share: u8) -> Pixels {
    let share = f32::from(tabs_share.clamp(TABS_SHARE_MIN, TABS_SHARE_MAX)) / 100.;
    // Fenêtre étroite : l'adresse reste utilisable, puis au moins un onglet.
    let most = (room - 170. * unit).max(0.);
    px((room * (1. - share)).max(430. * unit).min(most))
}

/// Boutons secondaires (panneau latéral, accueil, marque-pages, historique,
/// dans cet ordre) qui tiennent en laissant `address` à l'adresse.
fn optional_buttons(width: f32, pinned: usize, address: f32) -> usize {
    // Précédent, suivant, actualiser, extensions, mode sombre, bouclier, menu : 7.
    let left = width - (7 + pinned) as f32 * 38. - address;
    (left / 38.).clamp(0., 4.) as usize
}

/// Onglets à gauche de l'encoche, parmi `count` : autant qu'il en tient à la
/// largeur qu'ils auraient en se partageant toute la place.
fn tabs_before(count: usize, left: f32, right: f32) -> usize {
    let width = ((left + right) / count.max(1) as f32).clamp(STRIP_ACTIVE_TAB_MIN_WIDTH, 140.);
    ((left.max(0.) / width) as usize).min(count)
}

fn tab_layer() -> Div {
    div().absolute().top_0().left_0().size_full()
}

/// Convertit un rectangle en pixels logiques (repère de la fenêtre) en
/// pixels physiques, l'unité du moteur.
pub(crate) fn to_physical(bounds: Bounds<Pixels>, scale: f32) -> Rect {
    let left = (f32::from(bounds.origin.x) * scale).round();
    let top = (f32::from(bounds.origin.y) * scale).round();
    let right = (f32::from(bounds.origin.x + bounds.size.width) * scale).round();
    let bottom = (f32::from(bounds.origin.y + bounds.size.height) * scale).round();
    Rect {
        x: left as i32,
        y: top as i32,
        width: (right - left).max(0.) as u32,
        height: (bottom - top).max(0.) as u32,
    }
}

impl Browser {
    pub(super) fn render_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        // Fin d'un glisser-déposer d'onglet(s)/groupe hors de la barre locale :
        // on le dépose dans une autre fenêtre TitanFox survolée ou on le détache
        // dans une nouvelle fenêtre à l'endroit où l'utilisateur l'a lâché.
        if !cx.has_active_drag()
            && let Some(payload) = self.dragging_payload.borrow_mut().take()
        {
            let dropped_outside = self.tab_drop.take().is_none() && !self.is_app();
            if dropped_outside {
                let cursor = crate::platform::cursor_position();
                cx.defer_in(window, move |this, window, cx| {
                    this.finish_external_drag(payload, cursor, window, cx);
                });
            }
        }
        let theme = Theme::get(cx);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.frame_color(cx))
            .text_color(theme.on_surface)
            .body_medium();
        // Dessinés après le reste : panneaux flottants et dialogues.
        let mut layers: Vec<AnyElement> = Vec::new();
        layers.extend(self.render_suggestions(window, cx));
        if self.shows_web_content() {
            layers.extend(self.render_permission_prompt(window, cx));
        }
        layers.extend(self.render_overlay(window, cx));
        layers.extend(self.render_hover_card(window, cx));
        layers.extend(self.render_page_dialog(cx).map(IntoElement::into_any_element));
        layers.extend(self.render_rename_bookmark_dialog(cx).map(IntoElement::into_any_element));
        layers.extend(self.render_media_session_dialog(cx).map(IntoElement::into_any_element));
        layers.extend(self.render_install_dialog(window, cx).map(IntoElement::into_any_element));
        layers.extend(self.render_update_toast(window, cx));
        layers.extend(self.render_edge_prompt(window, cx));
        layers.extend(self.render_popup_notice(window, cx));
        layers.extend(self.render_capture(window, cx));
        layers.extend(self.render_aloud(window, cx));
        layers.extend(self.render_toast(window, cx));
        layers.extend(self.render_password_layers(window, cx));
        layers.extend(self.render_form_layers(window, cx));

        let mut root = root.id("window-root").on_drag_move::<DraggedTab>(cx.listener(|this, _, _, cx| {
            if this.tab_drop.is_none() {
                this.update_external_drag_hover(cx);
            } else {
                this.clear_external_drag_hovers(cx);
            }
        }));
        // Plein écran : la page seule ; avec F11, une fine bande en haut
        // révèle les barres quand la souris l'atteint.
        match self.fullscreen {
            Some(Fullscreen::Page) => {
                return root.children(self.edge_guard(window)).child(self.render_content(false, window, cx)).children(layers);
            },
            Some(Fullscreen::Browser) if !self.chrome_revealed => {
                let strip = self.edge_guard(window).unwrap_or_else(|| div().h(px(3.)));
                let reveal = strip.id("fullscreen-reveal").w_full().flex_none().on_hover(cx.listener(
                    |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.chrome_revealed = true;
                            cx.notify();
                        }
                    },
                ));
                return root.child(reveal).child(self.render_content(false, window, cx)).children(layers);
            },
            // Barres révélées : elles se cachent quand la souris retourne sur
            // la page (fenêtre du moteur, hors de celle du shell).
            Some(Fullscreen::Browser) => {
                root = root.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !*hovered && this.overlay.is_none() {
                        this.chrome_revealed = false;
                        cx.notify();
                    }
                }));
            },
            None => {},
        }

        if let Mode::App(_) = &self.mode {
            let strip = (self.tabs.len() > 1).then(|| self.render_tab_strip_compact(cx));
            return root
                .child(self.render_app_bar(window, cx))
                .children(strip)
                .child(self.render_content(false, window, cx))
                .children(layers);
        }
        let bar = self.bar_visible().then(|| self.render_bookmarks_bar(window, cx));
        let side_vis = self.side_panel_visibility();
        let side_placement = self.settings().side_panel_placement;
        let show_side_rail = side_vis != SidePanelVisibility::Hidden;
        let show_side_push = side_vis == SidePanelVisibility::Open && side_placement == SidePanelPlacement::Push;
        let show_side_overlay = side_vis == SidePanelVisibility::Open && side_placement == SidePanelPlacement::Overlay;

        let side_rail = show_side_rail.then(|| self.render_side_panel_rail(cx));
        let side_push = show_side_push.then(|| self.render_side_panel_drawer(window, cx));
        let side_overlay = show_side_overlay.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(super::side_panel::SIDE_RAIL_WIDTH))
                .child(self.render_side_panel_drawer(window, cx))
        });

        let root = match self.settings().tab_layout {
            TabLayout::Horizontal => root
                .map(|root| {
                    if self.edge.shown {
                        let root = root.child(self.render_edge_bar(window, cx));
                        // Sans la barre unique, l'adresse garde sa ligne, sous les onglets.
                        if self.settings().tabs_in_toolbar { root } else { root.child(self.render_toolbar(None, window, cx)) }
                    } else if self.settings().tabs_in_toolbar {
                        root.child(self.render_merged_bar(window, cx))
                    } else {
                        root.child(self.render_tab_strip(window, cx)).child(self.render_toolbar(None, window, cx))
                    }
                })
                .children(bar)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .children(side_rail)
                        .children(side_push)
                        .child(self.render_content(show_side_rail || show_side_push, window, cx))
                        .children(side_overlay),
                ),
            TabLayout::Vertical => root
                .child(if self.edge.shown { self.render_edge_bar(window, cx) } else { self.render_toolbar(None, window, cx) })
                .children(bar).child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(side_rail)
                    .children(side_push)
                    .child(self.render_rail(cx))
                    .child(self.render_content(true, window, cx))
                    .children(side_overlay),
            ),
        };
        root.children(layers)
    }

    /// Fond du cadre (onglet actif, barre d'outils, favoris) : la couleur du
    /// thème, légèrement teintée par celle du site actif quand l'option
    /// « Colorer les onglets selon la page » est active.
    pub(super) fn frame_color(&self, cx: &App) -> Hsla {
        let theme = Theme::get(cx);
        let color = self
            .settings()
            .tab_theme_color
            .then(|| self.tabs.get(self.active).and_then(|tab| self.resolved_tab_color(tab)))
            .flatten();
        match color {
            Some(color) => tinted_frame(theme.surface_container, color, theme.dark),
            None => theme.surface_container,
        }
    }

    // --- Onglets ---------------------------------------------------------

    pub(super) fn tab_icon(tab: &Tab, theme: &Theme, active: bool, tint_color: Option<gpui::Hsla>) -> AnyElement {
        let color = tint_color.unwrap_or(if active { theme.on_secondary_container } else { theme.on_surface_variant });
        let size = ic(16.);
        if tab.loading {
            // Rotation menée par la fenêtre elle-même : l'icône est dessinée
            // une fois puis tourne sans reconstruire toute l'interface à
            // chaque image (ce que faisait une animation de la vue).
            return icon(Icon::Progress, size, tint_color.unwrap_or(theme.primary))
                .with_timed_transformation(gpui::TimedTransformation::rotation(
                    Duration::from_millis(900),
                    Transformation::default(),
                ))
                .into_any_element();
        }
        if let (TabContent::Web, Some(favicon), None) = (&tab.content, &tab.favicon, &tab.crashed) {
            let image = img(favicon.clone()).size(size).flex_none();
            return if tab.hibernated && !active { image.opacity(0.6).into_any_element() } else { image.into_any_element() };
        }
        let glyph = match &tab.content {
            TabContent::Page(InternalPage::NewTab) => Icon::Tab,
            TabContent::Page(InternalPage::History) => Icon::History,
            TabContent::Page(InternalPage::Bookmarks) => Icon::Bookmarks,
            TabContent::Page(InternalPage::Settings) => Icon::Settings,
            TabContent::Page(InternalPage::Updates) => Icon::NewReleases,
            TabContent::Page(InternalPage::Downloads) => Icon::Download,
            TabContent::Page(InternalPage::Extensions) => Icon::Extension,
            TabContent::Page(InternalPage::SyncedTabs) => Icon::Cloud,
            TabContent::Page(InternalPage::Passwords) => Icon::Key,
            TabContent::Page(InternalPage::Autofill) => Icon::CreditCard,
            TabContent::Page(InternalPage::ReadingList) => Icon::Later,
            TabContent::Web if tab.crashed.is_some() => Icon::Error,
            TabContent::Web if tab.hibernated => Icon::Bedtime,
            TabContent::Web => Icon::Public,
        };
        icon(glyph, size, color).into_any_element()
    }

    /// Trait d'insertion bleu (pour un glisser-déposer local ou venant d'une autre fenêtre).
    fn drop_line(theme: &Theme, vertical: bool, after: bool) -> Div {
        let line = div().absolute().rounded_full().bg(theme.primary);
        if vertical {
            let line = line.left(sp(4.)).right(sp(4.)).h(px(3.));
            if after { line.bottom(px(-2.)) } else { line.top(px(-2.)) }
        } else {
            let line = line.top(sp(6.)).bottom(sp(6.)).w(px(3.));
            if after { line.right(px(-3.)) } else { line.left(px(-3.)) }
        }
    }

    /// Pastille d'en-tête d'un groupe d'onglets (clic gauche = replier/déplier,
    /// clic droit = éditeur nom/couleur/actions, glisser = déplacer le groupe entier).
    fn render_group_header(
        &self,
        gid: GroupId,
        first_index: usize,
        place: TabPlace,
        is_last_visible: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let Some(group) = self.group(gid) else {
            return div().id(("group-missing", gid));
        };
        let swatch = group.color.swatch(theme.dark);
        let on_swatch = group.color.on_swatch(theme.dark);
        let title = group.title.trim().to_owned();
        let tab_count = self.group_tab_count(gid);
        let collapsed = group.collapsed;
        let vertical = matches!(place, TabPlace::Rail | TabPlace::RailCompact);
        let compact = place == TabPlace::RailCompact;

        let active_drop = self.tab_drop.filter(|_| cx.has_active_drag()).or(self.external_tab_drop);
        let drop_into = active_drop == Some(TabDrop::IntoGroup(gid));
        let marker = match active_drop {
            Some(TabDrop::At(at)) if at == first_index => Some(false),
            Some(TabDrop::At(at)) if is_last_visible && at == self.tabs.len() => Some(true),
            _ => None,
        };
        let line = marker.map(|after| Self::drop_line(&theme, vertical, after));

        let label_text = if !title.is_empty() {
            if collapsed { format!("{title} ({tab_count})") } else { title.clone() }
        } else if collapsed {
            tab_count.to_string()
        } else {
            String::new()
        };

        let mut chip = div()
            .h(sp(24.))
            .flex()
            .items_center()
            .justify_center()
            .gap(sp(4.))
            .rounded(shape::SMALL)
            .bg(swatch)
            .text_color(on_swatch)
            .label_medium()
            .when(drop_into, |s| s.border_2().border_color(theme.on_surface));

        if compact {
            chip = chip.w(sp(28.)).child(if collapsed {
                tab_count.to_string()
            } else {
                title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "•".into())
            });
        } else if label_text.is_empty() {
            chip = chip.size(sp(18.)).rounded_full();
        } else {
            chip = chip.px(sp(8.)).max_w(sp(140.)).child(div().min_w_0().truncate().child(label_text));
        }

        let drag_title = if !title.is_empty() {
            title.clone()
        } else {
            format!("Groupe {}", group.color.label().to_lowercase())
        };
        let dragged = DraggedTab {
            payload: DragPayload::Group(gid),
            title: drag_title.clone().into(),
            count: tab_count,
            group_color: Some(group.color),
            favicon: None,
            vertical,
        };
        let slots = self.tab_slot_bounds.clone();
        let tip = if collapsed {
            format!("{drag_title} ({tab_count}) — clic : déplier · clic droit : modifier")
        } else {
            format!("{drag_title} — clic : replier · clic droit : modifier")
        };

        let rail = vertical;
        let outer = div()
            .id(("tab-group", gid))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.scroll_tabs(rail, event, window, cx);
            }))
            .relative()
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .children(line)
            .tooltip(crate::ui::tooltip(tip))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_group_collapsed(gid, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_group_editor(gid, event.position, window, cx);
                }),
            )
            .on_drag(dragged, {
                let dragging = self.dragging_payload.clone();
                move |tab: &DraggedTab, _, _, cx| {
                    *dragging.borrow_mut() = Some(tab.payload.clone());
                    cx.new(|_| TabDragPreview(tab.clone()))
                }
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                let position = event.event.position;
                if !event.bounds.contains(&position) {
                    return;
                }
                let drop = match &event.drag(cx).payload {
                    DragPayload::Group(_) => {
                        let center = event.bounds.center();
                        let after = if vertical { position.y > center.y } else { position.x > center.x };
                        let at = if after {
                            this.group_range(gid).map_or(this.tabs.len(), |(_, last)| last + 1)
                        } else {
                            this.group_range(gid).map_or(first_index, |(first, _)| first)
                        };
                        TabDrop::At(at)
                    },
                    DragPayload::Tabs(_) => TabDrop::IntoGroup(gid),
                };
                if this.tab_drop != Some(drop) {
                    this.tab_drop = Some(drop);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                this.drop_payload(dragged.payload.clone(), cx);
            }))
            .child(chip)
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _, _| {
                        slots.borrow_mut().push(TabSlotRect {
                            index: first_index,
                            group_header: Some(gid),
                            bounds,
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        match place {
            TabPlace::Strip { fill_height } => {
                // Pastille de 24 centrée sur la ligne de texte des onglets.
                let outer = outer.pl(sp(4.)).pr(sp(2.)).pb(sp(STRIP_PILL_GAP + 3.));
                if fill_height { outer.h_full().items_end() } else { outer.h(sp(36.)).items_end() }
            },
            TabPlace::Merged => outer.h_full().px(sp(2.)),
            TabPlace::Rail => outer.w_full().h(sp(30.)).px(sp(4.)),
            TabPlace::RailCompact => outer.w(sp(40.)).h(sp(30.)).justify_center(),
        }
    }

    /// Un onglet. Son élément extérieur reçoit clics et glisser-déposer ;
    /// la pastille visible est à l'intérieur. Fenêtre agrandie ou plein
    /// écran, l'élément extérieur monte jusqu'au bord de l'écran : la souris
    /// plaquée en haut survole et clique l'onglet (comme dans Chrome).
    fn render_tab(
        &self,
        index: usize,
        place: TabPlace,
        is_last_visible: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let tab = &self.tabs[index];
        let id = tab.id;
        let active = index == self.active;
        let multi_selected = self.is_multi_selected(id);
        let compact = place == TabPlace::RailCompact;
        let vertical = matches!(place, TabPlace::Rail | TabPlace::RailCompact);
        let connected = active && matches!(place, TabPlace::Strip { .. });

        let page_color = self.settings().tab_theme_color.then(|| self.resolved_tab_color(tab)).flatten();
        let page_lum = page_color.map(|c| luminance(rgb(c).into()));
        let page_fg: Option<Hsla> = page_lum.map(|lum| {
            if connected {
                // Onglet relié : posé sur le cadre à peine teinté, il garde le
                // texte du thème.
                theme.on_surface
            } else if lum > 0.5 {
                rgb(0x14171D).into()
            } else {
                gpui::white()
            }
        });
        let content: Hsla = if active {
            page_fg.unwrap_or(theme.on_surface)
        } else if multi_selected {
            theme.on_secondary_container
        } else {
            theme.on_surface_variant
        };
        // Un onglet en veille est estompé.
        let content = if tab.hibernated && !active { content.opacity(0.6) } else { content };
        let hover = match page_color {
            Some(c) if !active => Hsla::from(rgb(c)).opacity(0.34),
            _ => theme.hover(content),
        };
        let group_name = SharedString::from(format!("tab-{id}"));
        let group_swatch = tab.group.and_then(|gid| self.group(gid)).map(|g| g.color.swatch(theme.dark));

        // Le texte et l'icône restent exactement au même endroit, onglet actif
        // ou non : fonds et contours sont des calques posés sous le contenu
        // (aucune bordure ne décale la mise en page) et, dans la barre du
        // haut, l'onglet relié (plus haut) garde son contenu à la hauteur de
        // celui des autres onglets (voir `STRIP_TAB_GAP`).
        let mut pill = div()
            .relative()
            .w_full()
            .h(if connected { sp(36.) } else if !vertical { sp(30.) } else { sp(32.) })
            .flex()
            .items_center()
            .gap(sp(8.))
            .text_color(content);

        if connected {
            // Onglet actif horizontal relié à la barre d'outils : coins arrondis en haut,
            // bord bas plat fusionné avec deux courbes concaves (oreilles). Il prend la
            // couleur du cadre, teinte unie partagée avec la barre d'outils et les favoris.
            let frame = self.frame_color(cx);
            let outline = if multi_selected { theme.primary } else { theme.outline_variant.opacity(0.45) };
            let radius = px(10.);
            pill = pill
                .pb(sp(STRIP_TAB_GAP))
                .rounded_t(radius)
                .bg(frame)
                .child(tab_layer().rounded_t(radius).border_t_1().border_l_1().border_r_1().border_color(outline))
                .child(tab_bottom_ear(false, frame, Some(outline)))
                .child(tab_bottom_ear(true, frame, Some(outline)));
        } else if active {
            let bg: Hsla = page_color.map_or(theme.secondary_container, |c| rgb(c).into());
            let outline = if multi_selected {
                theme.primary
            } else if let Some(lum) = page_lum {
                if lum > 0.56 {
                    Hsla::from(rgb(0x14171D)).opacity(0.45)
                } else {
                    gpui::white().opacity(0.65)
                }
            } else {
                theme.primary.opacity(0.55)
            };
            pill = pill
                .rounded(shape::MEDIUM)
                .bg(bg)
                .shadow_xs()
                .child(tab_layer().rounded(shape::MEDIUM).border_1().border_color(outline));
        } else if multi_selected {
            pill = pill
                .rounded(shape::MEDIUM)
                .bg(theme.secondary_container.opacity(0.55))
                .child(tab_layer().rounded(shape::MEDIUM).border_1().border_color(theme.primary.opacity(0.75)));
        } else if let Some(c) = page_color {
            // Onglet de fond teinté : la couleur du site, unie et légère.
            pill = pill
                .rounded(shape::MEDIUM)
                .bg(Hsla::from(rgb(c)).opacity(TAB_TINT_INACTIVE))
                .group_hover(group_name.clone(), move |style| style.bg(hover));
        } else {
            pill = pill
                .rounded(shape::MEDIUM)
                .group_hover(group_name.clone(), move |style| style.bg(hover));
        }
        pill = pill.child(Self::tab_icon(tab, &theme, active, active.then_some(page_fg).flatten()));
        pill = pill.children(self.split_mark(id, &theme));
        if let Some(swatch) = group_swatch {
            let accent = if vertical {
                div().absolute().top(px(5.)).bottom(px(5.)).left(px(0.)).w(px(3.)).rounded_full().bg(swatch)
            } else if connected {
                // En mode connecté, la barre du groupe se place en haut pour garder le bas fusionné.
                div().absolute().left(px(8.)).right(px(8.)).top(px(0.)).h(px(2.5)).rounded_full().bg(swatch)
            } else {
                div().absolute().left(px(4.)).right(px(4.)).bottom(px(0.)).h(px(2.5)).rounded_full().bg(swatch)
            };
            pill = pill.child(accent);
        }
        let sound = (tab.audible || tab.muted).then(|| {
            let (glyph, tip) = if tab.muted {
                (Icon::VolumeOff, "Rétablir le son de l'onglet")
            } else {
                (Icon::VolumeUp, "Couper le son de l'onglet")
            };
            let sound_hover = theme.pressed(content);
            div()
                .id(("tab-sound", id))
                .size(sp(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .hover(move |style| style.bg(sound_hover))
                .tooltip(crate::ui::tooltip(tip))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_mute(id, cx);
                }))
                .child(icon(glyph, ic(14.), if tab.muted { theme.error } else { content }))
        });
        if compact {
            pill = pill.justify_center();
            // Rail réduit aux icônes : le haut-parleur se pose dans un coin.
            if let Some(sound) = sound {
                pill = pill.child(div().absolute().top(px(-2.)).right(px(-2.)).child(sound));
            }
        } else {
            let close_hover = theme.pressed(content);
            // Croix au survol seulement (réglable) : sinon, le titre va jusqu'au bout de l'onglet.
            // De part et d'autre de l'encoche, la place revient au titre.
            let show_close = !(self.settings().tab_close_on_hover || self.edge.shown) || self.hover_cards.hovered == Some(id);
            pill = pill
                .px(sp(10.))
                .child(div().flex_1().min_w_0().truncate().label_large().child(tab.display_title()))
                .children(sound)
                .when(show_close, |pill| pill.child(
                    div()
                        .id(("tab-close", id))
                        .size(sp(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .hover(move |style| style.bg(close_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.hide_hover_card(cx);
                            this.close_tab_id(id, window, cx);
                        }))
                        .child(icon(Icon::Close, ic(14.), content)),
                ));
        }

        let drag_ids = self.effective_selected_ids(id);
        let drag_count = drag_ids.len();
        let dragged = DraggedTab {
            payload: DragPayload::Tabs(drag_ids),
            title: tab.display_title().into(),
            count: drag_count,
            group_color: None,
            favicon: tab.favicon.clone(),
            vertical,
        };
        // Trait d'insertion : là où tombera l'onglet glissé (local ou depuis une autre fenêtre).
        let count = self.tabs.len();
        let active_drop = self.tab_drop.filter(|_| cx.has_active_drag()).or(self.external_tab_drop);
        let is_group_first = tab.group.is_some()
            && index.checked_sub(1).and_then(|i| self.tabs[i].group) != tab.group;
        let marker = match active_drop {
            Some(TabDrop::At(at)) if at == index && !is_group_first => Some(false),
            Some(TabDrop::At(at)) if is_last_visible && at == count => Some(true),
            _ => None,
        };
        let line = marker.map(|after| Self::drop_line(&theme, vertical, after));
        let slots = self.tab_slot_bounds.clone();

        let rail = vertical;
        let outer = div()
            .id(("tab", id))
            .group(group_name)
            .relative()
            .children(line)
            .occlude()
            // L'onglet masque la barre sous lui (clics, et sous Windows zone
            // de déplacement de la fenêtre), molette comprise : il la fait
            // défiler lui-même.
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.scroll_tabs(rail, event, window, cx);
            }))
            .flex()
            .items_center()
            // Carte d'aperçu immédiate (réglable), ou infobulle du titre.
            .when(self.settings().tab_hover == crate::settings::TabHover::Tooltip, |tab_el| {
                tab_el.tooltip(crate::ui::tooltip(tab.display_title()))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| this.on_tab_hover(id, *hovered, window, cx)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.hide_hover_card(cx);
                this.on_tab_click(id, event.modifiers(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab_id(id, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !this.is_multi_selected(id) {
                        this.clear_tab_selection();
                    }
                    this.open_overlay(OverlayKind::Tab(id), event.position, Anchor::TopLeft, cx);
                }),
            )
            // Glisser-déposer : réorganise dans la barre, fusionne dans une autre
            // fenêtre TitanFox ou ouvre une nouvelle fenêtre si lâché à l'extérieur.
            .on_drag(dragged, {
                let dragging = self.dragging_payload.clone();
                move |tab: &DraggedTab, _, _, cx| {
                    *dragging.borrow_mut() = Some(tab.payload.clone());
                    cx.new(|_| TabDragPreview(tab.clone()))
                }
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                let position = event.event.position;
                if !event.bounds.contains(&position) {
                    return;
                }
                let Some(target) = this.index_of(id) else { return };
                let center = event.bounds.center();
                let after = if vertical { position.y > center.y } else { position.x > center.x };
                let at = if after { target + 1 } else { target };
                let drop = TabDrop::At(at);
                if this.tab_drop != Some(drop) {
                    this.tab_drop = Some(drop);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                this.drop_payload(dragged.payload.clone(), cx);
            }))
            .child(pill)
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _, _| {
                        slots.borrow_mut().push(TabSlotRect { index, group_header: None, bounds });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        match place {
            TabPlace::Strip { fill_height } => {
                // Au-delà, la barre défile plutôt que d'écraser les onglets.
                let min_width = if active { STRIP_ACTIVE_TAB_MIN_WIDTH } else { STRIP_TAB_MIN_WIDTH };
                let outer = outer
                    .flex_1()
                    .min_w(sp(min_width))
                    .max_w(sp(232.))
                    .items_end()
                    .when(!active, |s| s.pb(sp(STRIP_PILL_GAP)));
                if fill_height { outer.h_full() } else { outer.h(sp(36.)) }
            },
            TabPlace::Merged => {
                let min_width = if active { STRIP_ACTIVE_TAB_MIN_WIDTH } else { STRIP_TAB_MIN_WIDTH };
                outer.flex_1().min_w(sp(min_width)).max_w(sp(232.)).h_full()
            },
            TabPlace::Rail => outer.w_full().h(sp(40.)).flex_none(),
            TabPlace::RailCompact => outer.w(sp(40.)).h(sp(40.)).flex_none(),
        }
    }

    /// Construit la liste ordonnée des en-têtes de groupes et des onglets visibles.
    fn render_tab_items(&self, place: TabPlace, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.tab_slot_bounds.borrow_mut().clear();
        // Repère le dernier élément visible (pour afficher le trait de fin de barre).
        let mut last_visible_index = None;
        for i in 0..self.tabs.len() {
            let group = self.tabs[i].group;
            let prev = i.checked_sub(1).and_then(|p| self.tabs[p].group);
            if group.is_some() && group != prev {
                last_visible_index = Some((i, true));
            }
            if !self.is_tab_collapsed(i) {
                last_visible_index = Some((i, false));
            }
        }
        let mut items = Vec::with_capacity(self.tabs.len() + self.groups.len());
        for index in 0..self.tabs.len() {
            let tab_group = self.tabs[index].group;
            let prev_group = index.checked_sub(1).and_then(|i| self.tabs[i].group);
            if let Some(gid) = tab_group
                && prev_group != Some(gid)
            {
                let is_last = last_visible_index == Some((index, true));
                items.push(self.render_group_header(gid, index, place, is_last, cx).into_any_element());
            }
            if self.is_tab_collapsed(index) {
                continue;
            }
            let is_last = last_visible_index == Some((index, false));
            items.push(self.render_tab(index, place, is_last, cx).into_any_element());
        }
        items
    }

    /// Molette sur un onglet : fait défiler la barre d'onglets (de côté,
    /// quelle que soit la molette) ou la colonne d'onglets (`rail`).
    fn scroll_tabs(&mut self, rail: bool, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let handle = if rail { &self.tab_rail_scroll } else { &self.tab_strip_scroll };
        let (max, mut offset) = (handle.max_offset(), handle.offset());
        if rail {
            offset.y = (offset.y + delta.y).clamp(-max.y, px(0.));
        } else {
            let amount = if delta.x.abs() > delta.y.abs() { delta.x } else { delta.y };
            offset.x = (offset.x + amount).clamp(-max.x, px(0.));
        }
        if offset != handle.offset() {
            handle.set_offset(offset);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Flèche ‹ ou › de la barre d'onglets qui déborde : la fait défiler
    /// d'environ une largeur.
    fn page_tab_strip(&mut self, forward: bool, cx: &mut Context<Self>) {
        let handle = &self.tab_strip_scroll;
        let (max, mut offset) = (handle.max_offset(), handle.offset());
        let step = (handle.bounds().size.width * 0.8).max(px(120.));
        offset.x = if forward { offset.x - step } else { offset.x + step }.clamp(-max.x, px(0.));
        handle.set_offset(offset);
        cx.notify();
    }

    /// Place de l'onglet actif parmi les éléments de la barre (en-têtes de
    /// groupes compris), dans l'ordre de [`Self::render_tab_items`].
    fn active_tab_item(&self) -> Option<usize> {
        let mut item = 0;
        for index in 0..self.tabs.len() {
            let group = self.tabs[index].group;
            let prev = index.checked_sub(1).and_then(|i| self.tabs[i].group);
            if group.is_some() && group != prev {
                item += 1;
            }
            if self.is_tab_collapsed(index) {
                continue;
            }
            if index == self.active {
                return Some(item);
            }
            item += 1;
        }
        None
    }

    /// Onglet glissé hors des onglets : sur la barre, il ira à la fin ;
    /// ailleurs, le trait disparaît.
    fn tab_area_drag_move(&mut self, event: &DragMoveEvent<DraggedTab>, _: &mut Window, cx: &mut Context<Self>) {
        let inside = event.bounds.contains(&event.event.position);
        let wanted = match (inside, self.tab_drop) {
            (false, _) => None,
            (true, None) => Some(TabDrop::At(self.tabs.len())),
            (true, current) => current,
        };
        if self.tab_drop != wanted {
            self.tab_drop = wanted;
            cx.notify();
        }
    }

    /// Fenêtre agrandie ou en plein écran : la barre d'onglets touche le
    /// haut de l'écran.
    fn touches_screen_top(window: &Window) -> bool {
        window.is_maximized() || window.is_fullscreen()
    }

    fn render_tab_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let receiving_external = self.external_tab_drop.is_some();
        div()
            .h(sp(42.))
            .w_full()
            .flex_none()
            .flex()
            .items_end()
            .bg(if receiving_external { theme.primary.opacity(0.08) } else { theme.surface_container_low })
            .window_control_area(WindowControlArea::Drag)
            .map(|bar| self.title_bar_gestures(bar))
            .child(self.render_tab_list(false, window, cx).pl(Self::title_bar_start(window, sp(6.))))
            // Toujours un peu de place pour attraper la fenêtre.
            .child(div().w(sp(40.)).flex_none())
            .child(self.window_controls(&theme, window, sp(42.)))
    }

    /// Barre unique : adresse et outils d'un côté, onglets de l'autre, avec
    /// une séparation à glisser pour partager la largeur.
    fn render_merged_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let start = Self::title_bar_start(window, sp(4.));
        let controls = if cfg!(windows) { px(3. * 46.) } else { px(0.) };
        let room = (window.viewport_size().width - start - sp(MERGED_GRIP) - controls).max(px(1.));
        let row = div()
            .h(sp(48.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .pl(start)
            .bg(self.frame_color(cx))
            .window_control_area(WindowControlArea::Drag)
            .map(|bar| self.title_bar_gestures(bar));
        // Toujours un peu de place pour attraper la fenêtre.
        self.merged_halves(row, start, room, window, cx)
            .child(div().w(sp(MERGED_GRIP)).flex_none())
            .child(self.window_controls(&theme, window, sp(48.)))
    }

    /// Adresse et onglets dans `row`, qui leur laisse `room` à partir de `start`.
    pub(super) fn merged_halves(&mut self, row: Div, start: Pixels, room: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let tools_width = merged_tools_width(f32::from(room), f32::from(sp(1.)), self.settings().tabs_share);
        let hover = theme.primary.opacity(0.5);
        let divider = div()
            .id("merged-divider")
            .occlude()
            .w(sp(9.))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .group("merged-divider")
            .tooltip(crate::ui::tooltip("Glisser pour partager la largeur · double-clic : moitié-moitié"))
            .on_drag(MergedDivider, |_, _, _, cx| cx.new(|_| gpui::Empty))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.update_settings(cx, |s| s.tabs_share = 50);
                }
            }))
            .child(
                div()
                    .w(px(2.))
                    .h(sp(22.))
                    .rounded_full()
                    .bg(theme.outline_variant)
                    .group_hover("merged-divider", move |style| style.bg(hover)),
            );
        let tools = self.render_toolbar(Some(tools_width), window, cx);
        let tabs = self.render_tab_list(true, window, cx);
        let row = row
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<MergedDivider>, _, cx| {
                this.drag_merged_divider(start, room, event.event.position.x, cx);
            }));
        match self.settings().tabs_side {
            TabsSide::Right => row.child(tools).child(divider).child(tabs),
            TabsSide::Left => row.child(tabs).child(divider).child(tools),
        }
    }

    /// Séparation de la barre unique en cours de glissement. Un vrai
    /// glisser : le mouvement est suivi même au-dessus des boutons.
    fn drag_merged_divider(&mut self, start: Pixels, room: Pixels, x: Pixels, cx: &mut Context<Self>) {
        let before = ((x - start) / room * 100.).clamp(0., 100.);
        let share = match self.settings().tabs_side {
            TabsSide::Left => before,
            TabsSide::Right => 100. - before,
        };
        let share = (share.round() as u8).clamp(TABS_SHARE_MIN, TABS_SHARE_MAX);
        if share != self.settings().tabs_share {
            self.update_settings(cx, |s| s.tabs_share = share);
        }
    }

    /// Les onglets, le bouton « + », les flèches et celui des fenêtres.
    /// `merged` : dans la barre unique, centrés au lieu d'être posés en bas.
    pub(super) fn render_tab_list(&mut self, merged: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let fill_height = Self::touches_screen_top(window);
        let tabs = self.render_tab_items(if merged { TabPlace::Merged } else { TabPlace::Strip { fill_height } }, cx);
        self.tab_list(tabs, 0, merged, window, cx)
    }

    /// Onglets de part et d'autre de l'encoche (bord à bord sans barre
    /// unique) : les premiers à gauche, sur `left` points ; les suivants à
    /// droite, sur `right`, où ils défilent s'ils débordent.
    pub(super) fn render_tabs_around(&mut self, left: Pixels, right: Pixels, window: &mut Window, cx: &mut Context<Self>) -> (Div, Div) {
        let half = |width: Pixels| div().w(width).h_full().flex_none().flex().items_center().overflow_hidden();
        let mut before = self.render_tab_items(TabPlace::Merged, cx);
        let unit = f32::from(sp(1.));
        let button = sp(36. + 4.);
        let count = tabs_before(before.len(), f32::from(left - button) / unit, f32::from(right - button) / unit);
        let after = before.split_off(count);
        let all = after.is_empty();
        let start = div()
            .id("tab-strip-start")
            .size_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(sp(4.))
            .on_drag_move(cx.listener(Self::tab_area_drag_move))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| this.drop_payload(dragged.payload.clone(), cx)))
            .children(self.render_windows_button(cx).map(|button| div().h(sp(36.)).flex_none().flex().items_center().child(button)))
            .children(before)
            .when(all, |s| s.child(self.new_tab_button(true, false, cx)));
        let end = half(right);
        (half(left).child(start), if all { end } else { end.child(self.tab_list(after, count, true, window, cx)) })
    }

    /// Bouton « + » ; voir [`Self::render_tab_list`].
    fn new_tab_button(&self, merged: bool, fill_height: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let hover = theme.hover(theme.on_surface_variant);
        let button = div()
            .id("new-tab")
            .group("new-tab")
            .occlude()
            .w(sp(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .tooltip(crate::ui::tooltip(self.with_keys("Nouvel onglet", Shortcut::NewTab)))
            .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)))
            .child(
                div()
                    .size(sp(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .group_hover("new-tab", move |style| style.bg(hover))
                    .child(icon(Icon::Add, ic(20.), theme.on_surface_variant)),
            );
        // Bouton de 32 centré sur la ligne de texte des onglets.
        let gap = sp(36. - (36. - STRIP_TAB_GAP) / 2. - 16.);
        if merged {
            button.h_full()
        } else if fill_height {
            button.h_full().items_end().pb(gap)
        } else {
            button.h(sp(36.)).items_end().pb(gap)
        }
    }

    /// Barre d'onglets faite de `tabs` ; les `before` premiers sont ailleurs.
    fn tab_list(&mut self, tabs: Vec<AnyElement>, before: usize, merged: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let fill_height = Self::touches_screen_top(window);
        // Trop d'onglets pour la largeur : ils défilent (molette ou pavé
        // tactile) au lieu de passer sous les boutons de la fenêtre, et le
        // bouton « + » reste visible à droite.
        let overflowing = self.tab_strip_scroll.max_offset().x > px(0.5);
        // Les flèches qui apparaissent peuvent pousser l'onglet actif hors de la vue.
        let revealed = Some((self.tabs[self.active].id, overflowing));
        if self.tab_strip_revealed.get() != revealed
            && let Some(item) = self.active_tab_item()
        {
            if let Some(item) = item.checked_sub(before) {
                self.tab_strip_scroll.scroll_to_item(item);
            }
            self.tab_strip_revealed.set(revealed);
        }
        let scroll = self.tab_strip_scroll.clone();
        let entity = cx.entity().downgrade();
        let scroller = div()
            .id("tab-strip-scroll")
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .map(|s| if merged { s.items_center().gap(sp(4.)) } else { s.items_end().gap(sp(6.)) })
            .overflow_x_scroll()
            .track_scroll(&self.tab_strip_scroll)
            .children(tabs)
            .when(!overflowing, |s| s.child(self.new_tab_button(merged, fill_height, cx)))
            // Le débordement se connaît après la mise en page : s'il change,
            // la barre est redessinée (le « + » change de place).
            .child(
                canvas(
                    move |_, window, _| {
                        if (scroll.max_offset().x > px(0.5)) != overflowing
                            && let Some(entity) = entity.upgrade()
                        {
                            window.on_next_frame(move |_, cx| entity.update(cx, |_, cx| cx.notify()));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            );
        // Flèches aux deux bouts quand la barre déborde (aussi sans molette).
        let offset = self.tab_strip_scroll.offset().x;
        let max = self.tab_strip_scroll.max_offset().x;
        let arrow = |id: &'static str, glyph: Icon, enabled: bool, forward: bool, cx: &mut Context<Self>| {
            let button = if enabled {
                icon_button(id, glyph, &theme)
                    .occlude()
                    .on_click(cx.listener(move |this, _, _, cx| this.page_tab_strip(forward, cx)))
                    .into_any_element()
            } else {
                crate::ui::icon_button_disabled(glyph, &theme).into_any_element()
            };
            div().h(sp(36.)).flex_none().flex().items_center().when(!merged, |s| s.mb(sp(3.))).child(button)
        };
        let back_arrow = overflowing.then(|| arrow("tabs-scroll-back", Icon::ChevronLeft, offset < px(-0.5), false, cx));
        let forward_arrow =
            overflowing.then(|| arrow("tabs-scroll-forward", Icon::ChevronRight, offset > -max + px(0.5), true, cx));
        let windows_button = (before == 0)
            .then(|| self.render_windows_button(cx))
            .flatten()
            .map(|button| div().h(sp(36.)).flex_none().flex().items_center().when(!merged, |s| s.mb(sp(1.))).child(button));
        let receiving_external = self.external_tab_drop.is_some();
        div()
            .id("tab-strip")
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .map(|s| if merged { s.items_center().gap(sp(4.)) } else { s.items_end().gap(sp(6.)) })
            .when(merged && receiving_external, |s| s.bg(theme.primary.opacity(0.08)))
            .on_drag_move(cx.listener(Self::tab_area_drag_move))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                this.drop_payload(dragged.payload.clone(), cx);
            }))
            .children(windows_button)
            .children(back_arrow)
            .child(scroller)
            .children(forward_arrow)
            .when(overflowing, |s| s.child(self.new_tab_button(merged, fill_height, cx)))
    }

    /// Onglets d'une application web, quand elle en ouvre plusieurs.
    fn render_tab_strip_compact(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let last = self.tabs.len().saturating_sub(1);
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, TabPlace::Strip { fill_height: false }, index == last, cx).max_w(sp(200.)))
            .collect();
        div().h(sp(40.)).w_full().flex_none().flex().bg(theme.surface_container_low).child(
            div()
                .id("app-tab-strip")
                .size_full()
                .flex()
                .items_end()
                .gap(sp(6.))
                .px(sp(10.))
                // Trop d'onglets pour la largeur : ils défilent.
                .overflow_x_scroll()
                .children(tabs),
        )
    }

    /// Barre de titre d'une application web : icône, titre, navigation, outils.
    fn render_app_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.edge.shown {
            return self.render_edge_app_bar(window, cx);
        }
        let theme = Theme::get(cx);
        let start = self.app_bar_start(cx);
        let tools = self.app_bar_tools(cx);
        div()
            .h(sp(40.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(4.))
            .pl(Self::title_bar_start(window, sp(10.)))
            .window_control_area(WindowControlArea::Drag)
            .map(|bar| self.title_bar_gestures(bar))
            .child(start.flex_1().min_w_0())
            .child(tools)
            .child(div().w(sp(24.)).flex_none())
            .child(self.window_controls(&theme, window, sp(40.)))
    }

    /// Icône, retour, actualiser et titre d'une application web.
    pub(super) fn app_bar_start(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Mode::App(app) = &self.mode else { return div() };
        let tab = &self.tabs[self.active];
        let title = if tab.title.trim().is_empty() { app.name.clone() } else { tab.title.clone() };
        let (can_back, can_reload) = (tab.can_go_back, tab.is_web());
        let icon_image = crate::ui::png_image(&app.icon_png);
        div()
            .flex()
            .items_center()
            .gap(sp(4.))
            .child(match icon_image {
                Some(image) => img(image).size(ic(20.)).flex_none().into_any_element(),
                None => icon(Icon::Web, ic(20.), theme.primary).into_any_element(),
            })
            .child(Self::nav_button(&theme, "back", Icon::ArrowBack, can_back, cx.listener(|this, _, _, cx| this.go_back(cx))))
            .child(self.reload_button(&theme, can_reload, cx))
            .child(div().flex_1().min_w_0().truncate().title_small().text_color(theme.on_surface).child(title))
    }

    /// Outils d'une application web.
    pub(super) fn app_bar_tools(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(4.))
            // Comme dans le navigateur : extensions épinglées, extensions,
            // mode sombre et bloqueur (même moteur, mêmes réglages).
            .children(self.render_pinned_extensions(cx))
            .children(self.render_extensions_button(cx))
            .child(self.render_dark_mode_button(cx))
            .child(self.render_shield(cx))
            .child(
                icon_button("app-tools", Icon::Code, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Outils de développement (F12)"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_inspector(window, cx))),
            )
            .child(
                icon_button("open-in-browser", Icon::OpenInNew, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Ouvrir dans TitanFox"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let url = this.tabs[this.active].url.clone();
                        crate::open_in_main_window(url, cx);
                    })),
            )
            .child(
                icon_button("app-window-menu", Icon::MoreVert, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Plus d'options"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.toggle_overlay(
                            OverlayKind::AppWindow { confirm: false },
                            point(position.x + sp(18.), position.y + sp(20.)),
                            Anchor::TopRight,
                            cx,
                        );
                    })),
            )
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let collapsed = self.settings().rail_collapsed;
        let place = if collapsed { TabPlace::RailCompact } else { TabPlace::Rail };
        let tabs = self.render_tab_items(place, cx);
        let receiving_external = self.external_tab_drop.is_some();

        let new_tab = if collapsed {
            icon_button("new-tab", Icon::Add, &theme).size(sp(40.))
        } else {
            let hover = theme.hover(theme.on_surface_variant);
            div()
                .id("new-tab")
                .h(sp(40.))
                .w_full()
                .px(sp(10.))
                .flex_none()
                .flex()
                .items_center()
                .gap(sp(8.))
                .rounded(shape::MEDIUM)
                .text_color(theme.on_surface_variant)
                .label_large()
                .hover(move |style| style.bg(hover))
                .child(icon(Icon::Add, ic(18.), theme.on_surface_variant))
                .child("Nouvel onglet")
        }
        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)));

        div()
            .w(if collapsed { sp(56.) } else { sp(248.) })
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(sp(4.))
            .px(sp(8.))
            .pb(sp(8.))
            .when(receiving_external, |s| s.bg(theme.primary.opacity(0.08)))
            .child(
                div()
                    .id("rail-tabs")
                    .on_drag_move(cx.listener(Self::tab_area_drag_move))
                    .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                        this.drop_payload(dragged.payload.clone(), cx);
                    }))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.tab_rail_scroll)
                    .flex()
                    .flex_col()
                    .gap(sp(2.))
                    .children(tabs),
            )
            .child(new_tab)
    }

    // --- Barre d'outils --------------------------------------------------

    /// `merged` : largeur donnée dans la barre unique ; les boutons qui
    /// n'y tiennent pas restent dans le menu.
    pub(super) fn render_toolbar(&mut self, merged: Option<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let vertical = self.settings().tab_layout == TabLayout::Vertical;
        let is_title_bar = merged.is_none() && vertical;
        let width = merged.unwrap_or(window.viewport_size().width);
        let status = self.render_addon_status(width, cx);
        let optional = merged.map_or(4, |width| {
            // Onglets sur le côté : deux boutons de plus, au début de la barre.
            let reserved = if status.is_none() { 0. } else if width >= sp(820.) { 296. } else { 66. };
            optional_buttons(width / sp(1.) - reserved, self.settings().pinned_extensions.len() + if vertical { 2 } else { 0 }, if self.edge.shown { 290. } else { 230. })
        });
        let hidden = 4 - optional;
        self.toolbar_hidden.set(hidden);
        let tab = &self.tabs[self.active];
        let (can_back, can_forward) = (tab.is_web() && tab.can_go_back, tab.is_web() && tab.can_go_forward);
        let can_reload = tab.is_web();

        let mut bar = div()
            .h(if self.edge.shown { Self::edge_bar_height() } else { sp(48.) })
            .map(|bar| match merged {
                Some(width) => bar.w(width),
                None => bar.w_full(),
            })
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(2.))
            .pl(if merged.is_some() { px(0.) } else if is_title_bar { Self::title_bar_start(window, sp(8.)) } else { sp(8.) })
            .when(merged.is_none(), |bar| bar.bg(self.frame_color(cx)));
        if is_title_bar {
            bar = bar.window_control_area(WindowControlArea::Drag).map(|bar| self.title_bar_gestures(bar));
        }
        if vertical {
            bar = bar.children(self.render_windows_button(cx)).child(
                icon_button(
                    "rail-toggle",
                    if self.settings().rail_collapsed { Icon::PanelOpen } else { Icon::PanelClose },
                    &theme,
                )
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |settings| settings.rail_collapsed = !settings.rail_collapsed)
                })),
            );
        }

        let side_vis = self.side_panel_visibility();
        let (side_unread, side_alert) = self.side_panel_notification_summary();
        let side_tip = match side_vis {
            SidePanelVisibility::Hidden => "Panneau latéral : masqué (clic : barre d'icônes)",
            SidePanelVisibility::IconsOnly => "Panneau latéral : icônes seules (clic : ouvrir le panneau)",
            SidePanelVisibility::Open => "Panneau latéral : ouvert (clic : masquer)",
        };
        let side_btn = {
            let fg = if side_vis == SidePanelVisibility::Open {
                theme.on_secondary_container
            } else if side_vis == SidePanelVisibility::IconsOnly {
                theme.primary
            } else {
                theme.on_surface_variant
            };
            let hover = theme.hover(fg);
            let badge = side_alert.then(|| {
                let text = if side_unread > 99 {
                    "99+".into()
                } else if side_unread > 0 {
                    side_unread.to_string()
                } else {
                    String::new()
                };
                div()
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .min_w(if text.is_empty() { px(8.) } else { px(15.) })
                    .h(if text.is_empty() { px(8.) } else { px(15.) })
                    .px(if text.is_empty() { px(0.) } else { px(3.) })
                    .rounded_full()
                    .bg(theme.error)
                    .text_color(gpui::white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.))
                    .child(text)
            });
            let icons_dot = (side_vis == SidePanelVisibility::IconsOnly && !side_alert).then(|| {
                div()
                    .absolute()
                    .bottom(px(3.))
                    .w(px(10.))
                    .h(px(2.5))
                    .rounded_full()
                    .bg(theme.primary)
            });
            let mut btn = div()
                .id("side-panel-toggle")
                .relative()
                .occlude()
                .size(sp(36.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .tooltip(crate::ui::tooltip(side_tip))
                .on_click(cx.listener(|this, _, window, cx| this.cycle_side_panel(window, cx)))
                .child(icon(Icon::DockToLeft, ic(20.), fg))
                .children(badge)
                .children(icons_dot);
            btn = match side_vis {
                SidePanelVisibility::Open => btn.bg(theme.secondary_container),
                SidePanelVisibility::IconsOnly => btn.bg(theme.secondary_container.opacity(0.45)).hover(move |s| s.bg(hover)),
                SidePanelVisibility::Hidden => btn.hover(move |s| s.bg(hover)),
            };
            btn
        };

        let home_btn = icon_button("home", Icon::Home, &theme)
            .occlude()
            .tooltip(crate::ui::tooltip("Accueil"))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.modifiers().control || event.modifiers().platform {
                    this.new_tab(window, cx);
                } else {
                    this.show_page(InternalPage::NewTab, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| this.new_tab(window, cx)),
            );

        bar = bar
            .child(Self::nav_button(&theme, "back", Icon::ArrowBack, can_back, cx.listener(|this, _, _, cx| this.go_back(cx))))
            .child(Self::nav_button(
                &theme,
                "forward",
                Icon::ArrowForward,
                can_forward,
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            ))
            .child(self.reload_button(&theme, can_reload, cx))
            .children((optional >= 2).then_some(home_btn))
            .children((optional >= 1).then_some(side_btn))
            .child(self.render_address_bar(window, cx))
            .children(status)
            .children(self.is_private().then(|| {
                div()
                    .id("private-chip")
                    .occlude()
                    .h(sp(32.))
                    .px(sp(12.))
                    .mx(sp(4.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .rounded_full()
                    .bg(theme.tertiary)
                    .text_color(theme.surface)
                    .label_medium()
                    .tooltip(crate::ui::tooltip(
                        "Navigation privée : historique, cookies et données des sites sont effacés à la fermeture de la fenêtre.",
                    ))
                    .child(icon(Icon::Incognito, ic(18.), theme.surface))
                    .child("Privé")
            }))
            .children(self.render_update_chip(cx))
            .children(self.render_download_button(cx))
            .children(self.render_pinned_extensions(cx))
            .children(self.render_extensions_button(cx))
            .child(self.render_dark_mode_button(cx))
            .child(self.render_shield(cx))
            .children((optional >= 3).then(|| {
                icon_button("bookmarks", Icon::Bookmarks, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip(self.with_keys("Marque-pages", Shortcut::ShowBookmarks)))
                    .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Bookmarks, window, cx)))
            }))
            .children((optional >= 4).then(|| {
                icon_button("history", Icon::History, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip(self.with_keys("Historique", Shortcut::ShowHistory)))
                    .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::History, window, cx)))
            }))
            .children(self.render_profile_button(cx))
            .child(
                icon_button("settings", Icon::Settings, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Menu"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.toggle_overlay(
                            OverlayKind::AppMenu(None),
                            point(position.x + sp(18.), position.y + sp(20.)),
                            Anchor::TopRight,
                            cx,
                        );
                    })),
            );

        if is_title_bar {
            bar.child(div().w(sp(40.)).flex_none()).child(self.window_controls(&theme, window, sp(48.)))
        } else {
            bar.pr(if merged.is_some() { sp(2.) } else { sp(8.) })
        }
    }

    /// Bouton de navigation ; inactif, il garde sa place mais ne réagit pas.
    fn nav_button(
        theme: &Theme,
        id: &'static str,
        glyph: Icon,
        enabled: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        if enabled {
            icon_button(id, glyph, theme).occlude().on_click(on_click).into_any_element()
        } else {
            icon_button_disabled(glyph, theme).occlude().into_any_element()
        }
    }

    /// Clic : actualise ; clic droit : sans le cache, vider le cache…
    fn reload_button(&self, theme: &Theme, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        if !enabled {
            return icon_button_disabled(Icon::Refresh, theme).occlude().into_any_element();
        }
        icon_button("reload", Icon::Refresh, theme)
            .occlude()
            // Sous le menu ouvert, l'infobulle en cacherait la première ligne.
            .when(self.overlay.is_none(), |button| button.tooltip(crate::ui::tooltip("Actualiser (clic droit : vider le cache…)")))
            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_overlay(OverlayKind::Reload { confirm: false }, event.position, Anchor::TopLeft, cx);
                }),
            )
            .into_any_element()
    }

    fn render_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let tab = &self.tabs[self.active];
        let focused = self.address.read(cx).is_focused(window);
        let lead = match &tab.content {
            TabContent::Page(_) => Icon::Search,
            TabContent::Web if tab.url.starts_with("https://") && !tab.certificate_accepted => Icon::Lock,
            TabContent::Web if tab.url.starts_with("https://") => Icon::NoEncryption,
            TabContent::Web if tab.url.starts_with("http://") => Icon::NoEncryption,
            TabContent::Web if tab.url.starts_with("file:") => Icon::Description,
            TabContent::Web => Icon::Public,
        };
        let lead_color = if lead == Icon::NoEncryption { theme.error } else { theme.on_surface_variant };

        let measured = self.suggest.bar_bounds.clone();
        let mut bar = div()
            .occlude()
            .relative()
            .w_full()
            .when_some(self.settings().address_bar_width.max_px(), |s, width| s.max_w(sp(width)))
            .min_w_0()
            .h(sp(36.))
            .pl(sp(12.))
            .pr(sp(4.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .rounded_full()
            .border_2()
            .body_medium()
            .text_color(theme.on_surface)
            .child(
                canvas(move |bounds, _, _| measured.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );
        bar = if focused {
            bar.bg(theme.surface).border_color(theme.primary)
        } else {
            bar.bg(theme.surface_container_highest).border_color(theme.surface_container_highest)
        };
        let lead_icon = icon(lead, ic(18.), lead_color);
        bar = if tab.is_web() && is_web_url(&tab.url) {
            // Le cadenas ouvre le panneau du site (connexion, autorisations).
            let hover = theme.hover(theme.on_surface_variant);
            bar.child(
                div()
                    .id("site-info")
                    .size(sp(28.))
                    .ml(sp(-5.))
                    .mr(sp(-5.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(move |style| style.bg(hover))
                    .tooltip(crate::ui::tooltip("Informations et autorisations du site"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.toggle_overlay(OverlayKind::Site, point(position.x - sp(14.), position.y + sp(18.)), Anchor::TopLeft, cx);
                    }))
                    .child(lead_icon),
            )
        } else {
            bar.child(lead_icon)
        };
        bar = bar.child(self.address.clone());

        let default_zoom = self.settings().default_zoom;
        if tab.is_web() && (tab.zoom - default_zoom).abs() > 0.001 {
            bar = bar.child(
                div()
                    .id("zoom")
                    .h(sp(24.))
                    .px(sp(8.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
                    .label_medium()
                    .tooltip(crate::ui::tooltip(format!(
                        "Revenir au zoom par défaut ({} %)",
                        (default_zoom * 100.0).round() as i32
                    )))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom(None, cx)))
                    .child(format!("{} %", (tab.zoom * 100.0).round() as i32)),
            );
        }
        let small_button = |id: &'static str, glyph: Icon, color, tip: String| {
            let hover = theme.hover(color);
            div()
                .id(id)
                .size(sp(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .hover(move |style| style.bg(hover))
                .tooltip(crate::ui::tooltip(tip))
                .child(icon(glyph, ic(20.), color))
        };
        // Fiche du Chrome Web Store : installation en un clic.
        if tab.is_web() && crate::extensions::store_id(&tab.url).is_some() {
            let url = tab.url.clone();
            bar = bar.child(
                div()
                    .id("install-extension")
                    .h(sp(28.))
                    .px(sp(10.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .rounded_full()
                    .bg(theme.primary)
                    .text_color(theme.on_primary)
                    .label_medium()
                    .tooltip(crate::ui::tooltip("Installer cette extension dans TitanFox (WebView du système)"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.install_extension_from_store(url.clone(), cx);
                        this.show_page(InternalPage::Extensions, window, cx);
                    }))
                    .child(icon(Icon::Extension, ic(16.), theme.on_primary))
                    .child("Ajouter à TitanFox"),
            );
        }
        if tab.is_web() && is_web_url(&tab.url) && !tab.hibernated && self.mode == Mode::Main {
            bar = bar.child(
                small_button("install-app", Icon::Install, theme.on_surface_variant, "Installer l'application".into())
                    .on_click(cx.listener(|this, _, window, cx| this.start_install(window, cx))),
            );
        }
        if let Some(open) = self.reader_button() {
            let (color, tip) =
                if open { (theme.primary, "Quitter le mode lecture") } else { (theme.on_surface_variant, "Mode lecture") };
            bar = bar.child(
                small_button("reader", Icon::MenuBook, color, self.with_keys(tip, Shortcut::ReaderMode))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_reader(window, cx))),
            );
        }
        bar = bar.children(self.render_translate_button(cx));
        let tab = &self.tabs[self.active];
        if tab.is_web() && is_web_url(&tab.url) {
            let (glyph, color, tip) = if self.is_bookmarked(&tab.url) {
                (Icon::StarFill, theme.primary, "Modifier le favori")
            } else {
                (Icon::Star, theme.on_surface_variant, "Ajouter aux favoris")
            };
            let corner = self.star_corner.clone();
            bar = bar.child(
                small_button("bookmark", glyph, color, self.with_keys(tip, Shortcut::ToggleBookmark))
                    .relative()
                    .child(
                        canvas(move |bounds, _, _| corner.set(Some(bounds.bottom_right() + point(px(0.), sp(6.)))), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_bookmark(window, cx))),
            );
        }
        div().flex_1().min_w_0().flex().items_center().justify_center().px(sp(4.)).child(bar)
    }

    /// État envoyé par un addon. Un clic revient à l'onglet qui le fournit.
    fn render_addon_status(&self, width: Pixels, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (id, status) = self.tabs.iter()
            .filter(|tab| tab.is_web() && !tab.hibernated && tab.crashed.is_none())
            .filter_map(|tab| Some((tab.id, tab.addon_status.as_ref()?)))
            .max_by_key(|(_, status)| status.updated)?;
        let name = self.addons.registry()?.name(&status.addon)?;
        let theme = Theme::get(cx);
        let label = format!("{name} · {}", status.text);
        let mut chip = div().id("addon-status").occlude().cursor_pointer()
            .h(sp(30.)).px(sp(10.)).min_w_0().overflow_hidden()
            .flex().items_center().gap(sp(4.)).rounded_full()
            .bg(theme.primary_container).text_color(theme.on_primary_container).label_medium()
            .tooltip(crate::ui::tooltip(format!("{label} — Voir l’onglet")))
            .on_click(cx.listener(move |this, _, window, cx| this.activate_id(id, window, cx)));
        for i in 1..=4 {
            let segment = div().w(sp(8.)).h(sp(5.)).rounded_full().bg(theme.on_primary_container);
            if i == status.step && i < 4 {
                chip = chip.child(segment.with_animation(
                    "addon-pulse",
                    Animation::new(Duration::from_millis(1400)).repeat().with_max_fps(12.),
                    |bar, t| bar.opacity(0.65 - 0.35 * (std::f32::consts::TAU * t).cos()),
                ));
            } else {
                chip = chip.child(segment.opacity(if i <= status.step { 1. } else { 0.22 }));
            }
        }
        if width >= sp(820.) {
            chip = chip.child(div().ml(sp(4.)).max_w(sp(220.)).truncate().child(label));
        }
        Some(chip)
    }

    /// Puce « Mise à jour » : nouvelle version disponible, en téléchargement
    /// ou prête. Elle rouvre la notification.
    fn render_update_chip(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let version = self.update_releases.first()?.version.to_string();
        let (glyph, label, tip) = match &self.update {
            UpdateStatus::Available(_) | UpdateStatus::Checking | UpdateStatus::Failed(_) => {
                (Icon::Update, format!("Version {version}"), format!("TitanFox {version} est disponible"))
            },
            UpdateStatus::Downloading { received, total } => {
                let percent = (*received * 100).checked_div(*total).unwrap_or(0).min(100);
                (Icon::Download, format!("{percent} %"), format!("Téléchargement de TitanFox {version}"))
            },
            UpdateStatus::Ready => (Icon::Update, "Redémarrer".to_owned(), format!("TitanFox {version} est prête : redémarrez pour l'installer")),
            UpdateStatus::Blocked(_) => (Icon::Error, "Mise à jour bloquée".to_owned(), format!("TitanFox {version} n'a pas pu s'installer")),
            UpdateStatus::Idle | UpdateStatus::UpToDate => return None,
        };
        let theme = Theme::get(cx);
        let hover = theme.hovered(theme.tertiary, theme.surface);
        Some(
            div()
                .id("update-chip")
                .occlude()
                .h(sp(32.))
                .px(sp(12.))
                .mx(sp(4.))
                .flex_none()
                .flex()
                .items_center()
                .gap(sp(6.))
                .rounded_full()
                .bg(theme.tertiary)
                .text_color(theme.surface)
                .label_medium()
                .hover(move |style| style.bg(hover))
                .tooltip(crate::ui::tooltip(tip))
                .on_click(cx.listener(|this, _, _, cx| this.show_update_toast(true, cx)))
                .child(icon(glyph, ic(18.), theme.surface))
                .child(label),
        )
    }

    /// Bouclier du bloqueur, avec le nombre de requêtes bloquées sur la page ;
    /// il ouvre le panneau du bloqueur.
    fn render_shield(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let tab = &self.tabs[self.active];
        let excepted = super::host_of(&tab.url).is_some_and(|h| self.settings().adblock_exceptions.contains(&h));
        let enabled = self.settings().adblock_enabled && !excepted;
        let blocked = tab.blocked;
        let open_panel = cx.listener(|this: &mut Self, event: &ClickEvent, _, cx| {
            let position = event.position();
            this.toggle_overlay(OverlayKind::Adblock, point(position.x + sp(40.), position.y + sp(20.)), Anchor::TopRight, cx);
        });
        // Place du bouclier : l'avis « Onglet bloqué » se pose dessous.
        let slot = self.shield_bounds.clone();
        let measure = canvas(move |bounds: Bounds<Pixels>, _, _| slot.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full();
        if !enabled || blocked == 0 {
            let glyph = if enabled { Icon::ShieldFill } else { Icon::Shield };
            return icon_button("shield", glyph, &theme)
                .relative()
                .occlude()
                .tooltip(crate::ui::tooltip("Bloqueur de publicités"))
                .on_click(open_panel)
                .child(measure);
        }
        let hover = theme.hovered(theme.primary_container, theme.on_primary_container);
        div()
            .id("shield")
            .relative()
            .occlude()
            .h(sp(32.))
            .pl(sp(8.))
            .pr(sp(10.))
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(4.))
            .rounded_full()
            .bg(theme.primary_container)
            .text_color(theme.on_primary_container)
            .label_medium()
            .hover(move |style| style.bg(hover))
            .tooltip(crate::ui::tooltip("Bloqueur de publicités"))
            .on_click(open_panel)
            .child(icon(Icon::ShieldFill, ic(18.), theme.on_primary_container))
            .child(if blocked > 999 { "999+".to_owned() } else { blocked.to_string() })
            .child(measure)
    }

    // --- Boutons de la fenêtre -------------------------------------------

    /// Réduire, agrandir, fermer. Le système traite les clics lui-même grâce
    /// aux zones déclarées (ce qui donne aussi les dispositions d'ancrage de
    /// Windows 11 au survol du bouton « Agrandir »).
    /// Début du contenu d'une barre qui sert de barre de titre (`base` :
    /// marge habituelle). Sur macOS, les boutons de la fenêtre (fermer,
    /// réduire, agrandir) sont posés à gauche : la barre commence après eux,
    /// sauf en plein écran où ils disparaissent.
    /// macOS : la barre du haut se comporte comme une barre de titre native.
    /// Un double-clic agrandit la fenêtre (ou la réduit, selon les réglages
    /// du système) et un glisser la déplace. Les onglets et boutons, qui
    /// masquent la barre sous eux (`occlude`), gardent leurs propres gestes.
    /// Sous Windows, la zone `Drag` suffit : le système s'en charge.
    #[cfg(target_os = "macos")]
    fn title_bar_gestures<E: InteractiveElement>(&self, bar: E) -> E {
        let pressed = self.title_bar_pressed.clone();
        let (on_move, on_up) = (pressed.clone(), pressed.clone());
        bar.on_mouse_down(MouseButton::Left, move |event, window, _| {
            if event.click_count == 2 {
                pressed.set(false);
                window.titlebar_double_click();
            } else {
                pressed.set(true);
            }
        })
        .on_mouse_move(move |event, window, _| {
            if on_move.replace(false) && event.pressed_button == Some(MouseButton::Left) {
                window.start_window_move();
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, _| on_up.set(false))
    }

    #[cfg(not(target_os = "macos"))]
    fn title_bar_gestures<E>(&self, bar: E) -> E {
        bar
    }

    fn title_bar_start(window: &Window, base: Pixels) -> Pixels {
        if cfg!(target_os = "macos") && !window.is_fullscreen() { px(MAC_WINDOW_BUTTONS_END) + base } else { base }
    }

    /// Boutons de la fenêtre au bout d'une barre de titre haute de `row_height`.
    fn window_controls(&self, theme: &Theme, window: &Window, row_height: Pixels) -> Div {
        #[cfg(target_os = "macos")]
        self.place_mac_window_buttons(window, row_height);
        #[cfg(not(target_os = "macos"))]
        let _ = row_height;
        if !cfg!(windows) {
            // Ailleurs, la barre de titre native garde ses propres boutons.
            return div();
        }
        let hover = theme.hover(theme.on_surface);
        let button = |id: &'static str, area: WindowControlArea| {
            div()
                .id(id)
                .occlude()
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
        };
        let maximize = if window.is_maximized() { Icon::Restore } else { Icon::Maximize };
        div()
            .h_full()
            .flex_none()
            .flex()
            .child(
                button("window-minimize", WindowControlArea::Min)
                    .hover(move |style| style.bg(hover))
                    .child(icon(Icon::Minimize, px(16.), theme.on_surface)),
            )
            .child(
                button("window-maximize", WindowControlArea::Max)
                    .hover(move |style| style.bg(hover))
                    .child(icon(maximize, px(14.), theme.on_surface)),
            )
            .child(
                button("window-close", WindowControlArea::Close)
                    .group("window-close")
                    // Rouge de fermeture de Windows.
                    .hover(|style| style.bg(rgb(0xC42B1C)))
                    .child(
                        icon(Icon::Close, px(16.), theme.on_surface)
                            .group_hover("window-close", |style| style.text_color(gpui::white())),
                    ),
            )
    }

    // --- Zone de page ----------------------------------------------------

    /// macOS : centre les boutons de la fenêtre sur la barre qui tient lieu
    /// de barre de titre (sa hauteur change avec la disposition des onglets).
    #[cfg(target_os = "macos")]
    fn place_mac_window_buttons(&self, window: &Window, row_height: Pixels) {
        // Boutons de 14 points : même marge au-dessus et en dessous.
        let top = ((row_height - px(MAC_WINDOW_BUTTON_SIZE)) / 2.).max(px(0.)).round();
        if self.mac_window_buttons_top.replace(Some(top)) != Some(top) {
            window.set_traffic_light_position(point(px(MAC_WINDOW_BUTTONS_LEFT), top));
        }
    }

    /// La page de l'onglet `index` : page de TitanFox, message, ou zone
    /// laissée au moteur.
    pub(super) fn render_pane(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let (content, crashed, frozen) = {
            let tab = &self.tabs[index];
            (tab.content.clone(), tab.crashed.clone(), tab.frozen == Frozen::Shown)
        };
        let panel = div().relative().size_full();
        match (&content, &self.engine_state.clone()) {
            (TabContent::Page(page), _) => panel.child(self.render_page(*page, window, cx)),
            // Un dialogue recouvre la page : le moteur, dessiné au-dessus de
            // la fenêtre, est masqué pendant ce temps.
            (TabContent::Web, _)
                if self.install.is_some() || self.page_dialog.is_some() || self.rename_bookmark.is_some() || self.media_session.is_asking() =>
            {
                panel
            },
            (TabContent::Web, EngineState::Failed(reason)) => panel.child(Self::message_panel(
                &theme,
                Icon::Error,
                "Le moteur de rendu s'est arrêté",
                reason.clone(),
                filled_button("restart-engine", "Relancer le moteur", &theme)
                    .on_click(cx.listener(|this, _, window, cx| this.spawn_engine(window, cx))),
            )),
            (TabContent::Web, _) if crashed.is_some() => panel.child(Self::message_panel(
                &theme,
                Icon::Error,
                "Cette page a planté",
                crashed.clone().unwrap_or_default(),
                filled_button("reload-crashed", "Recharger la page", &theme)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if index != this.active {
                            this.activate(index, window, cx);
                        }
                        this.reload(cx);
                    })),
            )),
            (TabContent::Web, _) if frozen => panel.child(Self::message_panel(
                &theme,
                Icon::Error,
                "Cette page ne répond plus",
                "Vous pouvez la relancer, ou lui laisser encore un peu de temps. Ce que vous y aviez saisi sera perdu si vous la relancez.".into(),
                filled_button("reload-frozen", "Relancer la page", &theme).on_click(cx.listener(move |this, _, window, cx| {
                    if index != this.active {
                        this.activate(index, window, cx);
                    }
                    this.reload(cx);
                })),
            ).child(
                div().absolute().bottom(sp(24.)).left_0().right_0().flex().justify_center().gap(sp(8.)).child(
                    text_button("wait-frozen", "Attendre", theme.primary).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(tab) = this.tabs.get_mut(index) {
                            tab.frozen = Frozen::Waiting(std::time::Instant::now());
                        }
                        this.sync_content();
                        cx.notify();
                    })),
                ).child(
                    text_button("close-frozen", "Fermer l'onglet", theme.primary)
                        .on_click(cx.listener(move |this, _, window, cx| this.close_tab(index, window, cx))),
                ),
            )),
            (TabContent::Web, EngineState::Starting) => panel.flex().items_center().justify_center().child(
                div().body_medium().text_color(theme.on_surface_variant).child("Démarrage du moteur…"),
            ),
            // macOS : la page WebKit est un élément ; ailleurs, le moteur la
            // pose lui-même sur la fenêtre, à la place mesurée ci-dessus.
            #[cfg(target_os = "macos")]
            (TabContent::Web, EngineState::Ready) => panel.children(self.native_page(index)),
            #[cfg(not(target_os = "macos"))]
            (TabContent::Web, EngineState::Ready) => panel,
        }
    }

    fn render_content(&mut self, beside_rail: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let content = self.tabs[self.active].content.clone();
        let radius = if self.fullscreen.is_some() { px(0.) } else { shape::SMALL };
        let scale = window.scale_factor();
        let measured = self.content_rect.clone();
        let browser = cx.entity();
        // Mesure permanente de `content_rect` (y compris pendant `EngineState::Starting`
        // ou sur une page interne) afin que le moteur reçoive les vraies dimensions
        // AVANT la création du premier onglet au démarrage à froid.
        let panel = div()
            .relative()
            .size_full()
            .rounded(radius)
            .bg(theme.surface)
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        let rect = to_physical(bounds, scale);
                        if measured.replace(rect) != rect {
                            browser.update(cx, |this, _| this.sync_content());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        let inner = match self.shown_split() {
            Some(split) => panel.child(self.render_split(split, window, cx)),
            None => panel.child(self.render_pane(self.active, window, cx)),
        };

        // Zone de page et inspecteur, l'un sous l'autre.
        let area = self.content_area.clone();
        let area_height = area.get().map_or(px(600.), |b| b.size.height);
        let inspector = if content == TabContent::Web { self.render_inspector(area_height, window, cx) } else { None };
        let find_bar = if content == TabContent::Web { self.render_find_bar(cx) } else { None };
        // En plein écran, la page va jusqu'aux bords.
        let inset = if self.fullscreen.is_some() { px(0.) } else { sp(6.) };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .pr(inset)
            .pb(inset)
            .pl(if beside_rail { px(0.) } else { inset })
            .child(
                canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .child(div().flex_1().min_h_0().child(inner))
            .children(find_bar)
            .children(inspector)
    }

    fn message_panel(
        theme: &Theme,
        glyph: Icon,
        title: &'static str,
        detail: String,
        action: Stateful<Div>,
    ) -> Div {
        div().size_full().flex().items_center().justify_center().child(
            div()
                .max_w(px(480.))
                .p(sp(24.))
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(12.))
                .child(icon(glyph, ic(40.), theme.error))
                .child(div().title_large().text_color(theme.on_surface).child(title))
                .child(div().body_medium().text_center().text_color(theme.on_surface_variant).child(detail))
                .child(div().pt(sp(8.)).child(action)),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn tab_titles_share_one_baseline() {
        // Centre du contenu, depuis le bas de la barre (36 de haut).
        let connected = (36. + STRIP_TAB_GAP) / 2.;
        let pill = STRIP_PILL_GAP + 30. / 2.;
        let group_chip = STRIP_PILL_GAP + 3. + 24. / 2.;
        let new_tab = 36. - (36. - STRIP_TAB_GAP) / 2. - 16. + 32. / 2.;
        assert_eq!(connected, pill);
        assert_eq!(connected, group_chip);
        assert_eq!(connected, new_tab);
    }

    #[test]
    fn tabs_go_around_the_notch() {
        // Écran de 1470 points, encoche au milieu.
        assert_eq!(tabs_before(1, 509., 459.), 1);
        assert_eq!(tabs_before(3, 509., 459.), 3);
        assert_eq!(tabs_before(4, 509., 459.), 3);
        assert_eq!(tabs_before(9, 509., 459.), 4);
        assert_eq!(tabs_before(40, 509., 459.), 5);
        assert_eq!(tabs_before(5, -10., 100.), 0);
    }

    #[test]
    fn merged_bar_shares_its_width() {
        assert_eq!(merged_tools_width(1000., 1., 45), px(550.));
        // Fenêtre étroite : l'adresse garde sa place, puis un onglet la sienne.
        assert_eq!(merged_tools_width(700., 1., 75), px(430.));
        assert_eq!(merged_tools_width(500., 1., 45), px(330.));
        assert_eq!(merged_tools_width(2000., 2., 75), px(860.));
        assert_eq!(optional_buttons(900., 0, 230.), 4);
        assert_eq!(optional_buttons(550., 0, 230.), 1);
        assert_eq!(optional_buttons(550., 3, 230.), 0);
    }

    #[test]
    fn tinted_frame_keeps_theme_contrast() {
        // Couleurs de site extrêmes : blanc, noir, jaune vif, rouge YouTube, violet.
        let colors = [0xFFFFFF, 0x000000, 0xFFEB3B, 0xFF0000, 0x7C4DFF];
        for (dark, base) in [(true, gpui::hsla(0., 0., 0.12, 1.)), (false, gpui::hsla(0., 0., 0.94, 1.))] {
            for color in colors {
                let frame = tinted_frame(base, color, dark);
                let (lum, base_lum) = (luminance(frame), luminance(base));
                assert!((lum - base_lum).abs() < 0.15, "{color:06X} : {base_lum} → {lum}");
                // Le texte du thème (clair en sombre, foncé en clair) reste lisible.
                if dark {
                    assert!(lum < 0.3, "{color:06X} trop clair : {lum}");
                } else {
                    assert!(lum > 0.75, "{color:06X} trop foncé : {lum}");
                }
            }
        }
    }

    #[test]
    fn physical_rect_scales_and_keeps_edges_aligned() {
        let bounds = Bounds::new(point(px(6.), px(92.)), size(px(1088.), px(662.)));
        assert_eq!(to_physical(bounds, 1.0), Rect { x: 6, y: 92, width: 1088, height: 662 });
        assert_eq!(to_physical(bounds, 1.25), Rect { x: 8, y: 115, width: 1360, height: 828 });
        // Bords arrondis séparément : le rectangle ne dépasse pas à droite
        // quand l'origine est arrondie vers le bas.
        let odd = Bounds::new(point(px(0.3), px(0.)), size(px(10.3), px(5.)));
        let rect = to_physical(odd, 1.5);
        assert_eq!((rect.x, rect.width), (0, 16));
    }
}
