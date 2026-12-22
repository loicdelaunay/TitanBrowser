//! Fenêtres et onglets demandés par les pages et refusés par le moteur
//! (publicités) : un avis sous le bouclier, et la liste dans son panneau.
//! Rien n'est perdu : chacun peut être ouvert, ou le site autorisé.

use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Context, Div, SharedString, Window, anchored, deferred, div, point,
    prelude::*, px,
};
use titanfox_ipc::{PopupLevel, ShellMsg, TabId};

use super::{Browser, host_of};
use crate::assets::Icon;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{icon, text_button};

/// Durée de l'avis.
const NOTICE_TIME: Duration = Duration::from_secs(7);
/// Fenêtres refusées gardées par page.
const MAX_KEPT: usize = 20;

/// Choix proposés dans les réglages.
pub(super) const LEVELS: [(PopupLevel, &str); 3] = [
    (PopupLevel::Ads, "Publicités connues"),
    (PopupLevel::Suspicious, "Suspectes aussi"),
    (PopupLevel::All, "Tout sauf les liens"),
];

/// Avis affiché sous le bouclier.
pub(super) struct Notice {
    tab: TabId,
    url: String,
    count: usize,
    /// Distingue les avis successifs (minuterie, animation).
    serial: u64,
}

/// Nom court d'une fenêtre refusée.
fn label(url: &str) -> String {
    host_of(url).unwrap_or_else(|| "page vide".to_owned())
}

fn title(count: usize) -> String {
    if count > 1 { format!("{count} onglets bloqués") } else { "Onglet bloqué".to_owned() }
}

impl Browser {
    pub(super) fn send_popup_policy(&self) {
        let settings = self.settings();
        self.send(ShellMsg::SetPopupPolicy { level: settings.popup_level, allowed: settings.popup_sites.clone() });
    }

    pub(super) fn on_window_blocked(&mut self, id: TabId, url: String, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let kept = &mut self.tabs[index].blocked_windows;
        kept.push(url.clone());
        if kept.len() > MAX_KEPT {
            kept.remove(0);
        }
        // Plusieurs d'affilée : un seul avis, avec leur nombre.
        let count = self.popup_notice.as_ref().filter(|notice| notice.tab == id).map_or(0, |notice| notice.count) + 1;
        self.popup_notice_serial += 1;
        let serial = self.popup_notice_serial;
        self.popup_notice = Some(Notice { tab: id, url, count, serial });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |this, cx| {
                if this.popup_notice.as_ref().is_some_and(|notice| notice.serial == serial) {
                    this.close_popup_notice(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn close_popup_notice(&mut self, cx: &mut Context<Self>) {
        self.popup_notice = None;
        self.popup_notice_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// Ouvre quand même une fenêtre refusée, à la demande de l'utilisateur.
    fn open_blocked_window(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup_notice(cx);
        self.close_overlay(cx);
        if host_of(url).is_some() {
            self.open_url_in_new_tab(url.to_owned(), window, cx);
        }
    }

    pub(super) fn popups_allowed(&self, url: &str) -> bool {
        host_of(url).is_some_and(|site| self.settings().popup_sites.contains(&site))
    }

    /// Autorise les fenêtres du site de `url`, ou les surveille de nouveau.
    /// Celles des listes de publicités restent refusées.
    pub(super) fn toggle_popup_site(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some(site) = host_of(url) else { return };
        self.toggle_popup_host(site, cx);
    }

    pub(super) fn toggle_popup_host(&mut self, site: String, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| match s.popup_sites.iter().position(|known| *known == site) {
            Some(index) => {
                s.popup_sites.remove(index);
            },
            None => s.popup_sites.push(site),
        });
        self.send_popup_policy();
        cx.notify();
    }

    /// Panneau du bouclier : fenêtres refusées sur cette page.
    pub(super) fn render_blocked_windows(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let tab = self.tabs.get(self.active)?;
        if tab.blocked_windows.is_empty() {
            return None;
        }
        let mut list = div()
            .p(sp(12.))
            .flex()
            .flex_col()
            .gap(sp(2.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container_high)
            .child(div().title_small().child(title(tab.blocked_windows.len())));
        for (index, url) in tab.blocked_windows.iter().enumerate().rev().take(4) {
            let target = url.clone();
            let openable = host_of(url).is_some();
            list = list.child(
                div()
                    .h(sp(30.))
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .child(div().flex_1().min_w_0().truncate().body_small().text_color(theme.on_surface_variant).child(label(url)))
                    .children(openable.then(|| {
                        text_button(("blocked-window", index), "Ouvrir", theme.primary)
                            .h(sp(28.))
                            .px(sp(8.))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_blocked_window(&target, window, cx)))
                    })),
            );
        }
        Some(list)
    }

    /// Avis « Onglet bloqué », sous le bouclier.
    pub(super) fn render_popup_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = self.fullscreen.is_none()
            && self.overlay.is_none()
            && self.popup_notice.as_ref().is_some_and(|notice| self.tabs.get(self.active).is_some_and(|tab| tab.id == notice.tab));
        if !shown {
            if self.popup_notice_rect.replace(None).is_some() {
                self.sync_occlusion();
            }
            return None;
        }
        let theme = Theme::get(cx);
        let notice = self.popup_notice.as_ref()?;
        let (url, count, serial) = (notice.url.clone(), notice.count, notice.serial);
        let page = self.tabs[self.active].url.clone();
        let detail: SharedString = if count > 1 { format!("Dernier : {}", label(&url)).into() } else { label(&url).into() };
        let openable = host_of(&url).is_some();
        let close_hover = theme.hover(theme.on_surface_variant);
        let card = div()
            .w(sp(300.))
            .pl(sp(14.))
            .pr(sp(8.))
            .pt(sp(10.))
            .pb(sp(6.))
            .flex()
            .flex_col()
            .gap(sp(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .child(icon(Icon::ShieldFill, ic(20.), theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().title_small().child(title(count)))
                            .child(div().body_small().text_color(theme.on_surface_variant).truncate().child(detail)),
                    )
                    .child(
                        div()
                            .id("popup-notice-close")
                            .size(sp(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(move |style| style.bg(close_hover))
                            .on_click(cx.listener(|this, _, _, cx| this.close_popup_notice(cx)))
                            .child(icon(Icon::Close, ic(16.), theme.on_surface_variant)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(text_button("popup-notice-allow", "Autoriser ce site", theme.primary).h(sp(32.)).px(sp(10.)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if !this.popups_allowed(&page) {
                                this.toggle_popup_site(&page, cx);
                            }
                            this.close_popup_notice(cx);
                        }),
                    ))
                    .children(openable.then(|| {
                        text_button("popup-notice-open", "Ouvrir", theme.primary)
                            .h(sp(32.))
                            .px(sp(10.))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_blocked_window(&url, window, cx)))
                    })),
            );
        let card = self.floating(card, self.popup_notice_rect.clone(), window, cx).bg(theme.surface_container_high).shadow_xl();
        let card = card.with_animation(
            ("popup-notice", serial as usize),
            Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()),
            |card, delta| card.opacity(delta).top(px(-8. * (1. - delta))),
        );
        let position = self.shield_bounds.get().map_or_else(
            || point(window.viewport_size().width - sp(20.), sp(100.)),
            |shield| point(shield.origin.x + shield.size.width, shield.origin.y + shield.size.height + sp(8.)),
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
    fn blocked_windows_have_short_names() {
        assert_eq!(label("https://pub.exemple.test/a?b"), "pub.exemple.test");
        assert_eq!(label("about:blank"), "page vide");
        assert_eq!((title(1), title(3)), ("Onglet bloqué".to_owned(), "3 onglets bloqués".to_owned()));
    }
}
