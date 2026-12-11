//! Le cadre de la fenêtre : onglets (en haut ou dans un rail), barre
//! d'outils, barre de favoris, boutons de la fenêtre, zone de page et
//! inspecteur.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, DragMoveEvent,
    Image, MouseButton, MouseDownEvent, Pixels, SharedString, Stateful, Transformation, Window,
    WindowControlArea, canvas, div, img, percentage, point, prelude::*, px, rgb,
};
use titanfox_ipc::Rect;

use super::overlay::OverlayKind;
use super::{Browser, EngineState, Fullscreen, Mode, Tab, TabContent, UpdateStatus, is_web_url};

/// Où un onglet est dessiné.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabPlace {
    /// Barre du haut ; `fill_height` : la zone cliquable remplit la barre.
    Strip { fill_height: bool },
    /// Rail latéral.
    Rail,
    /// Rail latéral réduit aux icônes.
    RailCompact,
}

/// Onglet en cours de glisser-déposer.
#[derive(Clone)]
pub(super) struct DraggedTab {
    id: titanfox_ipc::TabId,
    title: SharedString,
    favicon: Option<Arc<Image>>,
    vertical: bool,
}

/// Image de l'onglet qui suit la souris.
struct TabDragPreview(DraggedTab);

impl Render for TabDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let tab = &self.0;
        div()
            .w(if tab.vertical { sp(220.) } else { sp(200.) })
            .h(sp(32.))
            .px(sp(10.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .rounded(shape::MEDIUM)
            .bg(theme.secondary_container)
            .text_color(theme.on_secondary_container)
            .shadow_lg()
            .opacity(0.92)
            .child(match &tab.favicon {
                Some(image) => img(image.clone()).size(ic(16.)).flex_none().into_any_element(),
                None => icon(Icon::Public, ic(16.), theme.on_secondary_container).into_any_element(),
            })
            .child(div().flex_1().min_w_0().truncate().label_large().child(tab.title.clone()))
    }
}
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::TabLayout;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, icon_button, icon_button_disabled};

/// Convertit un rectangle en pixels logiques (repère de la fenêtre) en
/// pixels physiques, l'unité du moteur.
pub(super) fn to_physical(bounds: Bounds<Pixels>, scale: f32) -> Rect {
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
        // Fin d'un glisser-déposer d'onglet hors de la barre : on le détache
        // dans une nouvelle fenêtre à l'endroit où l'utilisateur l'a lâché.
        if !cx.has_active_drag()
            && let Some(id) = self.dragging_tab.take()
        {
            let detached = self.tab_drop.take().is_none() && self.tabs.len() > 1 && !self.is_app();
            if detached {
                let cursor = crate::platform::cursor_position();
                cx.defer_in(window, move |this, window, cx| this.detach_tab(id, cursor, window, cx));
            }
        }
        let theme = Theme::get(cx);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface_container)
            .text_color(theme.on_surface)
            .body_medium();
        // Dessinés après le reste : panneaux flottants et dialogues.
        let mut layers: Vec<AnyElement> = Vec::new();
        layers.extend(self.render_suggestions(window, cx));
        if self.shows_web_content() {
            layers.extend(self.render_permission_prompt(window, cx));
        }
        layers.extend(self.render_overlay(window, cx));
        layers.extend(self.render_page_dialog(cx).map(IntoElement::into_any_element));
        layers.extend(self.render_rename_bookmark_dialog(cx).map(IntoElement::into_any_element));
        layers.extend(self.render_install_dialog(window, cx).map(IntoElement::into_any_element));

        let mut root = root.id("window-root");
        // Plein écran : la page seule ; avec F11, une fine bande en haut
        // révèle les barres quand la souris l'atteint.
        match self.fullscreen {
            Some(Fullscreen::Page) => return root.child(self.render_content(false, window, cx)).children(layers),
            Some(Fullscreen::Browser) if !self.chrome_revealed => {
                let reveal = div().id("fullscreen-reveal").h(px(3.)).w_full().flex_none().on_hover(cx.listener(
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
        let root = match self.settings().tab_layout {
            TabLayout::Horizontal => root
                .child(self.render_tab_strip(window, cx))
                .child(self.render_toolbar(false, window, cx))
                .children(bar)
                .child(self.render_content(false, window, cx)),
            TabLayout::Vertical => root.child(self.render_toolbar(true, window, cx)).children(bar).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_rail(cx))
                    .child(self.render_content(true, window, cx)),
            ),
        };
        root.children(layers)
    }

    // --- Onglets ---------------------------------------------------------

    fn tab_icon(tab: &Tab, theme: &Theme, active: bool) -> AnyElement {
        let color = if active { theme.on_secondary_container } else { theme.on_surface_variant };
        let size = ic(16.);
        if tab.loading {
            return icon(Icon::Progress, size, theme.primary)
                .with_animation(
                    ("tab-spinner", tab.id),
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                )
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
            TabContent::Web if tab.crashed.is_some() => Icon::Error,
            TabContent::Web if tab.hibernated => Icon::Bedtime,
            TabContent::Web => Icon::Public,
        };
        icon(glyph, size, color).into_any_element()
    }

    /// Un onglet. Son élément extérieur reçoit clics et glisser-déposer ;
    /// la pastille visible est à l'intérieur. Fenêtre agrandie ou plein
    /// écran, l'élément extérieur monte jusqu'au bord de l'écran : la souris
    /// plaquée en haut survole et clique l'onglet (comme dans Chrome).
    fn render_tab(&self, index: usize, place: TabPlace, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let tab = &self.tabs[index];
        let id = tab.id;
        let active = index == self.active;
        let content = if active { theme.on_secondary_container } else { theme.on_surface_variant };
        // Un onglet en veille est estompé.
        let content = if tab.hibernated && !active { content.opacity(0.6) } else { content };
        let hover = theme.hover(content);
        let group = SharedString::from(format!("tab-{id}"));
        let compact = place == TabPlace::RailCompact;
        let vertical = matches!(place, TabPlace::Rail | TabPlace::RailCompact);

        let mut pill = div()
            .w_full()
            .h(sp(32.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .rounded(shape::MEDIUM)
            .text_color(content)
            .child(Self::tab_icon(tab, &theme, active));
        pill = if active {
            pill.bg(theme.secondary_container)
        } else {
            pill.group_hover(group.clone(), move |style| style.bg(hover))
        };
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
                pill = pill.relative().child(div().absolute().top(px(-2.)).right(px(-2.)).child(sound));
            }
        } else {
            let close_hover = theme.pressed(content);
            pill = pill
                .px(sp(10.))
                .child(div().flex_1().min_w_0().truncate().label_large().child(tab.display_title()))
                .children(sound)
                .child(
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
                            this.close_tab_id(id, window, cx);
                        }))
                        .child(icon(Icon::Close, ic(14.), content)),
                );
        }

        let dragged = DraggedTab {
            id,
            title: tab.display_title().into(),
            favicon: tab.favicon.clone(),
            vertical,
        };
        // Trait d'insertion : là où tombera l'onglet glissé.
        let count = self.tabs.len();
        let marker = self.tab_drop.filter(|_| cx.has_active_drag()).and_then(|at| {
            if at == index {
                Some(false)
            } else if at == count && index + 1 == count {
                Some(true)
            } else {
                None
            }
        });
        let line = marker.map(|after| {
            let line = div().absolute().rounded_full().bg(theme.primary);
            if vertical {
                let line = line.left(sp(4.)).right(sp(4.)).h(px(3.));
                if after { line.bottom(px(-2.)) } else { line.top(px(-2.)) }
            } else {
                let line = line.top(sp(6.)).bottom(sp(6.)).w(px(3.));
                if after { line.right(px(-3.)) } else { line.left(px(-3.)) }
            }
        });
        let outer = div()
            .id(("tab", id))
            .group(group)
            .relative()
            .children(line)
            .occlude()
            .flex()
            .items_center()
            .tooltip(crate::ui::tooltip(tab.display_title()))
            .on_click(cx.listener(move |this, _, window, cx| this.activate_id(id, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab_id(id, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_overlay(OverlayKind::Tab(id), event.position, Anchor::TopLeft, cx);
                }),
            )
            // Glisser-déposer : un trait montre où l'onglet ira ; lâché hors
            // de la barre, l'onglet s'ouvre dans une nouvelle fenêtre.
            .on_drag(dragged, {
                let dragging = self.dragging_tab.clone();
                move |tab: &DraggedTab, _, _, cx| {
                    dragging.set(Some(tab.id));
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
                if this.tab_drop != Some(at) {
                    this.tab_drop = Some(at);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| this.drop_tab(dragged.id, window, cx)))
            .child(pill);
        match place {
            TabPlace::Strip { fill_height } => {
                let outer = outer.flex_1().min_w(sp(40.)).max_w(sp(232.));
                if fill_height { outer.h_full() } else { outer.h(sp(32.)) }
            },
            TabPlace::Rail => outer.w_full().h(sp(40.)).flex_none(),
            TabPlace::RailCompact => outer.w(sp(40.)).h(sp(40.)).flex_none(),
        }
    }

    /// Onglet glissé hors des onglets : sur la barre, il ira à la fin ;
    /// ailleurs, le trait disparaît.
    fn tab_area_drag_move(&mut self, event: &DragMoveEvent<DraggedTab>, _: &mut Window, cx: &mut Context<Self>) {
        let inside = event.bounds.contains(&event.event.position);
        let wanted = match (inside, self.tab_drop) {
            (false, _) => None,
            (true, None) => Some(self.tabs.len()),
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
        let fill_height = Self::touches_screen_top(window);
        let tabs: Vec<_> =
            (0..self.tabs.len()).map(|index| self.render_tab(index, TabPlace::Strip { fill_height }, cx)).collect();
        let hover = theme.hover(theme.on_surface_variant);
        let new_tab = div()
            .id("new-tab")
            .group("new-tab")
            .occlude()
            .w(sp(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .tooltip(crate::ui::tooltip("Nouvel onglet (Ctrl+T)"))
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
        let new_tab = if fill_height { new_tab.h_full() } else { new_tab.h(sp(32.)) };
        div()
            .h(sp(44.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .id("tab-strip")
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(sp(4.))
                    .pl(sp(8.))
                    .on_drag_move(cx.listener(Self::tab_area_drag_move))
                    .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| this.drop_tab(dragged.id, window, cx)))
                    .children(tabs)
                    .child(new_tab),
            )
            // Toujours un peu de place pour attraper la fenêtre.
            .child(div().w(sp(40.)).flex_none())
            .child(Self::window_controls(&theme, window))
    }

    /// Onglets d'une application web, quand elle en ouvre plusieurs.
    fn render_tab_strip_compact(&mut self, cx: &mut Context<Self>) -> Div {
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, TabPlace::Strip { fill_height: false }, cx).max_w(sp(200.)))
            .collect();
        div().h(sp(40.)).w_full().flex_none().flex().items_center().gap(sp(4.)).px(sp(8.)).children(tabs)
    }

    /// Barre de titre d'une application web : icône, titre, navigation.
    fn render_app_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Mode::App(app) = &self.mode else { return div() };
        let tab = &self.tabs[self.active];
        let title = if tab.title.trim().is_empty() { app.name.clone() } else { tab.title.clone() };
        let (can_back, can_reload) = (tab.can_go_back, tab.is_web());
        let icon_image = crate::ui::png_image(&app.icon_png);
        div()
            .h(sp(40.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(4.))
            .pl(sp(10.))
            .window_control_area(WindowControlArea::Drag)
            .child(match icon_image {
                Some(image) => img(image).size(ic(20.)).flex_none().into_any_element(),
                None => icon(Icon::Web, ic(20.), theme.primary).into_any_element(),
            })
            .child(Self::nav_button(&theme, "back", Icon::ArrowBack, can_back, cx.listener(|this, _, _, cx| this.go_back(cx))))
            .child(Self::nav_button(&theme, "reload", Icon::Refresh, can_reload, cx.listener(|this, _, _, cx| this.reload(cx))))
            .child(div().flex_1().min_w_0().truncate().title_small().text_color(theme.on_surface).child(title))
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
            .child(div().w(sp(24.)).flex_none())
            .child(Self::window_controls(&theme, window))
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let collapsed = self.settings().rail_collapsed;
        let place = if collapsed { TabPlace::RailCompact } else { TabPlace::Rail };
        let tabs: Vec<_> = (0..self.tabs.len()).map(|index| self.render_tab(index, place, cx)).collect();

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
            .child(
                div()
                    .id("rail-tabs")
                    .on_drag_move(cx.listener(Self::tab_area_drag_move))
                    .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| this.drop_tab(dragged.id, window, cx)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(sp(2.))
                    .children(tabs),
            )
            .child(new_tab)
    }

    // --- Barre d'outils --------------------------------------------------

    fn render_toolbar(&mut self, is_title_bar: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let tab = &self.tabs[self.active];
        let (can_back, can_forward) = (tab.is_web() && tab.can_go_back, tab.is_web() && tab.can_go_forward);
        let can_reload = tab.is_web();

        let mut bar = div().h(sp(48.)).w_full().flex_none().flex().items_center().gap(sp(2.)).pl(sp(8.));
        if is_title_bar {
            bar = bar.window_control_area(WindowControlArea::Drag).child(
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

        bar = bar
            .child(Self::nav_button(&theme, "back", Icon::ArrowBack, can_back, cx.listener(|this, _, _, cx| this.go_back(cx))))
            .child(Self::nav_button(
                &theme,
                "forward",
                Icon::ArrowForward,
                can_forward,
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            ))
            .child(Self::nav_button(&theme, "reload", Icon::Refresh, can_reload, cx.listener(|this, _, _, cx| this.reload(cx))))
            .child(self.render_address_bar(window, cx))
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
            .child(self.render_shield(cx))
            .child(
                icon_button("bookmarks", Icon::Bookmarks, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Marque-pages (Ctrl+Maj+O)"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Bookmarks, window, cx))),
            )
            .child(
                icon_button("history", Icon::History, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Historique (Ctrl+H)"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::History, window, cx))),
            )
            .child(
                icon_button("settings", Icon::Settings, &theme)
                    .occlude()
                    .tooltip(crate::ui::tooltip("Menu"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        let position = event.position();
                        this.toggle_overlay(
                            OverlayKind::AppMenu,
                            point(position.x + sp(18.), position.y + sp(20.)),
                            Anchor::TopRight,
                            cx,
                        );
                    })),
            );

        if is_title_bar {
            bar.child(div().w(sp(40.)).flex_none()).child(Self::window_controls(&theme, window))
        } else {
            bar.pr(sp(8.))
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

    fn render_address_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let tab = &self.tabs[self.active];
        let focused = self.address.read(cx).is_focused(window);
        let lead = match &tab.content {
            TabContent::Page(_) => Icon::Search,
            TabContent::Web if tab.url.starts_with("https://") => Icon::Lock,
            TabContent::Web if tab.url.starts_with("http://") => Icon::NoEncryption,
            TabContent::Web => Icon::Public,
        };
        let lead_color = if lead == Icon::NoEncryption { theme.error } else { theme.on_surface_variant };

        let measured = self.suggest.bar_bounds.clone();
        let mut bar = div()
            .occlude()
            .relative()
            .flex_1()
            .min_w_0()
            .h(sp(36.))
            .mx(sp(4.))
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
        let small_button = |id: &'static str, glyph: Icon, color, tip: &'static str| {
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
                small_button("install-app", Icon::Install, theme.on_surface_variant, "Installer l'application")
                    .on_click(cx.listener(|this, _, window, cx| this.start_install(window, cx))),
            );
        }
        if tab.is_web() && is_web_url(&tab.url) {
            let (glyph, color) = if self.is_bookmarked(&tab.url) {
                (Icon::StarFill, theme.primary)
            } else {
                (Icon::Star, theme.on_surface_variant)
            };
            bar = bar.child(
                small_button("bookmark", glyph, color, "Ajouter aux favoris (Ctrl+D)")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_bookmark(cx))),
            );
        }
        bar
    }

    /// Puce « Mise à jour » quand une nouvelle version est disponible.
    fn render_update_chip(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let UpdateStatus::Available(releases) = &self.update else { return None };
        let theme = Theme::get(cx);
        let version = releases.first()?.version.to_string();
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
                .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Updates, window, cx)))
                .child(icon(Icon::Update, ic(18.), theme.surface))
                .child(format!("Version {version}")),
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
        if !enabled || blocked == 0 {
            let glyph = if enabled { Icon::ShieldFill } else { Icon::Shield };
            return icon_button("shield", glyph, &theme)
                .occlude()
                .tooltip(crate::ui::tooltip("Bloqueur de publicités"))
                .on_click(open_panel);
        }
        let hover = theme.hovered(theme.primary_container, theme.on_primary_container);
        div()
            .id("shield")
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
    }

    // --- Boutons de la fenêtre -------------------------------------------

    /// Réduire, agrandir, fermer. Le système traite les clics lui-même grâce
    /// aux zones déclarées (ce qui donne aussi les dispositions d'ancrage de
    /// Windows 11 au survol du bouton « Agrandir »).
    fn window_controls(theme: &Theme, window: &Window) -> Div {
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

    fn render_content(&mut self, beside_rail: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let (content, crashed) = {
            let tab = &self.tabs[self.active];
            (tab.content.clone(), tab.crashed.clone())
        };
        let radius = if self.fullscreen.is_some() { px(0.) } else { shape::SMALL };
        let panel = div().size_full().rounded(radius).bg(theme.surface).overflow_hidden();

        let inner = match (&content, &self.engine_state.clone()) {
            (TabContent::Page(page), _) => panel.child(self.render_page(*page, window, cx)),
            // Un dialogue recouvre la page : le moteur, dessiné au-dessus de
            // la fenêtre, est masqué pendant ce temps.
            (TabContent::Web, _) if self.install.is_some() || self.page_dialog.is_some() || self.rename_bookmark.is_some() => panel,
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
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )),
            (TabContent::Web, EngineState::Starting) => panel.flex().items_center().justify_center().child(
                div().body_medium().text_color(theme.on_surface_variant).child("Démarrage du moteur…"),
            ),
            (TabContent::Web, EngineState::Ready) => {
                // Le moteur affiche la page dans sa propre fenêtre, posée
                // exactement sur cet emplacement : on le mesure à chaque dessin.
                let scale = window.scale_factor();
                let measured = self.content_rect.clone();
                let browser = cx.entity();
                panel.child(
                    canvas(
                        move |bounds, _window, cx| {
                            let rect = to_physical(bounds, scale);
                            if measured.replace(rect) != rect {
                                browser.update(cx, |this, _| this.sync_content());
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .size_full(),
                )
            },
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
