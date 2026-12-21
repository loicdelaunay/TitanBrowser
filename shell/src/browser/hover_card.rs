//! Carte d'aperçu d'un onglet au survol, à la place de l'infobulle : titre,
//! adresse, aperçu de la page et ressources de l'onglet (mémoire,
//! processeur). Elle s'affiche tout de suite, sans le délai d'une infobulle.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use gpui::{
    AnyElement, Bounds, Context, Image, ImageFormat, ObjectFit, Pixels, Window, anchored, canvas, deferred, div, img,
    point, prelude::*, px,
};
use titanfox_ipc::{ShellMsg, TabId, TabStat};

use super::chrome::to_physical;
use super::{Browser, TabContent, host_of};
use crate::assets::Icon;
use crate::settings::{TabHover, TabLayout};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::icon;

/// Largeur de la carte.
const CARD_WIDTH: f32 = 300.;
/// Intervalle de mise à jour de la mémoire et du processeur pendant le survol.
const STATS_REFRESH: Duration = Duration::from_secs(2);
/// Vérification de la position réelle du pointeur pendant le survol.
#[cfg(windows)]
const POINTER_CHECK: Duration = Duration::from_millis(150);

/// État de la carte : aperçus reçus du moteur, dernières mesures.
#[derive(Default)]
pub(super) struct HoverCards {
    /// Onglet sous la souris (carte affichée, ou croix visible).
    pub hovered: Option<TabId>,
    pub previews: HashMap<TabId, Arc<Image>>,
    pub stats: HashMap<TabId, TabStat>,
    /// Mises à jour des mesures pendant le survol.
    pub refresh: Option<gpui::Task<()>>,
    /// Surveillance du pointeur (Windows) : passé directement de l'onglet à
    /// la page, il quitte la fenêtre de TitanFox sans qu'elle le sache.
    pub watch: Option<gpui::Task<()>>,
}

/// « 245 Mo », « 1,2 Go ».
pub(super) fn format_memory(kb: u64) -> String {
    let mb = kb as f64 / 1024.;
    if mb >= 1024. { format!("{:.1} Go", mb / 1024.).replace('.', ",") } else { format!("{} Mo", mb.round() as u64) }
}

impl Browser {
    /// La souris entre sur l'onglet `id` ou en sort.
    pub(super) fn on_tab_hover(&mut self, id: TabId, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if hovered {
            if cx.has_active_drag() || self.hover_cards.hovered == Some(id) {
                return;
            }
            self.hover_cards.hovered = Some(id);
            if self.settings().tab_hover == TabHover::Card {
                self.refresh_hover_card(id, cx);
            }
            self.watch_pointer(id, window, cx);
        } else if self.hover_cards.hovered == Some(id) {
            self.hide_hover_card(cx);
            return;
        }
        cx.notify();
    }

    /// Plus de carte (souris sortie, clic, glisser).
    pub(super) fn hide_hover_card(&mut self, cx: &mut Context<Self>) {
        self.hover_cards.hovered = None;
        self.hover_cards.refresh = None;
        self.hover_cards.watch = None;
        if self.hover_card_rect.replace(None).is_some() {
            self.sync_occlusion();
        }
        cx.notify();
    }

    /// Windows : la page est dans une autre fenêtre (WebView2). Le pointeur
    /// qui y passe directement depuis l'onglet ne prévient pas TitanFox, et
    /// la carte restait affichée. Sa position réelle est donc relue tant que
    /// la carte est ouverte : hors de l'onglet, elle se ferme.
    #[cfg(windows)]
    fn watch_pointer(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.hover_cards.watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POINTER_CHECK).await;
                let open = this
                    .update_in(cx, |this, window, cx| {
                        if this.hover_cards.hovered != Some(id) {
                            return false;
                        }
                        if this.pointer_over_tab(id, window) == Some(false) {
                            this.hide_hover_card(cx);
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !open {
                    break;
                }
            }
        }));
    }

    #[cfg(not(windows))]
    fn watch_pointer(&mut self, _id: TabId, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Le pointeur (position réelle, à l'écran) est-il sur l'onglet `id` ?
    /// `None` si on ne sait pas le dire.
    #[cfg(windows)]
    fn pointer_over_tab(&self, id: TabId, window: &Window) -> Option<bool> {
        let (screen_x, screen_y) = crate::platform::cursor_position()?;
        let index = self.index_of(id)?;
        let tab = self.tab_slot_bounds.borrow().iter().find(|slot| slot.index == index && slot.group_header.is_none())?.bounds;
        let scale = window.scale_factor();
        let origin = window.bounds().origin;
        let pointer = point(px(screen_x as f32 / scale) - origin.x, px(screen_y as f32 / scale) - origin.y);
        // Marge : bords de la fenêtre et arrondis des mesures.
        let margin = px(6.);
        let inside = pointer.x >= tab.left() - margin
            && pointer.x <= tab.right() + margin
            && pointer.y >= tab.top() - margin
            && pointer.y <= tab.bottom() + margin;
        Some(inside)
    }

    /// Données fraîches pour la carte : aperçu de l'onglet affiché, mesures
    /// toutes les deux secondes tant qu'elle reste ouverte.
    fn refresh_hover_card(&mut self, id: TabId, cx: &mut Context<Self>) {
        let settings = self.settings().clone();
        let Some(index) = self.index_of(id) else { return };
        let tab = &self.tabs[index];
        if tab.content != TabContent::Web {
            return;
        }
        if settings.tab_hover_preview && index == self.active && tab.in_engine {
            self.send(ShellMsg::CaptureTabPreview { id });
        }
        if !settings.tab_hover_resources {
            return;
        }
        self.send(ShellMsg::RequestTabStats);
        self.hover_cards.refresh = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STATS_REFRESH).await;
                let still = this
                    .update(cx, |this, _| {
                        let open = this.hover_cards.hovered == Some(id);
                        if open {
                            this.send(ShellMsg::RequestTabStats);
                        }
                        open
                    })
                    .unwrap_or(false);
                if !still {
                    break;
                }
            }
        }));
    }

    /// Aperçu reçu du moteur (JPEG en base64).
    pub(super) fn on_tab_preview(&mut self, id: TabId, jpeg: &str, cx: &mut Context<Self>) {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(jpeg) else { return };
        let ids: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        self.hover_cards.previews.retain(|tab, _| ids.contains(tab));
        self.hover_cards.previews.insert(id, Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)));
        if self.hover_cards.hovered == Some(id) {
            cx.notify();
        }
    }

    pub(super) fn on_tab_stats(&mut self, stats: Vec<TabStat>, cx: &mut Context<Self>) {
        self.hover_cards.stats = stats.into_iter().map(|stat| (stat.id, stat)).collect();
        if self.hover_cards.hovered.is_some() {
            cx.notify();
        }
    }

    /// La carte de l'onglet survolé, sous lui (ou à droite du rail).
    pub(super) fn render_hover_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.hover_card_element(window, cx);
        // Plus de carte (onglet fermé, réglage changé) : plus de découpe dans la page.
        if card.is_none() && self.hover_card_rect.replace(None).is_some() {
            self.sync_occlusion();
        }
        card
    }

    fn hover_card_element(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let settings = self.settings().clone();
        if settings.tab_hover != TabHover::Card {
            return None;
        }
        let id = self.hover_cards.hovered?;
        let index = self.index_of(id)?;
        let slot: Bounds<Pixels> = self
            .tab_slot_bounds
            .borrow()
            .iter()
            .find(|slot| slot.index == index && slot.group_header.is_none())?
            .bounds;
        let theme = Theme::get(cx);
        let tab = &self.tabs[index];
        let web = tab.content == TabContent::Web;
        let vertical = settings.tab_layout == TabLayout::Vertical;
        let position = if vertical { point(slot.right() + sp(8.), slot.top()) } else { point(slot.left(), slot.bottom() + sp(6.)) };

        let mut card = div()
            .w(sp(CARD_WIDTH))
            .p(sp(12.))
            .flex()
            .flex_col()
            .gap(sp(6.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container_high)
            .border_1()
            .border_color(theme.outline_variant.opacity(0.5))
            .shadow_lg()
            .text_color(theme.on_surface)
            .child(div().max_h(sp(40.)).overflow_hidden().title_small().child(tab.display_title()));
        if web && let Some(host) = host_of(&tab.url) {
            let secure = tab.url.starts_with("https://");
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(icon(if secure { Icon::Lock } else { Icon::NoEncryption }, ic(14.), theme.on_surface_variant))
                    .child(div().truncate().child(host)),
            );
        }
        if web && settings.tab_hover_preview && let Some(preview) = self.hover_cards.previews.get(&id).cloned() {
            card = card.child(
                img(preview)
                    .w_full()
                    .h(sp((CARD_WIDTH - 24.) * 10. / 16.))
                    .object_fit(ObjectFit::Cover)
                    .rounded(shape::SMALL),
            );
        }
        if web && settings.tab_hover_resources {
            let line = if tab.hibernated || !tab.in_engine {
                "En veille : n'utilise ni mémoire ni processeur".to_owned()
            } else if let Some(stat) = self.hover_cards.stats.get(&id) {
                let mut text = format!("Mémoire {} · Processeur {:.0} %", format_memory(stat.memory_kb), stat.cpu_percent);
                if stat.shared_with > 0 {
                    text.push_str(&format!(
                        " · partagés avec {} autre{} onglet{}",
                        stat.shared_with,
                        if stat.shared_with > 1 { "s" } else { "" },
                        if stat.shared_with > 1 { "s" } else { "" }
                    ));
                }
                text
            } else {
                "Mesure de la mémoire et du processeur…".to_owned()
            };
            card = card.child(
                div()
                    .pt(sp(2.))
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(icon(Icon::Memory, ic(14.), theme.on_surface_variant))
                    .child(div().flex_1().min_w_0().child(line)),
            );
        }
        // Zone à découper dans la fenêtre des pages, qu'elle recouvre.
        let scale = window.scale_factor();
        let slot_rect = self.hover_card_rect.clone();
        let browser = cx.entity();
        card = card.relative().child(
            canvas(
                move |bounds: Bounds<Pixels>, _window, cx| {
                    let rect = Some(to_physical(bounds, scale));
                    if slot_rect.replace(rect) != rect {
                        browser.update(cx, |this, _| this.sync_occlusion());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        Some(
            deferred(anchored().position(position).snap_to_window_with_margin(px(8.)).child(card))
                .with_priority(3)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_like_a_task_manager() {
        assert_eq!(format_memory(250 * 1024), "250 Mo");
        assert_eq!(format_memory(1_300 * 1024), "1,3 Go");
    }
}
