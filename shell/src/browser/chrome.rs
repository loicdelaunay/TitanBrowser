//! Le cadre de la fenêtre : onglets (en haut ou dans un rail), barre
//! d'outils, boutons de la fenêtre et zone de page.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, MouseButton,
    Pixels, Stateful, Transformation, Window, WindowControlArea, canvas, div, percentage,
    prelude::*, px, rgb,
};
use titanfox_ipc::Rect;

use super::{Browser, EngineState, Mode, Tab, TabContent, UpdateStatus, is_web_url};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::TabLayout;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, icon_button, icon_button_disabled};

/// Marge entre la zone de page et le bord de la fenêtre.
const CONTENT_INSET: Pixels = px(6.);
const RAIL_WIDTH: Pixels = px(248.);
const RAIL_WIDTH_COLLAPSED: Pixels = px(56.);

/// Convertit un rectangle en pixels logiques (repère de la fenêtre) en
/// pixels physiques, l'unité du moteur.
fn to_physical(bounds: Bounds<Pixels>, scale: f32) -> Rect {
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
    pub(super) fn render_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface_container)
            .text_color(theme.on_surface)
            .body_medium();
        // Dessinée en dernier, la boîte de dialogue recouvre le reste.
        let overlay = self.render_install_dialog(window, cx);
        if let Mode::App(_) = &self.mode {
            let strip = (self.tabs.len() > 1).then(|| self.render_tab_strip_compact(cx));
            return root
                .child(self.render_app_bar(window, cx))
                .children(strip)
                .child(self.render_content(false, window, cx))
                .children(overlay);
        }
        let root = match self.settings().tab_layout {
            TabLayout::Horizontal => root
                .child(self.render_tab_strip(window, cx))
                .child(self.render_toolbar(false, window, cx))
                .child(self.render_content(false, window, cx)),
            TabLayout::Vertical => root.child(self.render_toolbar(true, window, cx)).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_rail(cx))
                    .child(self.render_content(true, window, cx)),
            ),
        };
        root.children(overlay)
    }

    // --- Onglets ---------------------------------------------------------

    fn tab_icon(tab: &Tab, theme: &Theme, active: bool) -> AnyElement {
        let color = if active { theme.on_secondary_container } else { theme.on_surface_variant };
        if tab.loading {
            return icon(Icon::Progress, px(16.), theme.primary)
                .with_animation(
                    ("tab-spinner", tab.id),
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                )
                .into_any_element();
        }
        let glyph = match &tab.content {
            TabContent::Page(InternalPage::NewTab) => Icon::Tab,
            TabContent::Page(InternalPage::History) => Icon::History,
            TabContent::Page(InternalPage::Bookmarks) => Icon::Bookmarks,
            TabContent::Page(InternalPage::Settings) => Icon::Settings,
            TabContent::Page(InternalPage::Updates) => Icon::NewReleases,
            TabContent::Web if tab.crashed.is_some() => Icon::Error,
            TabContent::Web if tab.hibernated => Icon::Bedtime,
            TabContent::Web => Icon::Public,
        };
        icon(glyph, px(16.), color).into_any_element()
    }

    /// Un onglet ; `compact` : réduit à son icône (rail replié).
    fn render_tab(&self, index: usize, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let tab = &self.tabs[index];
        let id = tab.id;
        let active = index == self.active;
        let content = if active { theme.on_secondary_container } else { theme.on_surface_variant };
        // Un onglet en veille est estompé.
        let content = if tab.hibernated && !active { content.opacity(0.6) } else { content };
        let hover = theme.hover(content);

        let mut element = div()
            .id(("tab", id))
            .occlude()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(shape::MEDIUM)
            .text_color(content)
            .on_click(cx.listener(move |this, _, window, cx| this.activate_id(id, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab_id(id, window, cx)),
            )
            .child(Self::tab_icon(tab, &theme, active));
        element = if active {
            element.bg(theme.secondary_container)
        } else {
            element.hover(move |style| style.bg(hover))
        };
        if compact {
            return element.w(px(40.)).justify_center();
        }

        let close_hover = theme.pressed(content);
        element
            .px(px(10.))
            .child(div().flex_1().min_w_0().truncate().label_large().child(tab.display_title()))
            .child(
                div()
                    .id(("tab-close", id))
                    .size(px(20.))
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
                    .child(icon(Icon::Close, px(14.), content)),
            )
    }

    fn render_tab_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, false, cx).flex_1().min_w(px(40.)).max_w(px(232.)))
            .collect();
        div()
            .h(px(44.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(8.))
                    .children(tabs)
                    .child(
                        icon_button("new-tab", Icon::Add, &theme)
                            .occlude()
                            .size(px(32.))
                            .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
                    ),
            )
            // Toujours un peu de place pour attraper la fenêtre.
            .child(div().w(px(40.)).flex_none())
            .child(Self::window_controls(&theme, window))
    }

    /// Onglets d'une application web, quand elle en ouvre plusieurs.
    fn render_tab_strip_compact(&mut self, cx: &mut Context<Self>) -> Div {
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, false, cx).flex_1().min_w(px(40.)).max_w(px(200.)))
            .collect();
        div().h(px(40.)).w_full().flex_none().flex().items_center().gap(px(4.)).px(px(8.)).children(tabs)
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
            .h(px(40.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(10.))
            .window_control_area(WindowControlArea::Drag)
            .child(match icon_image {
                Some(image) => gpui::img(image).size(px(20.)).flex_none().into_any_element(),
                None => icon(Icon::Web, px(20.), theme.primary).into_any_element(),
            })
            .child(Self::nav_button(
                &theme,
                "back",
                Icon::ArrowBack,
                can_back,
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            ))
            .child(Self::nav_button(
                &theme,
                "reload",
                Icon::Refresh,
                can_reload,
                cx.listener(|this, _, _, cx| this.reload(cx)),
            ))
            .child(div().flex_1().min_w_0().truncate().title_small().text_color(theme.on_surface).child(title))
            .child(
                icon_button("open-in-browser", Icon::OpenInNew, &theme).occlude().on_click(cx.listener(
                    |this, _, _, cx| {
                        let url = this.tabs[this.active].url.clone();
                        crate::open_in_main_window(url, cx);
                    },
                )),
            )
            .child(div().w(px(24.)).flex_none())
            .child(Self::window_controls(&theme, window))
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let collapsed = self.settings().rail_collapsed;
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, collapsed, cx).h(px(40.)).flex_none())
            .collect();

        let new_tab = if collapsed {
            icon_button("new-tab", Icon::Add, &theme).size(px(40.))
        } else {
            let hover = theme.hover(theme.on_surface_variant);
            div()
                .id("new-tab")
                .h(px(40.))
                .w_full()
                .px(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(shape::MEDIUM)
                .text_color(theme.on_surface_variant)
                .label_large()
                .hover(move |style| style.bg(hover))
                .child(icon(Icon::Add, px(18.), theme.on_surface_variant))
                .child("Nouvel onglet")
        }
        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)));

        div()
            .w(if collapsed { RAIL_WIDTH_COLLAPSED } else { RAIL_WIDTH })
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(8.))
            .pb(px(8.))
            .child(
                div()
                    .id("rail-tabs")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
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

        let mut bar = div().h(px(48.)).w_full().flex_none().flex().items_center().gap(px(2.)).pl(px(8.));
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
            .child(Self::nav_button(
                &theme,
                "back",
                Icon::ArrowBack,
                can_back,
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            ))
            .child(Self::nav_button(
                &theme,
                "forward",
                Icon::ArrowForward,
                can_forward,
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            ))
            .child(Self::nav_button(
                &theme,
                "reload",
                Icon::Refresh,
                can_reload,
                cx.listener(|this, _, _, cx| this.reload(cx)),
            ))
            .child(self.render_address_bar(window, cx))
            .children(self.render_update_chip(cx))
            .child(self.render_shield(cx))
            .child(
                icon_button("bookmarks", Icon::Bookmarks, &theme).occlude().on_click(cx.listener(
                    |this, _, window, cx| this.show_page(InternalPage::Bookmarks, window, cx),
                )),
            )
            .child(
                icon_button("history", Icon::History, &theme).occlude().on_click(cx.listener(
                    |this, _, window, cx| this.show_page(InternalPage::History, window, cx),
                )),
            )
            .child(
                icon_button("settings", Icon::Settings, &theme).occlude().on_click(cx.listener(
                    |this, _, window, cx| this.show_page(InternalPage::Settings, window, cx),
                )),
            );

        if is_title_bar {
            bar.child(div().w(px(40.)).flex_none()).child(Self::window_controls(&theme, window))
        } else {
            bar.pr(px(8.))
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

        let mut bar = div()
            .occlude()
            .flex_1()
            .min_w_0()
            .h(px(36.))
            .mx(px(4.))
            .pl(px(12.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .border_2()
            .body_medium()
            .text_color(theme.on_surface);
        bar = if focused {
            bar.bg(theme.surface).border_color(theme.primary)
        } else {
            bar.bg(theme.surface_container_highest).border_color(theme.surface_container_highest)
        };
        bar = bar.child(icon(lead, px(18.), lead_color)).child(self.address.clone());

        if tab.is_web() && (tab.zoom - 1.0).abs() > 0.001 {
            bar = bar.child(
                div()
                    .id("zoom")
                    .h(px(24.))
                    .px(px(8.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
                    .label_medium()
                    .on_click(cx.listener(|this, _, _, cx| this.zoom(None, cx)))
                    .child(format!("{} %", (tab.zoom * 100.0).round() as i32)),
            );
        }
        if tab.is_web() && is_web_url(&tab.url) && !tab.hibernated {
            let hover = theme.hover(theme.on_surface_variant);
            bar = bar.child(
                div()
                    .id("install-app")
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _, window, cx| this.start_install(window, cx)))
                    .child(icon(Icon::Install, px(20.), theme.on_surface_variant)),
            );
        }
        if tab.is_web() && is_web_url(&tab.url) {
            let (glyph, color) = if self.is_bookmarked(&tab.url) {
                (Icon::StarFill, theme.primary)
            } else {
                (Icon::Star, theme.on_surface_variant)
            };
            let hover = theme.hover(color);
            bar = bar.child(
                div()
                    .id("bookmark")
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_bookmark(cx)))
                    .child(icon(glyph, px(20.), color)),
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
                .h(px(32.))
                .px(px(12.))
                .mx(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(theme.tertiary)
                .text_color(theme.surface)
                .label_medium()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_page(InternalPage::Updates, window, cx)
                }))
                .child(icon(Icon::Update, px(18.), theme.surface))
                .child(format!("Version {version}")),
        )
    }

    /// Bouclier du bloqueur, avec le nombre de requêtes bloquées sur la page.
    fn render_shield(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let enabled = self.settings().adblock_enabled;
        let blocked = self.tabs[self.active].blocked;
        let open_settings = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
            this.show_page(InternalPage::Settings, window, cx)
        });
        if !enabled || blocked == 0 {
            let glyph = if enabled { Icon::ShieldFill } else { Icon::Shield };
            return icon_button("shield", glyph, &theme).occlude().on_click(open_settings);
        }
        let hover = theme.hovered(theme.primary_container, theme.on_primary_container);
        div()
            .id("shield")
            .occlude()
            .h(px(32.))
            .pl(px(8.))
            .pr(px(10.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .bg(theme.primary_container)
            .text_color(theme.on_primary_container)
            .label_medium()
            .hover(move |style| style.bg(hover))
            .on_click(open_settings)
            .child(icon(Icon::ShieldFill, px(18.), theme.on_primary_container))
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
        let tab = &self.tabs[self.active];
        let panel = div().size_full().rounded(shape::SMALL).bg(theme.surface).overflow_hidden();

        let inner = match (&tab.content, &self.engine_state) {
            (TabContent::Page(page), _) => panel.child(self.render_page(*page, window, cx)),
            // La boîte de dialogue d'installation recouvre la page : le
            // moteur, dessiné au-dessus de la fenêtre, est masqué pendant ce temps.
            (TabContent::Web, _) if self.install.is_some() => panel,
            (TabContent::Web, EngineState::Failed(reason)) => panel.child(Self::message_panel(
                &theme,
                Icon::Error,
                "Le moteur de rendu s'est arrêté",
                reason.clone(),
                filled_button("restart-engine", "Relancer le moteur", &theme)
                    .on_click(cx.listener(|this, _, window, cx| this.spawn_engine(window, cx))),
            )),
            (TabContent::Web, _) if tab.crashed.is_some() => panel.child(Self::message_panel(
                &theme,
                Icon::Error,
                "Cette page a planté",
                tab.crashed.clone().unwrap_or_default(),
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

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .pr(CONTENT_INSET)
            .pb(CONTENT_INSET)
            .pl(if beside_rail { px(0.) } else { CONTENT_INSET })
            .child(inner)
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
                .p(px(24.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(icon(glyph, px(40.), theme.error))
                .child(div().title_large().text_color(theme.on_surface).child(title))
                .child(
                    div()
                        .body_medium()
                        .text_center()
                        .text_color(theme.on_surface_variant)
                        .child(detail),
                )
                .child(div().pt(px(8.)).child(action)),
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
