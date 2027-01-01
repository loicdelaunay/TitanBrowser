//! Activités des addons de cette fenêtre. Un renouvellement silencieux
//! ne change ni l'ordre de la liste, ni le suivi mis en avant.
use std::time::{Duration, Instant};

use super::{Browser, Tab, host_of, overlay::OverlayKind};
use crate::theme::{Theme, Typography, sp};
use crate::{assets::Icon, ui::icon_button};
use gpui::{Anchor, Animation, AnimationExt, ClickEvent, Context, Div, Pixels, Stateful, Window, div, point, prelude::*};

#[derive(Clone, Debug)]
pub(super) struct Activity {
    pub addon: String,
    pub text: String,
    pub step: u8,
    pub changed: Instant,
    pub updated: Instant,
    pub card: Option<Box<titanfox_addons::live::Card>>,
}

impl Tab {
    pub(super) fn update_activity(&mut self, addon: String, text: String, step: u8) -> bool {
        self.set_activity(addon, text, step, None)
    }

    pub(super) fn set_activity(
        &mut self,
        addon: String,
        text: String,
        step: u8,
        mut card: Option<Box<titanfox_addons::live::Card>>,
    ) -> bool {
        if let Some(c) = &mut card {
            c.alert = false;
        }
        let now = Instant::now();
        if let Some(i) = self.activities.iter().position(|a| a.addon == addon) {
            let item = &mut self.activities[i];
            if item.text == text && item.step == step && item.card == card {
                item.updated = now;
                return false;
            }
            self.activities.remove(i);
        } else if text.is_empty() {
            return false;
        }
        if !text.is_empty() {
            self.activities.push(Activity { addon, text, step, card, changed: now, updated: now });
        }
        true
    }

    pub(super) fn expire_activities(&mut self) -> bool {
        let count = self.activities.len();
        self.activities.retain(|a| a.updated.elapsed() < Duration::from_secs(120));
        self.activities.len() != count
    }
}

fn progress(step: u8, theme: &Theme, animate: bool) -> Div {
    let mut bar = div().flex_none().flex().gap(sp(4.));
    for i in 1..=4 {
        let segment = div().w(sp(8.)).h(sp(5.)).rounded_full().bg(theme.on_primary_container);
        if animate && i == step && i < 4 {
            bar = bar.child(segment.with_animation(
                "addon-pulse",
                Animation::new(Duration::from_millis(1400)).repeat().with_max_fps(12.),
                |bar, t| bar.opacity(0.65 - 0.35 * (std::f32::consts::TAU * t).cos()),
            ));
        } else {
            bar = bar.child(segment.opacity(if i <= step { 1. } else { 0.22 }));
        }
    }
    bar
}

impl Browser {
    pub(super) fn activity_keeps_awake(&self, tab: &Tab) -> bool {
        self.addons.registry().is_some_and(|r| tab.activities.iter().any(|a| r.keeps_active(&a.addon)))
    }

    pub(super) fn follow_activity(&mut self, id: Option<u64>, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        if let Some(id) = id {
            self.activate_id(id, window, cx);
        } else if !url.is_empty() {
            if let Some(tab) = self.tabs.iter().find(|t| t.url == url) {
                self.activate_id(tab.id, window, cx);
            } else {
                self.open_url_in_new_tab(url.to_owned(), window, cx);
            }
        }
    }

    pub(super) fn activities(&self) -> impl Iterator<Item = (Option<&Tab>, &Activity, &str)> {
        self.tabs
            .iter()
            .filter(|t| t.is_web() && !t.hibernated && t.crashed.is_none())
            .flat_map(|t| t.activities.iter().map(move |a| (Some(t), a)))
            .filter(|(tab, a)| {
                !self
                    .addons
                    .live
                    .jobs
                    .iter()
                    .any(|j| j.spec.pinned && j.spec.addon == a.addon && tab.is_some_and(|t| t.url == j.spec.url))
            })
            .chain(self.addons.live.jobs.iter().filter_map(|j| Some((None, j.activity.as_ref()?))))
            .filter_map(|(t, a)| Some((t, a, self.addons.registry()?.name(&a.addon)?)))
    }

    pub(super) fn render_addon_status(&self, width: Pixels, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (tab, activity, name) = self.activities().max_by_key(|(_, a, _)| a.changed)?;
        let id = tab.map(|t| t.id);
        let url = activity.card.as_ref().map(|c| c.url.clone()).unwrap_or_default();
        let slot = self.addons.live.anchor.clone();
        let count = self.activities().count();
        let theme = Theme::get(cx);
        let label = format!("{name} · {}", activity.text);
        let mut chip = div()
            .id("addon-status")
            .relative()
            .child(
                gpui::canvas(move |b: gpui::Bounds<Pixels>, _, _| slot.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .occlude()
            .cursor_pointer()
            .h(sp(30.))
            .px(sp(10.))
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(sp(8.))
            .rounded_full()
            .bg(theme.primary_container)
            .text_color(theme.on_primary_container)
            .label_medium()
            .hover(move |style| style.bg(theme.hovered(theme.primary_container, theme.on_primary_container)))
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.addons.hover = None;
                if !hovered || this.overlay.is_some() || cx.has_active_drag() {
                    return;
                }
                this.addons.hover = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(350)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.overlay.is_none() && this.activities().next().is_some() {
                            let pos = window.mouse_position();
                            this.open_overlay(OverlayKind::Activities, point(pos.x + sp(36.), pos.y + sp(18.)), Anchor::TopRight, cx);
                        }
                    });
                }));
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.addons.hover = None;
                if count == 1 {
                    this.close_live_notice(cx);
                    this.follow_activity(id, &url, window, cx);
                } else {
                    let pos = event.position();
                    this.open_overlay(OverlayKind::Activities, point(pos.x + sp(36.), pos.y + sp(18.)), Anchor::TopRight, cx);
                }
            }))
            .child(match &activity.card {
                Some(card) => match card.step {
                    Some(step) => progress(step, &theme, true),
                    None => super::live::symbol(card, 20., &theme),
                },
                None => progress(activity.step, &theme, true),
            });
        if width >= sp(820.) {
            chip = chip.child(div().min_w_0().max_w(sp(192.)).truncate().child(label));
        }
        if count > 1 {
            chip = chip.child(
                div().flex_none().rounded_full().px(sp(6.)).bg(theme.primary).text_color(theme.on_primary).child(count.to_string()),
            );
        }
        Some(chip)
    }

    pub(super) fn render_activities(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut items: Vec<_> = self.activities().collect();
        items.sort_by_key(|(_, a, _)| std::cmp::Reverse(a.changed));
        let mut list =
            div().id("activities").flex().flex_col().max_h(sp(400.).min(window.viewport_size().height * 0.6)).overflow_y_scroll();
        for (i, (tab, activity, name)) in items.iter().enumerate() {
            let id = tab.map(|t| t.id);
            if let Some(card) = &activity.card {
                let url = card.url.clone();
                let address = tab.map_or_else(|| url.clone(), |t| t.url.clone());
                let addon = activity.addon.clone();
                let follow = if id.is_some() {
                    card.follow.is_some()
                        && self.settings().engine == super::EngineKind::System
                        && self.addons.registry().is_some_and(|r| r.can_follow(&addon, &address))
                } else {
                    self.addons.live.jobs.iter().any(|j| j.spec.pinned && j.spec.addon == addon && j.spec.url == address)
                };
                list = list.child(
                    div()
                        .id(("activity", i))
                        .cursor_pointer()
                        .flex_none()
                        .px(sp(16.))
                        .py(sp(12.))
                        .flex()
                        .flex_col()
                        .gap(sp(4.))
                        .hover(move |s| s.bg(theme.surface_container_highest))
                        .child(div().label_medium().text_color(theme.on_surface_variant).truncate().child(name.to_string()))
                        .child(
                            super::live::rich(card, &theme)
                                .id(("open-activity", i))
                                .on_click(cx.listener(move |this, _, window, cx| this.follow_activity(id, &url, window, cx))),
                        )
                        .when(follow, |el| {
                            el.child(
                                crate::ui::text_button(
                                    ("follow-activity", i),
                                    if id.is_some() { "Suivre sans onglet" } else { "Arrêter le suivi de fond" },
                                    theme.primary,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_follow(&addon, &address, id, cx))),
                            )
                        }),
                );
                continue;
            }
            let Some(tab) = tab else { continue };
            let id = tab.id;
            let source = host_of(&tab.url).unwrap_or_default();
            list = list.child(
                div()
                    .id(("activity", i))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .flex_none()
                    .px(sp(16.))
                    .py(sp(10.))
                    .gap(sp(12.))
                    .hover(move |s| s.bg(theme.surface_container_highest))
                    .child(div().rounded_full().p(sp(8.)).bg(theme.primary_container).child(progress(activity.step, &theme, false)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().label_large().truncate().child(format!("{name} · {}", activity.text)))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .truncate()
                                    .child(format!("{source} · {}", tab.display_title())),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_overlay(cx);
                        this.activate_id(id, window, cx);
                    })),
            );
        }
        div()
            .w(sp(360.).min(window.viewport_size().width * 0.9))
            .py(sp(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .px(sp(16.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().title_small().child(format!("Activités ({})", items.len())))
                    .child(
                        icon_button("close-activities", Icon::Close, &theme)
                            .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx))),
                    ),
            )
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_alerts_do_not_repeat_or_reorder_on_renewal() {
        let mut tab = Tab::web(42, "https://example.org".into());
        let card =
            |alert| Box::new(titanfox_addons::live::Card { label: "Prix".into(), title: "Lampe".into(), alert, ..Default::default() });
        assert!(tab.set_activity("shop".into(), "Prix".into(), 0, Some(card(true))));
        let changed = tab.activities[0].changed;
        assert!(!tab.set_activity("shop".into(), "Prix".into(), 0, Some(card(false))));
        assert_eq!(tab.activities[0].changed, changed);
        assert!(tab.update_activity("shop".into(), "Prix".into(), 0));
        assert!(tab.activities[0].card.is_none());
    }

    #[test]
    fn activities_are_independent_and_renewed_in_place() {
        let mut tab = Tab::web(1, "https://example.org".into());
        assert!(tab.update_activity("colis".into(), "En route".into(), 3));
        let changed = tab.activities[0].changed;
        tab.update_activity("prix".into(), "Alerte".into(), 1);
        assert!(!tab.update_activity("colis".into(), "En route".into(), 3));
        assert_eq!(tab.activities[0].changed, changed);
        assert_eq!(tab.activities.len(), 2);
        tab.update_activity("colis".into(), String::new(), 0);
        assert_eq!(tab.activities[0].addon, "prix");
        tab.activities[0].updated -= Duration::from_secs(121);
        assert!(tab.expire_activities());
        assert!(tab.activities.is_empty());
    }
}
