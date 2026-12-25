//! Bord à bord (Mac) : la fenêtre prend tout l'écran, bande de la barre des
//! menus comprise, et l'encoche coupe la barre unique en deux.
//!
//! macOS n'y laisse entrer ni une fenêtre ordinaire (la barre des menus passe
//! devant), ni son plein écran : c'est le « plein écran simple » de GPUI, sans
//! bureau à part. La barre des menus et le Dock restent cachés tant que
//! TitanFox est devant ; l'heure et la batterie passent dans la barre.
//!
//! `TITANFOX_ENCOCHE=gauche,largeur,hauteur` simule une encoche, sur tous les
//! systèmes (essais) ; `0,0,0` : un écran qui n'en a pas.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Anchor, AnyElement, Bounds, Context, Div, Pixels, Task, Window, anchored, deferred, div, point, prelude::*, px};
use titanfox_ipc::Rect;

use super::{Browser, Mode};
use crate::assets::Icon;
use crate::platform::{self, Battery, Notch};
use crate::settings::{TabLayout, TabsSide};
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::{filled_button, icon, icon_button, text_button};

const TICK: Duration = Duration::from_secs(10);
/// La batterie change lentement : relue une fois sur six.
const BATTERY_TICKS: u32 = 6;
/// Marge des bords : les coins de l'écran sont arrondis.
const MARGIN: f32 = 12.;
const PROMPT_WIDTH: f32 = 400.;

#[derive(Default)]
pub(super) struct Edge {
    requested: bool,
    /// La fenêtre couvre l'écran.
    pub(super) shown: bool,
    clock: String,
    battery: Option<Battery>,
    ticker: Option<Task<()>>,
    pub(super) prompt_rect: Rc<Cell<Option<Rect>>>,
}

/// Encoche simulée par `TITANFOX_ENCOCHE`.
fn simulated() -> Option<Notch> {
    let value = std::env::var("TITANFOX_ENCOCHE").ok()?;
    let mut parts = value.split(',').filter_map(|part| part.trim().parse::<f32>().ok());
    Some(Notch { left: parts.next()?, width: parts.next()?, height: parts.next()? })
}

pub(super) fn supported() -> bool {
    cfg!(target_os = "macos") || std::env::var_os("TITANFOX_ENCOCHE").is_some()
}

fn notch(window: &Window) -> Option<Notch> {
    simulated().or_else(|| platform::notch(window)).filter(|notch| notch.width > 0.)
}

/// Largeurs de part et d'autre de l'encoche, marges et `status` (heure,
/// batterie, à droite) déduites.
fn halves(room: f32, notch: Notch, status: f32) -> (f32, f32) {
    let right = room - notch.left - notch.width;
    ((notch.left - 2. * MARGIN).max(0.), (right - 2. * MARGIN - status).max(0.))
}

impl Browser {
    fn edge_wanted(&self) -> bool {
        supported() && self.settings().edge_to_edge && matches!(self.mode, Mode::Main | Mode::Window | Mode::Private)
    }

    /// Accorde la fenêtre au réglage ; appelé à chaque affichage.
    pub(super) fn sync_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.edge_wanted();
        // Dans le plein écran de macOS, le changement attend sa sortie.
        if wanted != self.edge.requested && self.visible && !window.is_fullscreen() {
            self.edge.requested = wanted;
            if cfg!(target_os = "macos") && window.is_simple_fullscreen() != wanted {
                window.toggle_simple_fullscreen();
            }
        }
        let shown = if cfg!(target_os = "macos") { window.is_simple_fullscreen() } else { self.edge.requested };
        if shown {
            // Autre écran branché ou débranché.
            platform::fill_screen(window);
        }
        if shown == self.edge.shown {
            return;
        }
        self.edge.shown = shown;
        log::info!("bord à bord : {}", if shown { "activé" } else { "quitté" });
        if !shown {
            self.edge.ticker = None;
            #[cfg(target_os = "macos")]
            self.mac_window_buttons_top.set(None);
            return;
        }
        platform::hide_menu_bar();
        self.edge.clock = super::pages::clock();
        self.edge.ticker = Some(cx.spawn(async move |this, cx| {
            for tick in 0u32.. {
                if tick % BATTERY_TICKS == 0 {
                    let battery = cx.background_executor().spawn(async { platform::battery() }).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.edge.battery != battery {
                            this.edge.battery = battery;
                            cx.notify();
                        }
                    });
                }
                cx.background_executor().timer(TICK).await;
                let alive = this.update(cx, |this, cx| {
                    let clock = super::pages::clock();
                    if this.edge.clock != clock {
                        this.edge.clock = clock;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    pub(super) fn toggle_edge(&mut self, cx: &mut Context<Self>) {
        if !supported() {
            return;
        }
        self.update_settings(cx, |s| {
            s.edge_to_edge = !s.edge_to_edge;
            s.edge_prompt_done = true;
        });
    }

    /// Bande noire à hauteur de l'encoche, au-dessus d'une page affichée seule.
    pub(super) fn edge_guard(&self, window: &Window) -> Option<Div> {
        let notch = self.edge.shown.then(|| notch(window)).flatten()?;
        Some(div().h(px(notch.height)).w_full().flex_none().bg(gpui::black()))
    }

    pub(super) fn edge_bar_height() -> Pixels {
        sp(40.)
    }

    /// Heure, batterie et sortie du mode ; largeur fixe, déduite de la barre.
    fn edge_status_width(&self) -> Pixels {
        sp(if self.edge.battery.is_some() { 156. } else { 92. })
    }

    fn render_edge_status(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let color = theme.on_surface_variant;
        let battery = self.edge.battery.map(|battery| {
            let level = f32::from(battery.percent) / 100.;
            let fill = if battery.charging { theme.primary } else if battery.percent <= 15 { theme.error } else { color };
            div()
                .flex()
                .items_center()
                .gap(sp(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(1.))
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(11.))
                                .p(px(1.5))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(color)
                                .child(div().h_full().w(gpui::relative(level.max(0.06))).rounded(px(1.)).bg(fill)),
                        )
                        .child(div().w(px(1.5)).h(px(4.)).rounded_full().bg(color)),
                )
                .child(format!("{} %", battery.percent))
        });
        div()
            .w(self.edge_status_width())
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(sp(10.))
            .label_medium()
            .text_color(color)
            .children(battery)
            .child(self.edge.clock.clone())
            .child(
                icon_button("edge-exit", Icon::FullscreenExit, theme)
                    .size(sp(30.))
                    .occlude()
                    .tooltip(crate::ui::tooltip("Quitter le bord à bord (rend la barre des menus et le Dock)"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_edge(cx))),
            )
    }

    /// La barre du haut, coupée par l'encoche.
    pub(super) fn render_edge_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let vertical = self.settings().tab_layout == TabLayout::Vertical;
        let tabs_first = !vertical && self.settings().tabs_side == TabsSide::Left;
        let room = window.viewport_size().width;
        let status_width = self.edge_status_width();
        let status = self.render_edge_status(&theme, cx);
        let row = |height: Pixels| div().h(height).w_full().flex_none().flex().items_center().px(px(MARGIN)).bg(self.frame_color(cx));
        let Some(notch) = notch(window) else {
            // Écran sans encoche : la barre est d'un seul tenant.
            let row = row(Self::edge_bar_height());
            if vertical {
                let tools = self.render_toolbar(Some(room - px(2. * MARGIN) - status_width), window, cx);
                return row.child(tools).child(status);
            }
            let room = (room - px(2. * MARGIN) - status_width).max(px(1.));
            return self.merged_halves(row, px(MARGIN), room, window, cx).child(status);
        };
        let (left, right) = halves(f32::from(room), notch, f32::from(status_width));
        let row = row(Self::edge_bar_height().max(px(notch.height)));
        // De la marge à l'encoche, elle comprise, marge ensuite.
        let gap = div().w(px(notch.width + 2. * MARGIN)).h_full().flex_none();
        let half = |width: f32| div().w(px(width)).h_full().flex_none().flex().items_center().overflow_hidden();
        if vertical {
            let tools = self.render_toolbar(Some(px(left)), window, cx);
            return row.child(half(left).child(tools)).child(gap).child(half(right)).child(status);
        }
        let tools = self.render_toolbar(Some(px(if tabs_first { right } else { left })), window, cx);
        let tabs = self.render_tab_list(true, window, cx);
        if tabs_first {
            row.child(half(left).child(tabs)).child(gap).child(half(right).child(tools)).child(status)
        } else {
            row.child(half(left).child(tools)).child(gap).child(half(right).child(tabs)).child(status)
        }
    }

    /// Proposition affichée une seule fois, sur Mac.
    pub(super) fn render_edge_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.settings();
        let shown = supported()
            && self.mode == Mode::Main
            && !settings.edge_prompt_done
            && !settings.edge_to_edge
            && self.fullscreen.is_none()
            && self.update_toast.is_none();
        if !shown {
            if self.edge.prompt_rect.take().is_some() {
                self.sync_occlusion();
            }
            return None;
        }
        let theme = Theme::get(cx);
        let text = if notch(window).is_some() {
            "TitanFox peut occuper tout l'écran, autour de l'encoche : l'adresse d'un côté, les onglets de l'autre. \
             La page gagne la hauteur de la barre des menus et d'une ligne d'onglets."
        } else {
            "TitanFox peut occuper tout l'écran, avec l'adresse et les onglets sur une seule ligne, à la place de la barre des menus."
        };
        let card = div()
            .w(px(PROMPT_WIDTH))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .child(icon(Icon::Fullscreen, ic(22.), theme.primary))
                    .child(div().title_small().text_color(theme.on_surface).child("Nouveau : bord à bord")),
            )
            .child(div().body_medium().text_color(theme.on_surface_variant).child(text))
            .child(div().body_small().text_color(theme.on_surface_variant).child(
                "La barre des menus et le Dock sont cachés tant que TitanFox est devant ; l'heure et la batterie restent en haut à \
                 droite. Pour revenir : le bouton à côté de l'heure, ⌃⌘E, ou Réglages › Onglets.",
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(sp(4.))
                    .child(text_button("edge-prompt-no", "Non merci", theme.primary).h(sp(32.)).on_click(cx.listener(
                        |this, _, _, cx| this.update_settings(cx, |s| s.edge_prompt_done = true),
                    )))
                    .child(
                        filled_button("edge-prompt-yes", "Essayer", &theme)
                            .h(sp(32.))
                            .px(sp(16.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_edge(cx))),
                    ),
            );
        let card = self
            .floating(card, self.edge.prompt_rect.clone(), window, cx)
            .bg(theme.surface_container_high)
            .shadow_xl();
        let position = self.content_area.get().map_or_else(
            || point(window.viewport_size().width - sp(20.), sp(110.)),
            |area: Bounds<Pixels>| point(area.origin.x + area.size.width - sp(20.), area.origin.y + sp(14.)),
        );
        Some(
            deferred(anchored().position(position).anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.)).child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_goes_under_the_notch() {
        // Écran de 1470 points, encoche de 200 au milieu.
        let notch = Notch { left: 635., width: 200., height: 33. };
        let (left, right) = halves(1470., notch, 156.);
        assert_eq!((left, right), (611., 455.));
        assert!(MARGIN + left <= notch.left);
        assert_eq!(1470. - MARGIN - 156. - right, notch.left + notch.width + MARGIN);
        assert_eq!(halves(300., Notch { left: 10., width: 200., height: 33. }, 156.), (0., 0.));
    }
}
