//! Message bref en bas de la fenêtre, par-dessus la page : confirme une action
//! ou dit pourquoi elle a échoué, puis s'efface. (`Browser::notice`, lui, ne
//! s'affiche que dans les réglages.)

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Anchor, AnyElement, Context, SharedString, Window, anchored, deferred, div, point, prelude::*, px};
use titanfox_ipc::Rect;

use super::Browser;
use super::overlay::Handler;
use crate::theme::{Theme, Typography, shape, sp};
use crate::ui::text_button;

const DURATION: Duration = Duration::from_secs(5);

struct Shown {
    text: SharedString,
    action: Option<(&'static str, Handler)>,
}

#[derive(Default)]
pub(super) struct Toast {
    shown: Option<Shown>,
    serial: u64,
    pub(super) rect: Rc<Cell<Option<Rect>>>,
}

impl Browser {
    /// Affiche un message ; `action` : bouton et ce qu'il fait.
    pub(super) fn show_toast(&mut self, text: impl Into<SharedString>, action: Option<(&'static str, Handler)>, cx: &mut Context<Self>) {
        self.toast.shown = Some(Shown { text: text.into(), action });
        self.toast.serial += 1;
        let serial = self.toast.serial;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DURATION).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.serial == serial {
                    this.close_toast(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn close_toast(&mut self, cx: &mut Context<Self>) {
        self.toast.shown = None;
        self.toast.rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    pub(super) fn render_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.toast.shown.as_ref()?;
        let theme = Theme::get(cx);
        let mut card = div()
            .max_w(sp(520.))
            .min_h(sp(44.))
            .px(sp(16.))
            .py(sp(6.))
            .flex()
            .items_center()
            .gap(sp(12.))
            .body_medium()
            .child(div().min_w_0().child(shown.text.clone()));
        if let Some((label, action)) = &shown.action {
            let action = action.clone();
            card = card.child(text_button("toast-action", *label, theme.primary).h(sp(32.)).flex_none().on_click(cx.listener(
                move |this, _, window, cx| {
                    this.close_toast(cx);
                    action(this, window, cx);
                },
            )));
        }
        let card = self.floating(card, self.toast.rect.clone(), window, cx).rounded(shape::SMALL).bg(theme.surface_container_high);
        let size = window.viewport_size();
        Some(
            deferred(
                anchored()
                    .position(point(size.width / 2., size.height - sp(24. + self.aloud_height())))
                    .anchor(Anchor::BottomCenter)
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
