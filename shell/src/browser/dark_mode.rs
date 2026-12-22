//! Module Mode sombre intégré (inspiré de Dark Reader) et protection contre
//! les flashs blancs : bouton de barre d'outils à côté du bouclier, panneau
//! flottant par site, mémorisation par hôte et activation horaire automatique.

use gpui::{Anchor, ClickEvent, Context, Div, Stateful, Window, div, point, prelude::*};
use titanfox_ipc::{DarkModeMode, ShellMsg, SiteDarkMode, SiteDarkRule, TabId};

use super::overlay::OverlayKind;
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::DarkModeSettings;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{chip, divider, icon, icon_button, segmented, switch, text_button};

/// Rapport en direct envoyé par le moteur pour un onglet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TabDarkReport {
    pub host: String,
    pub page_is_dark: bool,
    pub applied: bool,
    pub anti_flash_triggered: bool,
}

/// Minutes écoulées depuis minuit en heure locale (`0..1440`).
pub(super) fn current_day_minutes() -> u16 {
    let now = jiff::ZonedDateTime::now();
    (now.hour().max(0) as u16) * 60 + (now.minute().max(0) as u16)
}

impl Browser {
    pub(super) fn send_privacy_settings(&self) {
        let mut privacy = self.settings().privacy.clone();
        // Sites sans blocage : les protections du script des pages y sont aussi coupées.
        privacy.exempt_hosts = self.settings().adblock_exceptions.clone();
        // Publicités des vidéos YouTube (et YouTube Music) : avec le bloqueur.
        privacy.block_video_ads = self.settings().adblock_enabled;
        // Éléments masqués de « Mes filtres » (sélecteur d'éléments, règles `##`).
        privacy.hidden_elements =
            if self.settings().adblock_enabled { super::user_filters::cosmetic_rules(&self.all_user_filters()) } else { Vec::new() };
        self.send(ShellMsg::SetPrivacy(privacy));
    }

    pub(super) fn send_performance_settings(&self) {
        let mut performance = self.settings().performance.clone();
        // Économie de mémoire automatique : sur batterie ou en économie d'énergie.
        // Pas pour une application web (YouTube Music…) : sa seule page est
        // celle qu'on utilise, et WebView2 réserve le niveau « bas » aux pages
        // inactives (la lecture pourrait en souffrir).
        performance.low_memory_mode |= self.memory_saver_active() && !self.is_app();
        self.send(ShellMsg::SetPerformance(performance));
    }

    pub(super) fn send_dark_mode_settings(&mut self) {
        let now_min = current_day_minutes();
        let active_now = self.settings().dark_mode.is_active_at(now_min);
        self.dark_mode_active_cache = active_now;
        let mut config = self.settings().dark_mode.to_ipc(now_min);
        self.add_addon_dark_rules(&mut config.sites);
        self.send(ShellMsg::SetDarkMode(config));
    }

    /// Vérifie si la plage horaire automatique vient de s'activer ou de se terminer.
    pub(super) fn sync_dark_mode_schedule(&mut self) -> bool {
        let now_min = current_day_minutes();
        let active_now = self.settings().dark_mode.is_active_at(now_min);
        if active_now != self.dark_mode_active_cache {
            self.send_dark_mode_settings();
            return true;
        }
        false
    }

    /// Reçoit le statut réel du mode sombre pour un onglet et mémorise les sites clairs traités.
    pub(super) fn on_dark_mode_report(
        &mut self,
        id: TabId,
        host: String,
        page_is_dark: bool,
        applied: bool,
        anti_flash_triggered: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.index_of(id) {
            self.tabs[index].dark_report = Some(TabDarkReport {
                host: host.clone(),
                page_is_dark,
                applied,
                anti_flash_triggered,
            });
        }
        // Mémorise automatiquement les sites blancs passés en mode sombre afin de
        // conserver leur mode préféré lors des visites suivantes (hors navigation privée).
        if (applied || anti_flash_triggered)
            && !host.is_empty()
            && !self.is_private()
            && !self.settings().dark_mode.sites.contains_key(&host)
        {
            let default_mode = self.settings().dark_mode.mode;
            self.update_settings(cx, |s| {
                s.dark_mode.sites.insert(
                    host,
                    SiteDarkRule {
                        state: SiteDarkMode::Auto,
                        mode: Some(default_mode),
                        ..SiteDarkRule::default()
                    },
                );
            });
        }
    }

    fn update_site_dark_rule(&mut self, host: &str, cx: &mut Context<Self>, edit: impl FnOnce(&mut SiteDarkRule)) {
        let key = host.trim().trim_start_matches("www.").to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        self.update_settings(cx, |s| {
            let entry = s.dark_mode.sites.entry(key).or_default();
            edit(entry);
        });
        self.send_dark_mode_settings();
    }

    fn reset_site_dark_rule(&mut self, host: &str, cx: &mut Context<Self>) {
        let key = host.trim().trim_start_matches("www.").to_ascii_lowercase();
        self.update_settings(cx, |s| {
            s.dark_mode.sites.remove(&key);
        });
        self.send_dark_mode_settings();
    }

    /// Bouton Mode sombre dans la barre d'outils, placé juste à côté du bouclier.
    pub(super) fn render_dark_mode_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let dm = &self.settings().dark_mode;
        let now_min = current_day_minutes();
        let active_global = dm.is_active_at(now_min);
        let tab = &self.tabs[self.active];
        let report = tab.dark_report.as_ref();
        let host = tab.is_web().then(|| host_of(&tab.url)).flatten();
        let rule = host.as_ref().and_then(|h| dm.sites.get(h));
        let eff_mode = rule.and_then(|r| r.mode).unwrap_or(dm.mode);

        let page_darkened = report.is_some_and(|r| r.applied);
        let anti_flash_hit = report.is_some_and(|r| r.anti_flash_triggered);
        let page_already_dark = report.is_some_and(|r| r.page_is_dark && !r.applied);

        let tip = if let Some(h) = &host {
            if page_darkened {
                format!("Mode sombre actif sur {h} ({})", eff_mode.label())
            } else if anti_flash_hit {
                format!("Protection anti-flash blanc active sur {h}")
            } else if rule.is_some_and(|r| r.state == SiteDarkMode::ForceOff) {
                format!("Mode sombre désactivé sur {h} (cliquer pour modifier)")
            } else if page_already_dark {
                format!("Mode sombre — {h} est déjà en thème sombre")
            } else if active_global {
                format!("Mode sombre actif ({})", eff_mode.label())
            } else if dm.anti_white_flash {
                "Mode sombre désactivé · Anti-flash blanc actif".into()
            } else {
                "Mode sombre automatique (Dark Reader intégré)".into()
            }
        } else if active_global {
            format!("Mode sombre actif ({})", eff_mode.label())
        } else {
            "Mode sombre automatique (Dark Reader intégré)".into()
        };

        let open_panel = cx.listener(|this: &mut Self, event: &ClickEvent, _, cx| {
            let position = event.position();
            this.toggle_overlay(
                OverlayKind::DarkMode,
                point(position.x + sp(40.), position.y + sp(20.)),
                Anchor::TopRight,
                cx,
            );
        });

        let glyph = if anti_flash_hit && !page_darkened { Icon::Contrast } else { Icon::DarkMode };
        if page_darkened || anti_flash_hit {
            let hover = theme.hovered(theme.secondary_container, theme.on_secondary_container);
            return div()
                .id("dark-mode-btn")
                .occlude()
                .size(sp(34.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme.secondary_container)
                .hover(move |s| s.bg(hover))
                .tooltip(crate::ui::tooltip(tip))
                .on_click(open_panel)
                .child(icon(glyph, ic(19.), theme.on_secondary_container));
        }

        let fg = if active_global || dm.anti_white_flash { theme.primary } else { theme.on_surface_variant };
        let hover = theme.hover(fg);
        let pressed = theme.pressed(fg);
        div()
            .id("dark-mode-btn")
            .occlude()
            .size(sp(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .tooltip(crate::ui::tooltip(tip))
            .on_click(open_panel)
            .child(icon(glyph, ic(20.), fg))
    }

    /// Panneau flottant du mode sombre (style Dark Reader, rapide et par site).
    pub(super) fn render_dark_mode_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let dm = self.settings().dark_mode.clone();
        let now_min = current_day_minutes();
        let active_global = dm.is_active_at(now_min);
        let in_schedule = dm.schedule_enabled && dm.is_in_schedule(now_min);
        let tab = &self.tabs[self.active];
        let host = tab.is_web().then(|| host_of(&tab.url)).flatten();
        let report = tab.dark_report.clone();
        let rule = host.as_ref().and_then(|h| dm.sites.get(h)).cloned();
        let site_state = rule.as_ref().map_or(SiteDarkMode::Auto, |r| r.state);
        let eff_mode = rule.as_ref().and_then(|r| r.mode).unwrap_or(dm.mode);
        let eff_brightness = rule.as_ref().and_then(|r| r.brightness).unwrap_or(dm.brightness);
        let eff_contrast = rule.as_ref().and_then(|r| r.contrast).unwrap_or(dm.contrast);
        let eff_sepia = rule.as_ref().and_then(|r| r.sepia).unwrap_or(dm.sepia);

        let status: String = if let Some(r) = &report {
            if r.applied {
                format!("Actif sur {} · {}", r.host, eff_mode.label())
            } else if r.anti_flash_triggered {
                format!("Flash blanc bloqué sur {}", r.host)
            } else if site_state == SiteDarkMode::ForceOff {
                format!("Désactivé sur {}", r.host)
            } else if r.page_is_dark {
                format!("{} est déjà sombre", r.host)
            } else if active_global {
                format!("Prêt · {}", eff_mode.label())
            } else {
                "Désactivé".into()
            }
        } else if in_schedule && !dm.enabled {
            format!(
                "Actif par horaire ({}–{})",
                DarkModeSettings::format_time(dm.schedule_start_minutes),
                DarkModeSettings::format_time(dm.schedule_end_minutes)
            )
        } else if dm.enabled {
            format!("Actif · {}", dm.mode.label())
        } else if dm.anti_white_flash {
            "Anti-flash blanc seul".into()
        } else {
            "Désactivé".into()
        };

        let mut panel = div()
            .w(sp(360.))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .child(
                        div()
                            .size(sp(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(if active_global || dm.anti_white_flash {
                                theme.primary_container
                            } else {
                                theme.surface_container_highest
                            })
                            .child(icon(
                                Icon::DarkMode,
                                ic(22.),
                                if active_global || dm.anti_white_flash {
                                    theme.on_primary_container
                                } else {
                                    theme.on_surface_variant
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().title_small().child("Mode sombre"))
                            .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(status)),
                    )
                    .child(switch("dm-pop-global", dm.enabled, &theme).on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.enabled = !s.dark_mode.enabled);
                        this.send_dark_mode_settings();
                    }))),
            );

        if let Some(host) = host {
            let h_state = host.clone();
            let state_picker = segmented(
                "dm-pop-site-state",
                &[
                    (SiteDarkMode::Auto, "Auto"),
                    (SiteDarkMode::ForceOn, "Sombre"),
                    (SiteDarkMode::ForceOff, "Clair"),
                ],
                site_state,
                &theme,
                Self::setter(cx, move |this, next_state, _, cx| {
                    this.update_site_dark_rule(&h_state, cx, |r| r.state = next_state);
                }),
            );

            let mut modes = div().flex().flex_wrap().gap(sp(6.));
            for (idx, (mode, label)) in DarkModeMode::ALL.iter().copied().enumerate() {
                let h_mode = host.clone();
                modes = modes.child(chip(("dm-pop-mode", idx), label, eff_mode == mode, &theme).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.update_site_dark_rule(&h_mode, cx, |r| {
                            r.mode = Some(mode);
                            if r.state == SiteDarkMode::ForceOff {
                                r.state = SiteDarkMode::ForceOn;
                            }
                        });
                    },
                )));
            }

            let stepper = |id: &'static str,
                           label: &'static str,
                           value: u8,
                           min: u8,
                           max: u8,
                           step: u8,
                           h: String,
                           apply: fn(&mut SiteDarkRule, u8),
                           cx: &mut Context<Self>| {
                let h_dec = h.clone();
                let h_inc = h;
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(8.))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(label))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(sp(4.))
                            .child(
                                icon_button((id, 0usize), Icon::Minimize, &theme)
                                    .size(sp(26.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = value.saturating_sub(step).max(min);
                                        this.update_site_dark_rule(&h_dec, cx, |r| apply(r, next));
                                    })),
                            )
                            .child(
                                div()
                                    .w(sp(44.))
                                    .text_center()
                                    .label_medium()
                                    .text_color(theme.on_surface)
                                    .child(format!("{value} %")),
                            )
                            .child(
                                icon_button((id, 1usize), Icon::Add, &theme)
                                    .size(sp(26.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = value.saturating_add(step).min(max);
                                        this.update_site_dark_rule(&h_inc, cx, |r| apply(r, next));
                                    })),
                            ),
                    )
            };

            let has_custom = rule.is_some();
            let h_reset = host.clone();
            panel = panel
                .child(divider(&theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(sp(8.))
                        .child(div().truncate().label_medium().text_color(theme.primary).child(format!("Ce site · {host}")))
                        .children(has_custom.then(|| {
                            text_button("dm-pop-reset", "Réinitialiser", theme.on_surface_variant)
                                .h(sp(28.))
                                .on_click(cx.listener(move |this, _, _, cx| this.reset_site_dark_rule(&h_reset, cx)))
                        })),
                )
                .child(state_picker)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(sp(6.))
                        .child(div().body_small().text_color(theme.on_surface_variant).child("Mode mémorisé pour ce site"))
                        .child(modes),
                )
                .child(
                    div()
                        .p(sp(8.))
                        .rounded(shape::SMALL)
                        .bg(theme.surface_container_low)
                        .flex()
                        .flex_col()
                        .gap(sp(4.))
                        .child(stepper("dm-br", "Luminosité", eff_brightness, 60, 140, 5, host.clone(), |r, v| r.brightness = Some(v), cx))
                        .child(stepper("dm-ct", "Contraste", eff_contrast, 70, 140, 5, host.clone(), |r, v| r.contrast = Some(v), cx))
                        .child(stepper("dm-sp", "Sépia (anti-lumière bleue)", eff_sepia, 0, 80, 10, host, |r, v| r.sepia = Some(v), cx)),
                );
        }

        let schedule_label = if dm.schedule_enabled {
            format!(
                "Auto : {} – {}",
                DarkModeSettings::format_time(dm.schedule_start_minutes),
                DarkModeSettings::format_time(dm.schedule_end_minutes)
            )
        } else {
            "Planification désactivée".into()
        };

        panel
            .child(divider(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().body_medium().child("Protection contre les flashs blancs"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .child("Empêche l'éblouissement sur les pages trop blanches."),
                            ),
                    )
                    .child(switch("dm-pop-antiflash", dm.anti_white_flash, &theme).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.update_settings(cx, |s| s.dark_mode.anti_white_flash = !s.dark_mode.anti_white_flash);
                            this.send_dark_mode_settings();
                        },
                    ))),
            )
            .child(divider(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(8.))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(schedule_label))
                    .child(
                        text_button("dm-open-features", "Réglages Features", theme.primary).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.close_overlay(cx);
                                this.settings_category = super::settings_page::FEATURES_CATEGORY;
                                this.show_page(InternalPage::Settings, window, cx);
                            },
                        )),
                    ),
            )
    }
}
