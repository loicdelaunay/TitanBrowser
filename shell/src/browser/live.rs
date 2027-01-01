//! Tâches de fond et aperçu non modal. Le panneau ne vole pas le focus.
use super::{Browser, EngineKind, Mode, activities::Activity};
use crate::{
    assets::Icon,
    theme::{Theme, Typography, sp},
    ui::icon_button,
};
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Bounds, Context, Div, Pixels, Window, anchored, deferred, div, point, prelude::*, px,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use titanfox_addons::live::{self, Card, Shape, Worker};
use titanfox_ipc::{Rect, ShellMsg};

#[derive(Default)]
pub(super) struct Live {
    pub jobs: Vec<Job>,
    watch: Option<gpui::Task<()>>,
    flash: Option<Instant>,
    pub rect: Rc<Cell<Option<Rect>>>,
    pub anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
}

pub(super) struct Job {
    pub spec: Worker,
    last: Instant,
    pub activity: Option<Activity>,
}

impl Browser {
    pub(super) fn toggle_follow(&mut self, addon: &str, url: &str, tab: Option<u64>, cx: &mut Context<Self>) {
        if let Some(id) = tab {
            if self.addons.live.jobs.iter().filter(|j| j.spec.pinned).count() >= 5 {
                self.show_toast("Cinq pages sont déjà suivies dans cette fenêtre", None, cx);
                return;
            }
            let Some(mut item) = self
                .tabs
                .iter()
                .find(|t| t.id == id && t.url == url)
                .and_then(|t| t.activities.iter().find(|a| a.addon == addon))
                .cloned()
            else {
                return;
            };
            let Some(card) = item.card.as_mut() else { return };
            let Some(spec) = self.addons.registry().and_then(|r| r.follow(addon, url, card)) else { return };
            card.url = url.to_owned();
            card.follow = None;
            self.addons.live.jobs.push(Job { spec, last: Instant::now(), activity: Some(item) });
        } else {
            self.addons.live.jobs.retain(|j| !j.spec.pinned || j.spec.addon != addon || j.spec.url != url);
        }
        self.sync_workers();
        self.watch_workers(cx);
        self.close_overlay(cx);
        self.show_toast(
            if tab.is_some() { "Suivi de fond actif. Vous pouvez fermer cet onglet." } else { "Suivi de fond arrêté." },
            None,
            cx,
        );
    }

    fn send_workers(&self) {
        let jobs = self
            .addons
            .live
            .jobs
            .iter()
            .filter(|j| j.spec.pinned || self.mode == Mode::Main)
            .map(|j| (j.spec.id.clone(), j.spec.url.clone(), j.spec.script.clone()))
            .collect();
        self.send(ShellMsg::SetAddonWorkers { jobs });
    }

    pub(super) fn sync_workers(&mut self) {
        let jobs = if matches!(self.mode, Mode::Main | Mode::Window) && self.settings().engine == EngineKind::System {
            self.addons.registry().map(|r| r.workers()).unwrap_or_default()
        } else {
            vec![]
        };
        let keep: Vec<_> = self
            .addons
            .live
            .jobs
            .iter()
            .filter(|j| {
                j.spec.pinned
                    && self.settings().engine == EngineKind::System
                    && self.addons.registry().is_some_and(|r| r.can_follow(&j.spec.addon, &j.spec.url))
            })
            .map(|j| j.spec.id.clone())
            .collect();
        let old = &mut self.addons.live.jobs;
        old.retain(|job| keep.contains(&job.spec.id) || jobs.iter().any(|spec| spec.id == job.spec.id));
        for spec in jobs {
            if !old.iter().any(|job| job.spec.id == spec.id) {
                old.push(Job { spec, last: Instant::now(), activity: None });
            }
        }
        self.send_workers();
    }

    pub(super) fn watch_workers(&mut self, cx: &mut Context<Self>) {
        if self.addons.live.jobs.is_empty() {
            self.addons.live.watch = None;
            return;
        }
        if self.addons.live.watch.is_some() {
            return;
        }
        self.addons.live.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this
                    .update(cx, |this, cx| {
                        let jobs = &mut this.addons.live.jobs;
                        if !jobs.iter().any(|job| job.last.elapsed() > Duration::from_secs(180)) {
                            return;
                        }
                        if this.mode != Mode::Main {
                            jobs.retain(|job| !job.spec.pinned || job.last.elapsed() <= Duration::from_secs(180));
                            for job in jobs.iter_mut().filter(|j| j.last.elapsed() > Duration::from_secs(180)) {
                                job.activity = None;
                            }
                            this.send_workers();
                            cx.notify();
                            return;
                        }
                        jobs.retain(|job| job.last.elapsed() <= Duration::from_secs(180));
                        let jobs = jobs.iter().map(|j| (j.spec.id.clone(), j.spec.url.clone(), j.spec.script.clone())).collect();
                        this.send(ShellMsg::SetAddonWorkers { jobs });
                        this.sync_workers();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn worker_card(&mut self, id: &str, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.addons.live.jobs.iter().find(|job| job.spec.id == id) else { return };
        let Ok(value) = serde_json::from_str(body) else { return };
        let Ok(mut card) = live::parse(value, &job.spec.url) else { return };
        let key = (job.spec.addon.clone(), job.spec.url.clone());
        if job.spec.pinned {
            if let Some(item) = &mut card {
                item.url = job.spec.url.clone();
                item.follow = None;
                self.receive_card(&key, card, window, cx);
            } else {
                self.addons.live.jobs.retain(|j| j.spec.id != id);
                self.send_workers();
                cx.notify();
            }
            return;
        }
        if self.mode != Mode::Main {
            return;
        }
        for other in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            let _ = other.update(cx, |browser, w, cx| {
                if browser.mode == Mode::Window && browser.profile.data_dir == self.profile.data_dir {
                    browser.receive_card(&key, card.clone(), w, cx);
                }
            });
        }
        self.receive_card(&key, card, window, cx);
    }

    fn receive_card(&mut self, key: &(String, String), card: Option<Box<Card>>, window: &Window, cx: &mut Context<Self>) {
        let Some(job) = self.addons.live.jobs.iter_mut().find(|j| j.spec.addon == key.0 && j.spec.url == key.1) else { return };
        job.last = Instant::now();
        let Some(mut card) = card else {
            if job.activity.take().is_some() {
                cx.notify();
            }
            return;
        };
        let alert = std::mem::take(&mut card.alert);
        if job.activity.as_ref().and_then(|a| a.card.as_ref()) == Some(&card) {
            return;
        }
        let changed = job.last;
        job.activity = Some(Activity {
            addon: job.spec.addon.clone(),
            text: card.label.clone(),
            step: 0,
            card: Some(card),
            changed,
            updated: changed,
        });
        if alert {
            self.flash_activity(changed, window, cx);
        }
        cx.notify();
    }

    pub(super) fn flash_activity(&mut self, changed: Instant, window: &Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || self.overlay.is_some() || self.fullscreen.is_some() {
            return;
        }
        self.addons.live.flash = Some(changed);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.addons.live.flash == Some(changed) {
                    this.close_live_notice(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn close_live_notice(&mut self, cx: &mut Context<Self>) {
        self.addons.live.flash = None;
        if self.addons.live.rect.take().is_some() {
            self.sync_occlusion();
        }
        cx.notify();
    }

    pub(super) fn render_live_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let changed = self.addons.live.flash?;
        let item = self
            .activities()
            .find(|(_, a, _)| a.changed == changed)
            .map(|(tab, a, name)| (tab.map(|t| t.id), a.card.clone(), name.to_owned()));
        let Some((id, Some(card), name)) =
            item.filter(|_| self.overlay.is_none() && window.is_window_active() && self.fullscreen.is_none())
        else {
            self.close_live_notice(cx);
            return None;
        };
        let theme = Theme::get(cx);
        let width = sp(384.).min(window.viewport_size().width * 0.9);
        let url = card.url.clone();
        let panel = div()
            .w(width)
            .p(sp(12.))
            .flex()
            .flex_col()
            .gap(sp(4.))
            .child(div().flex().items_center().gap(sp(8.)).child(div().label_large().flex_1().min_w_0().truncate().child(name)).child(
                icon_button("dismiss-live", Icon::Close, &theme).on_click(cx.listener(|this, _, _, cx| this.close_live_notice(cx))),
            ))
            .child(rich(&card, &theme).id("live-preview").cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                this.close_live_notice(cx);
                this.follow_activity(id, &url, window, cx);
            })));
        let position = self.addons.live.anchor.get().map_or_else(
            || point(window.viewport_size().width - sp(24.), sp(84.)),
            |b| point(b.origin.x + b.size.width, b.origin.y + b.size.height + sp(8.)),
        );
        let panel = self.floating(panel, self.addons.live.rect.clone(), window, cx).with_animation(
            "live-entry",
            Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint()),
            |panel, t| panel.opacity(t).top(sp(-10. * (1. - t))),
        );
        Some(
            deferred(anchored().position(position).anchor(Anchor::TopRight).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

fn drawing(shapes: &[Shape], width: f32, height: f32, scale: f32) -> Div {
    let mut layer = div().relative().flex_none().w(sp(width * scale)).h(sp(height * scale)).overflow_hidden();
    for Shape(x, y, w, h, r, color) in shapes {
        let unit = |v: u16| sp(v as f32 * scale);
        layer = layer.child(
            div()
                .absolute()
                .left(unit(*x))
                .top(unit(*y))
                .w(unit(*w))
                .h(unit(*h))
                .rounded(unit(*r))
                .bg(gpui::rgb(u32::from_str_radix(color, 16).unwrap_or_default())),
        );
    }
    layer
}

pub(super) fn symbol(card: &Card, size: f32, theme: &Theme) -> Div {
    if !card.icon.is_empty() {
        return drawing(&card.icon, 100., 100., size / 100.);
    }
    div()
        .size(sp(size))
        .rounded_full()
        .bg(theme.primary)
        .text_color(theme.on_primary)
        .flex()
        .items_center()
        .justify_center()
        .label_medium()
        .child(card.label.chars().take(1).collect::<String>())
}

pub(super) fn rich(card: &Card, theme: &Theme) -> Div {
    let mut lines = div().min_w_0().flex().flex_col().gap(sp(4.));
    if !card.title.is_empty() {
        lines = lines.child(div().title_small().truncate().child(card.title.clone()));
    }
    if !card.subtitle.is_empty() {
        lines = lines.child(div().body_medium().line_clamp(2).child(card.subtitle.clone()));
    }
    if !card.body.is_empty() {
        lines = lines.child(div().body_small().text_color(theme.on_surface_variant).line_clamp(3).child(card.body.clone()));
    }
    let heading = if card.account.is_empty() { &card.label } else { &card.account };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(sp(8.))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .gap(sp(8.))
                .child(symbol(card, 36., theme))
                .child(div().flex_1().min_w_0().label_large().text_color(theme.primary).truncate().child(heading.clone()))
                .when(!card.badge.is_empty(), |el| {
                    el.child(
                        div()
                            .rounded_full()
                            .px(sp(8.))
                            .py(sp(4.))
                            .label_medium()
                            .text_color(theme.on_primary_container)
                            .bg(theme.primary_container)
                            .child(card.badge.clone()),
                    )
                }),
        )
        .child(lines)
        .when(!card.graph.is_empty(), |el| el.child(drawing(&card.graph, 300., 48., 1.)))
}
