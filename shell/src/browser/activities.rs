//! Activités des addons de cette fenêtre. Un renouvellement silencieux
//! ne change ni l'ordre de la liste, ni le suivi mis en avant.
use std::time::{Duration, Instant};

use super::{Browser, Tab, host_of, overlay::OverlayKind};
use crate::theme::{Theme, Typography, sp};
use crate::{assets::Icon, ui::icon_button};
use gpui::{
    Anchor, Animation, AnimationExt, ClickEvent, Context, Div, Pixels, Stateful, Window, div,
    point, prelude::*,
};

#[derive(Clone, Debug)]
pub(super) struct Activity {
    pub addon: String,
    text: String,
    step: u8,
    changed: Instant,
    updated: Instant,
}

impl Tab {
    pub(super) fn update_activity(&mut self, addon: String, text: String, step: u8) -> bool {
        let now = Instant::now();
        if let Some(i) = self.activities.iter().position(|a| a.addon == addon) {
            let item = &mut self.activities[i];
            if item.text == text && item.step == step {
                item.updated = now;
                return false;
            }
            self.activities.remove(i);
        } else if text.is_empty() {
            return false;
        }
        if !text.is_empty() {
            self.activities.push(Activity {
                addon,
                text,
                step,
                changed: now,
                updated: now,
            });
        }
        true
    }

    pub(super) fn expire_activities(&mut self) -> bool {
        let count = self.activities.len();
        self.activities
            .retain(|a| a.updated.elapsed() < Duration::from_secs(120));
        self.activities.len() != count
    }
}

fn progress(activity: &Activity, theme: &Theme, animate: bool) -> Div {
    let mut bar = div().flex_none().flex().gap(sp(4.));
    for i in 1..=4 {
        let segment = div()
            .w(sp(8.))
            .h(sp(5.))
            .rounded_full()
            .bg(theme.on_primary_container);
        if animate && i == activity.step && i < 4 {
            bar = bar.child(
                segment.with_animation(
                    "addon-pulse",
                    Animation::new(Duration::from_millis(1400))
                        .repeat()
                        .with_max_fps(12.),
                    |bar, t| bar.opacity(0.65 - 0.35 * (std::f32::consts::TAU * t).cos()),
                ),
            );
        } else {
            bar = bar.child(segment.opacity(if i <= activity.step { 1. } else { 0.22 }));
        }
    }
    bar
}

impl Browser {
    pub(super) fn activity_keeps_awake(&self, tab: &Tab) -> bool {
        self.addons
            .registry()
            .is_some_and(|r| tab.activities.iter().any(|a| r.keeps_active(&a.addon)))
    }

    fn activities(&self) -> impl Iterator<Item = (&Tab, &Activity, &str)> {
        self.tabs
            .iter()
            .filter(|t| t.is_web() && !t.hibernated && t.crashed.is_none())
            .flat_map(|t| t.activities.iter().map(move |a| (t, a)))
            .filter_map(|(t, a)| Some((t, a, self.addons.registry()?.name(&a.addon)?)))
    }

    pub(super) fn render_addon_status(
        &self,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (tab, activity, name) = self.activities().max_by_key(|(_, a, _)| a.changed)?;
        let id = tab.id;
        let count = self.activities().count();
        let theme = Theme::get(cx);
        let label = format!("{name} · {}", activity.text);
        let mut chip = div()
            .id("addon-status")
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
            .hover(move |style| {
                style.bg(theme.hovered(theme.primary_container, theme.on_primary_container))
            })
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.addons.hover = None;
                if !hovered || this.overlay.is_some() || cx.has_active_drag() {
                    return;
                }
                this.addons.hover = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.overlay.is_none() && this.activities().next().is_some() {
                            let pos = window.mouse_position();
                            this.open_overlay(
                                OverlayKind::Activities,
                                point(pos.x + sp(36.), pos.y + sp(18.)),
                                Anchor::TopRight,
                                cx,
                            );
                        }
                    });
                }));
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.addons.hover = None;
                if count == 1 {
                    this.close_overlay(cx);
                    this.activate_id(id, window, cx);
                } else {
                    let pos = event.position();
                    this.open_overlay(
                        OverlayKind::Activities,
                        point(pos.x + sp(36.), pos.y + sp(18.)),
                        Anchor::TopRight,
                        cx,
                    );
                }
            }))
            .child(progress(activity, &theme, true));
        if width >= sp(820.) {
            chip = chip.child(div().min_w_0().max_w(sp(192.)).truncate().child(label));
        }
        if count > 1 {
            chip = chip.child(
                div()
                    .flex_none()
                    .rounded_full()
                    .px(sp(6.))
                    .bg(theme.primary)
                    .text_color(theme.on_primary)
                    .child(count.to_string()),
            );
        }
        Some(chip)
    }

    pub(super) fn render_activities(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut items: Vec<_> = self.activities().collect();
        items.sort_by_key(|(_, a, _)| std::cmp::Reverse(a.changed));
        let mut list = div()
            .id("activities")
            .flex()
            .flex_col()
            .max_h(sp(400.).min(window.viewport_size().height * 0.6))
            .overflow_y_scroll();
        for (i, (tab, activity, name)) in items.iter().enumerate() {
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
                    .child(
                        div()
                            .rounded_full()
                            .p(sp(8.))
                            .bg(theme.primary_container)
                            .child(progress(activity, &theme, false)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .label_large()
                                    .truncate()
                                    .child(format!("{name} · {}", activity.text)),
                            )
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
                    .child(
                        div()
                            .flex_1()
                            .title_small()
                            .child(format!("Activités ({})", items.len())),
                    )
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
