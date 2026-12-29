//! Bord à bord (Mac) : la fenêtre prend tout l'écran, bande de la barre des
//! menus comprise, et l'encoche coupe la barre unique en deux.
//!
//! macOS n'y laisse entrer ni une fenêtre ordinaire (la barre des menus passe
//! devant), ni son plein écran : c'est le « plein écran simple » de GPUI, sans
//! bureau à part. La barre des menus reste cachée tant que la fenêtre est
//! devant ; l'heure, la batterie et les trois boutons de la fenêtre passent
//! dans la barre. Le Dock est caché aussi, ou gardé : c'est demandé à la
//! première utilisation.
//!
//! Un seul réglage pour le navigateur, et un par application web (PWA).
//!
//! `TITANFOX_ENCOCHE=gauche,largeur,hauteur` simule une encoche, sur tous les
//! systèmes (essais) ; `0,0,0` : un écran qui n'en a pas.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Anchor, AnyElement, Bounds, Context, Div, Pixels, Stateful, Task, Window, anchored, deferred, div, point, prelude::*, px};
use titanfox_ipc::Rect;

use super::{Browser, InternalPage, Mode};
use crate::assets::Icon;
use crate::platform::{self, Battery, Notch, PowerSaving};
use crate::settings::{TabLayout, TabsSide};
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::{filled_button, icon, text_button};

const TICK: Duration = Duration::from_secs(10);
/// La batterie change lentement : relue une fois sur trois.
const BATTERY_TICKS: u32 = 3;
/// Marge des bords : les coins de l'écran sont arrondis.
const MARGIN: f32 = 12.;
/// Fermer, réduire, quitter le mode : trois pastilles et leur marge.
const LIGHTS: f32 = 3. * 12. + 2. * 8. + 10.;
const PROMPT_WIDTH: f32 = 400.;

#[derive(Default)]
pub(super) struct Edge {
    requested: bool,
    /// La fenêtre couvre l'écran.
    pub(super) shown: bool,
    keeps_dock: bool,
    recheck: Option<Task<()>>,
    clock: String,
    battery: Option<Battery>,
    /// Mac branché ou débranché : la batterie est relue sans attendre.
    pub(super) battery_changed: bool,
    battery_reading: Option<Task<()>>,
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

/// Largeurs de part et d'autre de l'encoche ; marges, boutons de la fenêtre
/// (à gauche) et `status` (heure, batterie, à droite) déduits.
fn halves(room: f32, notch: Notch, status: f32) -> (f32, f32) {
    let right = room - notch.left - notch.width;
    ((notch.left - 2. * MARGIN - LIGHTS).max(0.), (right - 2. * MARGIN - status).max(0.))
}

impl Browser {
    pub(super) fn edge_wanted(&self) -> bool {
        supported()
            && match &self.mode {
                Mode::Main | Mode::Window | Mode::Private => self.settings().edge_to_edge,
                Mode::App(app) => self.settings().edge_apps.contains(&app.start_url),
                Mode::Viewer { .. } => false,
            }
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
        // Une vidéo en plein écran prend aussi la place du Dock.
        let keep_dock = self.settings().edge_keep_dock && self.fullscreen.is_none();
        if shown {
            // Autre écran branché ou débranché, Dock agrandi ou déplacé.
            platform::fill_screen(window, keep_dock);
        }
        if std::mem::take(&mut self.edge.battery_changed) && shown {
            self.edge.battery_reading = Some(cx.spawn(async move |this, cx| {
                let battery = cx.background_executor().spawn(async { platform::battery() }).await;
                let _ = this.update(cx, |this, cx| {
                    this.edge.battery = battery;
                    cx.notify();
                });
            }));
        }
        let dock_changed = std::mem::replace(&mut self.edge.keeps_dock, keep_dock) != keep_dock;
        if shown && (dock_changed || shown != self.edge.shown) {
            // macOS annonce la place du Dock un peu après l'avoir montré ou caché.
            self.edge.recheck = Some(cx.spawn(async move |this, cx| {
                for delay in [300, 1200] {
                    cx.background_executor().timer(Duration::from_millis(delay)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }));
        }
        if shown == self.edge.shown {
            if shown && dock_changed && window.is_window_active() {
                platform::edge_screen(window, Some(keep_dock));
            }
            return;
        }
        self.edge.shown = shown;
        log::info!("bord à bord : {}", if shown { "activé" } else { "quitté" });
        if !shown {
            self.edge.ticker = None;
            platform::edge_screen(window, None);
            #[cfg(target_os = "macos")]
            self.mac_window_buttons_top.set(None);
            return;
        }
        platform::edge_screen(window, Some(keep_dock));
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
                    // Avec le Dock, sa taille a pu changer.
                    if this.edge.clock != clock || this.edge.keeps_dock {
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
        if let Mode::App(app) = &self.mode {
            let app = app.start_url.clone();
            self.update_settings(cx, |s| {
                if !s.edge_apps.remove(&app) {
                    s.edge_apps.insert(app);
                }
            });
            return;
        }
        self.update_settings(cx, |s| {
            s.edge_to_edge = !s.edge_to_edge;
            s.edge_prompt_done = true;
        });
    }

    pub(super) fn set_edge_dock(&mut self, keep: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.edge_keep_dock = keep;
            s.edge_dock_asked = true;
        });
    }

    /// La fenêtre passe devant ou derrière : la barre des menus et le Dock, communs à
    /// toutes les fenêtres de TitanFox, suivent son mode.
    pub(super) fn on_window_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keeps_dock = self.edge.shown && self.edge.keeps_dock;
        if window.is_window_active() || keeps_dock {
            platform::edge_screen(window, self.edge.shown.then_some(keeps_dock));
        }
        // Couleur des boutons de la fenêtre.
        if self.edge.shown {
            cx.notify();
        }
    }

    /// Boutons de la fenêtre : macOS retire les siens avec la bordure.
    fn render_edge_lights(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let active = window.is_window_active();
        let light = |id: &'static str, color: u32, glyph: Icon, tip: &'static str| {
            div()
                .id(id)
                // Zone de clic plus grande que la pastille.
                .w(px(20.))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(crate::ui::tooltip(tip))
                .child(
                    div()
                        .size(px(12.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if active { gpui::rgb(color).into() } else { theme.outline_variant })
                        .group_hover("edge-lights", move |style| style.bg(gpui::rgb(color)))
                        .child(div().opacity(0.).group_hover("edge-lights", |style| style.opacity(0.65)).child(icon(glyph, px(9.), gpui::black()))),
                )
        };
        div()
            .id("edge-lights")
            // Masque la barre dessous ; les pastilles, elles, laissent le
            // survol arriver jusqu'ici : leurs symboles s'affichent ensemble.
            .occlude()
            .group("edge-lights")
            // Les zones débordent de 4 points autour des pastilles.
            .ml(px(-4.))
            .w(px(LIGHTS + 4.))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .child(light("edge-close", 0xFF5F57, Icon::Close, "Fermer la fenêtre").on_click(cx.listener(|this, _, window, cx| {
                if this.should_close(window, cx) {
                    window.remove_window();
                }
            })))
            .child(light("edge-minimize", 0xFEBC2E, Icon::Minimize, "Réduire dans le Dock").on_click(cx.listener(|_, _, window, _| {
                if cfg!(target_os = "macos") {
                    platform::minimize_borderless(window);
                } else {
                    window.minimize_window();
                }
            })))
            .child(
                light("edge-exit", 0x28C840, Icon::FullscreenExit, "Quitter le bord à bord (rend la barre des menus)")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_edge(cx))),
            )
    }

    /// Bande noire à hauteur de l'encoche, au-dessus d'une page affichée seule.
    pub(super) fn edge_guard(&self, window: &Window) -> Option<Div> {
        let notch = self.edge.shown.then(|| notch(window)).flatten()?;
        Some(div().h(px(notch.height)).w_full().flex_none().bg(gpui::black()))
    }

    pub(super) fn edge_bar_height() -> Pixels {
        sp(40.)
    }

    /// Heure et batterie ; largeur fixe, déduite de la barre.
    fn edge_status_width(&self) -> Pixels {
        let leaf = if self.power_saving.is_some() { 20. } else { 0. };
        let bolt = if self.edge.battery.is_some_and(|battery| battery.charging) { 14. } else { 0. };
        sp(leaf + bolt + if self.edge.battery.is_some() { 112. } else { 48. })
    }

    /// Une feuille y dit l'économie d'énergie : verte quand TitanFox économise,
    /// grise si son réglage est coupé. Batterie jaune en mode économie
    /// d'énergie, comme dans macOS.
    fn render_edge_status(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let color = theme.on_surface_variant;
        let low_power = self.power_saving == Some(PowerSaving::EnergySaver);
        let saving = self.memory_saver_active();
        let green: gpui::Hsla = gpui::rgb(0x34A853).into();
        let leaf = self.power_saving.map(|reason| {
            let reason = match reason {
                PowerSaving::Battery => "Sur batterie",
                PowerSaving::EnergySaver => "Mode économie d'énergie",
            };
            let tip = if saving {
                format!("{reason} : TitanFox économise (onglets inactifs déchargés après 10 minutes). Cliquer pour régler.")
            } else {
                format!("{reason} : l'économie automatique de TitanFox est coupée. Cliquer pour régler.")
            };
            div()
                .id("edge-saving")
                .h_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .tooltip(crate::ui::tooltip(tip))
                .child(icon(Icon::EnergySavingsLeaf, px(15.), if saving { green } else { color }))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.settings_category = super::settings_page::PERFORMANCE_CATEGORY;
                    this.show_page(InternalPage::Settings, window, cx);
                }))
        });
        let battery = self.edge.battery.map(|battery| {
            let level = f32::from(battery.percent) / 100.;
            let fill = if low_power { gpui::rgb(0xF5B800).into() } else if battery.charging { green } else if battery.percent <= 15 { theme.error } else { color };
            div()
                .flex()
                .items_center()
                .gap(sp(5.))
                // Branché : un éclair, comme dans macOS.
                .children(battery.charging.then(|| icon(Icon::Bolt, px(14.), green).mx(px(-2.))))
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
            .children(leaf)
            .children(battery)
            .child(self.edge.clock.clone())
    }

    /// La barre du haut, coupée par l'encoche. Avec la barre unique, adresse
    /// d'un côté et onglets de l'autre ; sinon, seulement les onglets, et la
    /// barre d'adresse suit sur sa ligne.
    pub(super) fn render_edge_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let vertical = self.settings().tab_layout == TabLayout::Vertical;
        let unified = self.settings().tabs_in_toolbar;
        let tabs_first = !vertical && self.settings().tabs_side == TabsSide::Left;
        let room = window.viewport_size().width;
        let status_width = self.edge_status_width();
        let status = self.render_edge_status(&theme, cx);
        let lights = self.render_edge_lights(window, cx);
        let frame = self.frame_color(cx);
        let row = move |height: Pixels| div().h(height).w_full().flex_none().flex().items_center().px(px(MARGIN)).bg(frame).child(lights);
        let Some(notch) = notch(window) else {
            // Écran sans encoche : la barre est d'un seul tenant.
            let row = row(Self::edge_bar_height());
            if vertical {
                let tools = self.render_toolbar(Some(room - px(2. * MARGIN + LIGHTS) - status_width), window, cx);
                return row.child(tools).child(status);
            }
            if !unified {
                return row.child(self.render_tab_list(true, window, cx)).child(status);
            }
            let room = (room - px(2. * MARGIN + LIGHTS) - status_width).max(px(1.));
            return self.merged_halves(row, px(MARGIN + LIGHTS), room, window, cx).child(status);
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
        if !unified {
            let (before, after) = self.render_tabs_around(px(left), px(right), window, cx);
            return row.child(before).child(gap).child(after).child(status);
        }
        let tools = self.render_toolbar(Some(px(if tabs_first { right } else { left })), window, cx);
        let tabs = self.render_tab_list(true, window, cx);
        if tabs_first {
            row.child(half(left).child(tabs)).child(gap).child(half(right).child(tools)).child(status)
        } else {
            row.child(half(left).child(tools)).child(gap).child(half(right).child(tabs)).child(status)
        }
    }

    /// La même pour une application web : titre et navigation d'un côté de
    /// l'encoche, outils de l'autre.
    pub(super) fn render_edge_app_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let status = self.render_edge_status(&theme, cx);
        let lights = self.render_edge_lights(window, cx);
        let start = self.app_bar_start(cx);
        let tools = self.app_bar_tools(cx);
        let row = div().w_full().flex_none().flex().items_center().px(px(MARGIN)).bg(self.frame_color(cx)).child(lights);
        let Some(notch) = notch(window) else {
            return row.h(Self::edge_bar_height()).child(start.flex_1().min_w_0()).child(tools).child(status);
        };
        let (left, right) = halves(f32::from(window.viewport_size().width), notch, f32::from(self.edge_status_width()));
        row.h(Self::edge_bar_height().max(px(notch.height)))
            .child(start.w(px(left)).flex_none().overflow_hidden())
            .child(div().w(px(notch.width + 2. * MARGIN)).h_full().flex_none())
            .child(div().w(px(right)).flex_none().flex().justify_end().overflow_hidden().child(tools))
            .child(status)
    }

    /// Proposition affichée une seule fois, sur Mac ; puis, le mode activé, la
    /// question du Dock.
    pub(super) fn render_edge_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.settings();
        let dock = self.edge.shown && !settings.edge_dock_asked;
        let mode = supported() && self.mode == Mode::Main && !settings.edge_prompt_done && !settings.edge_to_edge;
        if !(dock || mode) || self.fullscreen.is_some() || self.update_toast.is_some() {
            if self.edge.prompt_rect.take().is_some() {
                self.sync_occlusion();
            }
            return None;
        }
        let theme = Theme::get(cx);
        let text = if dock {
            "Caché, la page gagne toute sa place. Gardé, vos applications restent à portée de clic et TitanFox s'arrête à son bord."
        } else if notch(window).is_some() {
            "TitanFox peut occuper tout l'écran, autour de l'encoche : vos onglets prennent la place de la barre des menus. \
             Avec la barre unique (Réglages › Onglets), l'adresse les y rejoint et la page gagne encore une ligne."
        } else {
            "TitanFox peut occuper tout l'écran : vos onglets prennent la place de la barre des menus."
        };
        let (title, note) = if dock {
            ("Et le Dock ?", "Se change à tout moment dans Réglages › Onglets.")
        } else {
            (
                "Nouveau : bord à bord",
                "La barre des menus est cachée tant que TitanFox est devant ; l'heure et la batterie restent en haut à droite. \
                 Pour revenir : le bouton vert, ⌃⌘E, ou Réglages › Onglets.",
            )
        };
        let (no, yes) = if dock {
            (
                text_button("edge-dock-keep", "Garder le Dock", theme.primary).on_click(cx.listener(|this, _, _, cx| this.set_edge_dock(true, cx))),
                filled_button("edge-dock-hide", "Cacher le Dock", &theme).on_click(cx.listener(|this, _, _, cx| this.set_edge_dock(false, cx))),
            )
        } else {
            (
                text_button("edge-prompt-no", "Non merci", theme.primary)
                    .on_click(cx.listener(|this, _, _, cx| this.update_settings(cx, |s| s.edge_prompt_done = true))),
                filled_button("edge-prompt-yes", "Essayer", &theme).on_click(cx.listener(|this, _, _, cx| this.toggle_edge(cx))),
            )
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
                    .child(div().title_small().text_color(theme.on_surface).child(title)),
            )
            .child(div().body_medium().text_color(theme.on_surface_variant).child(text))
            .child(div().body_small().text_color(theme.on_surface_variant).child(note))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(sp(4.))
                    .child(no.h(sp(32.)))
                    .child(yes.h(sp(32.)).px(sp(16.))),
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
        let (left, right) = halves(1470., notch, 112.);
        assert_eq!((left, right), (549., 499.));
        assert!(MARGIN + LIGHTS + left <= notch.left);
        assert_eq!(1470. - MARGIN - 112. - right, notch.left + notch.width + MARGIN);
        assert_eq!(halves(300., Notch { left: 10., width: 200., height: 33. }, 112.), (0., 0.));
    }
}
