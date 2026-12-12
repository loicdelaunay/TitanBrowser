//! Page « Mises à jour » : recherche des nouvelles versions, journal des
//! modifications (résumé puis détail) et installation.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    Context, Div, FontWeight, HighlightStyle, SharedString, StyledText, Window, div, prelude::*, px,
};

use super::Browser;
use crate::assets::Icon;
use crate::profile;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, text_button};
use crate::update::{self, Block, Emphasis, Release, Version};

/// Clé de la dernière recherche de mise à jour (secondes Unix).
const LAST_CHECK: &str = "update.last_check";
/// Recherche automatique au plus une fois par jour.
const CHECK_INTERVAL: i64 = 24 * 3600;

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    /// Versions plus récentes, la plus récente d'abord.
    Available(Vec<Release>),
    Downloading { received: u64, total: u64 },
    /// Fichiers en place : un redémarrage suffit.
    Ready,
    Failed(String),
}

impl Browser {
    /// Cherche une nouvelle version ; `forced` ignore l'intervalle d'un jour.
    pub(super) fn check_for_updates(&mut self, forced: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Ready) {
            return;
        }
        if !forced {
            let last = self
                .store
                .as_ref()
                .and_then(|store| store.get_value(LAST_CHECK).ok().flatten())
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0);
            if super::now() - last < CHECK_INTERVAL {
                return;
            }
        }
        self.update = UpdateStatus::Checking;
        let include_prereleases = self.settings().include_prereleases;
        let fetch = cx.background_executor().spawn(async move { update::fetch_releases() });
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| {
                this.with_store(|store| store.set_value(LAST_CHECK, &super::now().to_string()));
                this.update = match result {
                    Ok(releases) => {
                        let newer = update::newer_releases(releases, &Version::current(), include_prereleases);
                        if newer.is_empty() { UpdateStatus::UpToDate } else { UpdateStatus::Available(newer) }
                    },
                    Err(error) => {
                        log::warn!("recherche de mise à jour : {error:#}");
                        UpdateStatus::Failed(format!("{error:#}"))
                    },
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Date et heure de la dernière recherche, si elle a eu lieu.
    pub(super) fn last_update_check(&self) -> Option<String> {
        let seconds: i64 = self.store.as_ref()?.get_value(LAST_CHECK).ok().flatten()?.parse().ok()?;
        let zoned = jiff::Timestamp::from_second(seconds).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system());
        Some(format!("{:02}/{:02}/{} à {:02}:{:02}", zoned.day(), zoned.month(), zoned.year(), zoned.hour(), zoned.minute()))
    }

    /// Télécharge la version la plus récente et met ses fichiers en place.
    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let UpdateStatus::Available(releases) = &self.update else { return };
        let Some(asset) = releases.first().and_then(|release| release.asset.clone()) else { return };
        let Some(install_dir) = profile::exe_dir() else { return };
        let staging = self.profile.data_dir.join("update");
        let received = Arc::new(AtomicU64::new(0));
        self.update = UpdateStatus::Downloading { received: 0, total: asset.size };

        let progress = received.clone();
        let total = asset.size;
        let job = cx.background_executor().spawn(async move {
            let files = update::download(&asset, &staging, |bytes| progress.store(bytes, Ordering::Relaxed))?;
            update::apply(&files, &install_dir)
        });
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut job = std::pin::pin!(job);
            // La progression est relue régulièrement pendant le téléchargement.
            let result = loop {
                let timer = cx.background_executor().timer(Duration::from_millis(250));
                futures::pin_mut!(timer);
                match futures::future::select(job.as_mut(), timer).await {
                    futures::future::Either::Left((result, _)) => break result,
                    futures::future::Either::Right(_) => {
                        let bytes = received.load(Ordering::Relaxed);
                        let alive = this.update(cx, |this, cx| {
                            this.update = UpdateStatus::Downloading { received: bytes, total };
                            cx.notify();
                        });
                        if alive.is_err() {
                            return;
                        }
                    },
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(()) => UpdateStatus::Ready,
                    Err(error) => {
                        log::error!("mise à jour : {error:#}");
                        UpdateStatus::Failed(format!("{error:#}"))
                    },
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Relance TitanFox (la nouvelle version) et quitte celle-ci.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.save_session(true);
        // La nouvelle instance ne doit pas confier son lancement à celle-ci.
        crate::instance::release(&self.profile.data_dir);
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn()) {
            Ok(_) => cx.quit(),
            Err(error) => self.update = UpdateStatus::Failed(format!("redémarrage impossible : {error}")),
        }
    }

    /// Texte avec `**gras**` et `` `code` `` mis en forme.
    fn rich_text(text: &str, theme: &Theme) -> StyledText {
        let (plain, spans) = update::inline_spans(text);
        let highlights = spans.into_iter().map(|(range, emphasis)| {
            let style = match emphasis {
                Emphasis::Strong => HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
                Emphasis::Code => HighlightStyle {
                    color: Some(theme.primary),
                    background_color: Some(theme.surface_container_highest),
                    ..Default::default()
                },
            };
            (range, style)
        });
        StyledText::new(SharedString::from(plain)).with_highlights(highlights.collect::<Vec<_>>())
    }

    /// Détail d'une version : titres, listes et paragraphes.
    fn render_notes(blocks: &[Block], theme: &Theme) -> Div {
        let mut out = div().flex().flex_col().gap(px(6.));
        for block in blocks {
            out = out.child(match block {
                Block::Heading(text) => div().pt(px(10.)).title_small().text_color(theme.on_surface).child(text.clone()),
                Block::Bullet(text) => div()
                    .flex()
                    .gap(px(10.))
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .child(div().mt(px(7.)).size(px(6.)).flex_none().rounded_full().bg(theme.primary))
                    .child(div().flex_1().min_w_0().child(Self::rich_text(text, theme))),
                Block::Paragraph(text) => {
                    div().body_medium().text_color(theme.on_surface_variant).child(Self::rich_text(text, theme))
                },
            });
        }
        out
    }

    pub(super) fn render_updates(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let current = Version::current();

        // Versions à présenter : celles à venir, sinon la version installée
        // (journal embarqué).
        let releases: Vec<(String, String, String)> = match &self.update {
            UpdateStatus::Available(releases) => releases
                .iter()
                .map(|release| (release.version.to_string(), release.date.clone(), release.body.clone()))
                .collect(),
            _ => update::changelog_section(update::CHANGELOG, &current)
                .map(|body| vec![(current.to_string(), String::new(), body)])
                .unwrap_or_default(),
        };

        let (headline, status) = match &self.update {
            UpdateStatus::Idle | UpdateStatus::UpToDate => {
                (format!("Nouveautés de TitanFox {current}"), "Vous utilisez la dernière version.".to_owned())
            },
            UpdateStatus::Checking => (format!("TitanFox {current}"), "Recherche de mises à jour…".to_owned()),
            UpdateStatus::Available(list) => (
                format!("TitanFox {} est disponible", list[0].version),
                format!("Vous utilisez la version {current}."),
            ),
            UpdateStatus::Downloading { received, total } => (
                "Téléchargement de la mise à jour".to_owned(),
                format!("{} sur {}", super::settings_page::human_size(*received), super::settings_page::human_size(*total)),
            ),
            UpdateStatus::Ready => ("Mise à jour installée".to_owned(), "Redémarrez TitanFox pour l'utiliser.".to_owned()),
            UpdateStatus::Failed(error) => (format!("TitanFox {current}"), format!("La recherche a échoué : {error}")),
        };

        // Action principale.
        let action = match &self.update {
            UpdateStatus::Available(list) => {
                let release = &list[0];
                let writable = self.profile.portable;
                if release.asset.is_some() && writable {
                    Some(filled_button("install-update", "Installer la mise à jour", &theme).on_click(cx.listener(
                        |this, _, window, cx| this.install_update(window, cx),
                    )))
                } else {
                    let url = release.page_url.clone();
                    Some(filled_button("open-release", "Ouvrir la page de téléchargement", &theme).on_click(cx.listener(
                        move |this, _, window, cx| this.open_url_in_new_tab(url.clone(), window, cx),
                    )))
                }
            },
            UpdateStatus::Ready => Some(
                filled_button("restart", "Redémarrer maintenant", &theme).on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
            ),
            UpdateStatus::Checking | UpdateStatus::Downloading { .. } => None,
            _ => Some(
                text_button("check-now", "Rechercher une mise à jour", theme.primary)
                    .on_click(cx.listener(|this, _, window, cx| this.check_for_updates(true, window, cx))),
            ),
        };

        let progress = match &self.update {
            UpdateStatus::Downloading { received, total } if *total > 0 => {
                let fraction = (*received as f32 / *total as f32).clamp(0.0, 1.0);
                Some(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme.secondary_container)
                        .child(div().h_full().w(gpui::relative(fraction)).rounded_full().bg(theme.primary)),
                )
            },
            _ => None,
        };

        // Résumé : le premier paragraphe de chaque version, en tête.
        let notes: Vec<(String, String, update::Notes)> =
            releases.into_iter().map(|(version, date, body)| (version, date, update::parse_notes(&body))).collect();
        let summaries: Vec<_> = notes.iter().filter(|(_, _, n)| !n.summary.is_empty()).collect();
        let summary_card = (!summaries.is_empty()).then(|| {
            let mut card = div()
                .mt(px(24.))
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .rounded(shape::MEDIUM)
                .bg(theme.primary_container)
                .text_color(theme.on_primary_container)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .title_medium()
                        .child(icon(Icon::NewReleases, px(22.), theme.on_primary_container))
                        .child("En résumé"),
                );
            let several = summaries.len() > 1;
            for (version, _, note) in summaries {
                let mut line = div().flex().flex_col().gap(px(2.)).body_large();
                if several {
                    line = line.child(div().label_large().child(format!("Version {version}")));
                }
                card = card.child(line.child(Self::rich_text(&note.summary, &theme)));
            }
            card
        });

        // Détail, version par version.
        let mut details = div().flex().flex_col().gap(px(16.)).mt(px(24.)).pb(px(40.));
        if !notes.is_empty() {
            details = details.child(div().title_large().text_color(theme.on_surface).child("Détail des changements"));
        }
        for (version, date, note) in &notes {
            let heading = if date.is_empty() { format!("Version {version}") } else { format!("Version {version} — {date}") };
            details = details.child(
                div()
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .rounded(shape::MEDIUM)
                    .bg(theme.surface_container_low)
                    .child(div().title_medium().text_color(theme.primary).child(heading))
                    .child(Self::render_notes(&note.blocks, &theme)),
            );
        }

        let content = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .child(
                div()
                    .pt(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(icon(Icon::Update, px(40.), theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().headline_small().text_color(theme.on_surface).child(headline))
                            .child(div().body_medium().text_color(theme.on_surface_variant).child(status)),
                    )
                    .children(action),
            )
            .children(progress.map(|bar| div().mt(px(16.)).child(bar)))
            .children(summary_card)
            .child(details);

        div().size_full().child(
            div()
                .id("updates-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px(px(24.)).child(content)),
        )
    }
}
