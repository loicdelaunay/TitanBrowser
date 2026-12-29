//! Mises à jour : recherche périodique des nouvelles versions, téléchargement
//! en arrière-plan, notification en haut à droite et page « Mises à jour »
//! (journal des modifications : résumé puis détail).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, Bounds, Context, Div, FontStyle, FontWeight, HighlightStyle, Pixels,
    SharedString, StyledText, Window, anchored, deferred, div, img, point, prelude::*, px,
};

use super::Browser;
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, text_button};
use crate::update::{self, Block, Emphasis, Release, Version};

/// Clé de la dernière recherche de mise à jour (secondes Unix).
const LAST_CHECK: &str = "update.last_check";
/// Version dont la notification a été fermée : elle ne revient pas toute seule.
const TOAST_DISMISSED: &str = "update.toast_dismissed";
/// La fenêtre principale regarde à cet intervalle si une recherche est due.
const POLL: Duration = Duration::from_secs(60);
/// Fréquences de recherche proposées dans les réglages (minutes).
pub(super) const CHECK_INTERVALS: [(u32, &str); 6] =
    [(15, "15 min"), (30, "30 min"), (60, "1 h"), (180, "3 h"), (360, "6 h"), (1440, "24 h")];
/// Largeur de la notification.
const TOAST_WIDTH: f32 = 380.;

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    /// Versions plus récentes, la plus récente d'abord.
    Available(Vec<Release>),
    Downloading { received: u64, total: u64 },
    /// Nouvelle version téléchargée et préparée : elle s'installe au
    /// redémarrage.
    Ready,
    /// Préparée, mais les fichiers n'ont pas pu être remplacés : à retenter,
    /// ou à forcer avec les droits d'administrateur.
    Blocked(String),
    Failed(String),
}

/// Notification de mise à jour, en haut à droite de la fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateToast {
    /// Version annoncée.
    version: Version,
    /// Notes dépliées (« Voir plus »).
    expanded: bool,
}

/// Une recherche automatique est due : `interval_minutes` se sont écoulées
/// depuis la dernière (ou l'horloge a reculé).
fn check_due(last: i64, now: i64, interval_minutes: u32) -> bool {
    now < last || now - last >= i64::from(interval_minutes.max(5)) * 60
}

impl Browser {
    /// Fenêtre principale : recherche au démarrage, puis à la fréquence
    /// choisie dans les réglages (toutes les heures par défaut).
    pub(super) fn start_update_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings().check_updates {
            self.check_for_updates(false, window, cx);
        }
        self._update_poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.settings().check_updates {
                        this.check_for_updates(false, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Cherche une nouvelle version ; `forced` (bouton « Rechercher ») ignore
    /// la fréquence et ne télécharge rien tout seul.
    pub(super) fn check_for_updates(&mut self, forced: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Ready | UpdateStatus::Blocked(_)) {
            return;
        }
        if !forced {
            let last = self
                .store
                .as_ref()
                .and_then(|store| store.get_value(LAST_CHECK).ok().flatten())
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0);
            if !check_due(last, super::now(), self.settings().update_check_minutes) {
                return;
            }
        }
        self.update = UpdateStatus::Checking;
        let include_prereleases = self.settings().include_prereleases;
        let fetch = cx.background_executor().spawn(async move { update::fetch_releases() });
        self.update_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = fetch.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.with_store(|store| store.set_value(LAST_CHECK, &super::now().to_string()));
                match result {
                    Ok(releases) => {
                        let newer = update::newer_releases(releases, &Version::current(), include_prereleases);
                        if newer.is_empty() {
                            this.update = UpdateStatus::UpToDate;
                            this.update_releases.clear();
                            this.update_toast = None;
                        } else {
                            this.update_releases = newer.clone();
                            this.update = UpdateStatus::Available(newer);
                            if !forced {
                                this.on_update_found(window, cx);
                            }
                        }
                    },
                    Err(error) => {
                        log::warn!("recherche de mise à jour : {error:#}");
                        this.update = UpdateStatus::Failed(format!("{error:#}"));
                    },
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Recherche automatique fructueuse : téléchargement en arrière-plan
    /// (la notification arrive quand la version est prête), sinon la
    /// notification tout de suite.
    fn on_update_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(latest) = self.update_releases.first() else { return };
        if self.settings().auto_download_updates && self.can_install(latest) {
            self.install_update(window, cx);
        } else {
            self.show_update_toast(false, cx);
        }
    }

    /// L'archive de cette version peut être installée ici (installation
    /// portable sous Windows, TitanFox.app dans Applications sous macOS).
    fn can_install(&self, release: &Release) -> bool {
        release.asset.is_some() && self.can_self_update()
    }

    pub(super) fn can_self_update(&self) -> bool {
        update::self_update_dir(self.profile.portable).is_some()
    }

    /// Affiche la notification de la dernière version trouvée. Sans `asked`,
    /// une notification déjà fermée pour cette version ne revient pas, et
    /// rien ne s'affiche par-dessus la page des mises à jour.
    pub(super) fn show_update_toast(&mut self, asked: bool, cx: &mut Context<Self>) {
        let Some(version) = self.update_releases.first().map(|release| release.version.clone()) else { return };
        if self.update_toast.as_ref().is_some_and(|toast| toast.version == version) {
            return;
        }
        if !asked {
            let dismissed = self.store.as_ref().and_then(|store| store.get_value(TOAST_DISMISSED).ok().flatten());
            let on_page = self.tabs.get(self.active).is_some_and(|tab| tab.content == super::TabContent::Page(InternalPage::Updates));
            if on_page || dismissed.as_deref() == Some(version.to_string().as_str()) {
                return;
            }
        }
        self.update_toast = Some(UpdateToast { version, expanded: false });
        cx.notify();
    }

    /// Ferme la notification ; elle ne reviendra pas d'elle-même pour cette
    /// version (la puce de la barre d'outils la rouvre).
    fn dismiss_update_toast(&mut self, cx: &mut Context<Self>) {
        if let Some(toast) = self.update_toast.take() {
            self.with_store(|store| store.set_value(TOAST_DISMISSED, &toast.version.to_string()));
        }
        self.update_toast_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// Date et heure de la dernière recherche, si elle a eu lieu.
    pub(super) fn last_update_check(&self) -> Option<String> {
        let seconds: i64 = self.store.as_ref()?.get_value(LAST_CHECK).ok().flatten()?.parse().ok()?;
        let zoned = jiff::Timestamp::from_second(seconds).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system());
        Some(format!("{:02}/{:02}/{} à {:02}:{:02}", zoned.day(), zoned.month(), zoned.year(), zoned.hour(), zoned.minute()))
    }

    /// Télécharge la version la plus récente et la prépare, sans toucher aux
    /// exécutables en service : elle s'installe au redémarrage.
    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.update, UpdateStatus::Available(_) | UpdateStatus::Failed(_)) {
            return;
        }
        let Some(latest) = self.update_releases.first().cloned() else { return };
        let Some(asset) = latest.asset.clone().filter(|_| self.can_self_update()) else { return };
        let staging = crate::profiles::base_dir().join(update::STAGING_DIR);
        let received = Arc::new(AtomicU64::new(0));
        self.update = UpdateStatus::Downloading { received: 0, total: asset.size };

        let progress = received.clone();
        let total = asset.size;
        let version = latest.version.clone();
        let job = cx.background_executor().spawn(async move {
            update::download(&asset, &staging, |bytes| progress.store(bytes, Ordering::Relaxed))?;
            update::mark_staged(&staging, &version)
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
                match result {
                    Ok(()) => {
                        this.update = UpdateStatus::Ready;
                        this.show_update_toast(false, cx);
                    },
                    Err(error) => {
                        log::error!("mise à jour : {error:#}");
                        this.update = UpdateStatus::Failed(format!("{error:#}"));
                    },
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Installe la version préparée, relance TitanFox (la nouvelle version)
    /// et quitte celle-ci.
    fn restart(&mut self, cx: &mut Context<Self>) {
        // Les autres profils se servent des fichiers à remplacer.
        let others: Vec<String> = crate::profiles::others_running().into_iter().map(|entry| entry.name).collect();
        if !others.is_empty() {
            self.notice = Some(format!("Fermez d'abord les autres profils ouverts : {}.", others.join(", ")));
            cx.notify();
            return;
        }
        self.save_session(true);
        let install_dir = update::self_update_dir(self.profile.portable);
        if let Some(dir) = install_dir.as_deref() {
            let staging = crate::profiles::base_dir().join(update::STAGING_DIR);
            if let Err(error) = update::apply_staged(&staging, dir, &Version::current()) {
                log::error!("installation de la mise à jour : {error:#}");
                self.update = UpdateStatus::Blocked(format!("{error:#}"));
                cx.notify();
                return;
            }
        }
        // La nouvelle instance ne doit pas confier son lancement à celle-ci.
        crate::instance::release(&self.profile.data_dir);
        // Chemin connu d'avance : celui de l'exécutable en service a été renommé.
        let exe = install_dir.map(|dir| update::shell_path(&dir)).filter(|path| path.exists());
        match exe.map_or_else(std::env::current_exe, Ok).and_then(|exe| std::process::Command::new(exe).args(crate::profiles::argument()).spawn()) {
            Ok(_) => cx.quit(),
            Err(error) => self.update = UpdateStatus::Failed(format!("redémarrage impossible : {error}")),
        }
    }

    /// Installation refusée par Windows : TitanFox se relance avec les droits
    /// d'administrateur, arrête ce qui bloque et installe (voir
    /// [`crate::force_update`]).
    fn force_install(&mut self, cx: &mut Context<Self>) {
        self.save_session(true);
        match crate::force_update::start() {
            Ok(()) => {
                crate::instance::release(&self.profile.data_dir);
                cx.quit();
            },
            Err(error) => {
                log::error!("installation forcée : {error:#}");
                self.update = UpdateStatus::Blocked(format!("{error:#}"));
                cx.notify();
            },
        }
    }

    /// Texte avec `**gras**`, `*italique*` et `` `code` `` mis en forme.
    fn rich_text(text: &str, theme: &Theme) -> StyledText {
        let (plain, spans) = update::inline_spans(text);
        let highlights = spans.into_iter().map(|(range, emphasis)| {
            let style = match emphasis {
                Emphasis::Strong => HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
                Emphasis::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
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

    fn blocked_advice() -> &'static str {
        if crate::force_update::AVAILABLE {
            "« Forcer » demande les droits d'administrateur à Windows et arrête les anciens processus de TitanFox."
        } else {
            "Fermez les autres fenêtres de TitanFox et réessayez."
        }
    }

    /// Bouton principal d'une installation bloquée.
    fn blocked_action(&self, place: &'static str, theme: &Theme, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        if crate::force_update::AVAILABLE {
            filled_button((place, 1usize), "Forcer (administrateur)", theme)
                .on_click(cx.listener(|this, _, _, cx| this.force_install(cx)))
        } else {
            filled_button((place, 2usize), "Réessayer", theme).on_click(cx.listener(|this, _, _, cx| this.restart(cx)))
        }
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
        let releases: Vec<(String, String, String)> = if self.update_releases.is_empty() {
            update::changelog_section(update::CHANGELOG, &current)
                .map(|body| vec![(current.to_string(), String::new(), body)])
                .unwrap_or_default()
        } else {
            self.update_releases
                .iter()
                .map(|release| (release.version.to_string(), release.date.clone(), release.body.clone()))
                .collect()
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
            UpdateStatus::Ready => (
                format!("TitanFox {} est prête", self.update_releases.first().map(|r| r.version.to_string()).unwrap_or_default()),
                "Redémarrez TitanFox pour l'installer.".to_owned(),
            ),
            UpdateStatus::Blocked(error) => {
                ("La mise à jour n'a pas pu s'installer".to_owned(), format!("{error}. {}", Self::blocked_advice()))
            },
            UpdateStatus::Failed(error) => (format!("TitanFox {current}"), format!("La mise à jour a échoué : {error}")),
        };

        // Action principale.
        let action = match &self.update {
            UpdateStatus::Available(list) => {
                let release = &list[0];
                if self.can_install(release) {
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
            UpdateStatus::Blocked(_) => Some(self.blocked_action("page", &theme, cx)),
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

// --- Notification -----------------------------------------------------------

impl Browser {
    /// Notification de mise à jour, façon Discord : une carte en haut à
    /// droite, au-dessus de la page, avec le résumé des changements, « Voir
    /// plus » pour le détail et l'action du moment (mettre à jour,
    /// redémarrer).
    pub(super) fn render_update_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Pas par-dessus une vidéo ou une page en plein écran : elle attend.
        let shown = self.update_toast.is_some()
            && self.fullscreen.is_none()
            && !self.update_releases.is_empty()
            && !matches!(self.update, UpdateStatus::Idle | UpdateStatus::UpToDate);
        if !shown {
            if self.update_toast_rect.get().is_some() {
                self.update_toast_rect.set(None);
                self.sync_occlusion();
            }
            return None;
        }
        let toast = self.update_toast.clone()?;
        let latest = self.update_releases.first()?.clone();
        let theme = Theme::get(cx);
        let current = Version::current();
        let ready = self.update == UpdateStatus::Ready;
        let downloading = match self.update {
            UpdateStatus::Downloading { received, total } => Some((received, total)),
            _ => None,
        };
        let failed = match &self.update {
            UpdateStatus::Failed(error) => Some(error.clone()),
            UpdateStatus::Blocked(error) => Some(format!("{error}. {}", Self::blocked_advice())),
            _ => None,
        };
        let (title, badge) = if ready {
            ("Mise à jour prête", Icon::Update)
        } else if downloading.is_some() {
            ("Téléchargement de la mise à jour…", Icon::Download)
        } else if matches!(self.update, UpdateStatus::Blocked(_)) {
            ("Mise à jour bloquée", Icon::Error)
        } else {
            ("Mise à jour disponible", Icon::NewReleases)
        };

        let notes: Vec<(Release, update::Notes)> =
            self.update_releases.iter().map(|release| (release.clone(), update::parse_notes(&release.body))).collect();
        let summary = notes
            .iter()
            .map(|(_, note)| note.summary.clone())
            .find(|summary| !summary.is_empty())
            .unwrap_or_else(|| "Une nouvelle version de TitanFox est disponible.".to_owned());
        let has_more = notes.len() > 1 || notes.iter().any(|(_, note)| !note.blocks.is_empty());
        let expanded = toast.expanded && has_more;

        // En-tête : logo avec une pastille d'état, titre, version, fermeture.
        let close_hover = theme.hover(theme.on_surface_variant);
        let header = div()
            .flex()
            .items_center()
            .gap(sp(12.))
            .child(
                div()
                    .relative()
                    .size(sp(40.))
                    .flex_none()
                    .child(img(super::pages::logo()).size(sp(40.)).rounded_full())
                    .child(
                        div()
                            .absolute()
                            .right(px(-3.))
                            .bottom(px(-3.))
                            .size(sp(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_2()
                            .border_color(theme.surface_container_high)
                            .bg(theme.primary)
                            .child(icon(badge, ic(12.), theme.on_primary)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().title_small().text_color(theme.on_surface).truncate().child(title))
                    .child(
                        div()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .truncate()
                            .child(format!("TitanFox {} · vous utilisez la {current}", latest.version)),
                    ),
            )
            .child(
                div()
                    .id("update-toast-close")
                    .size(sp(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(move |style| style.bg(close_hover))
                    .tooltip(crate::ui::tooltip("Fermer (la puce de la barre d'outils la rouvre)"))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_update_toast(cx)))
                    .child(icon(Icon::Close, ic(18.), theme.on_surface_variant)),
            );

        let summary_text = div()
            .body_medium()
            .text_color(theme.on_surface_variant)
            .when(!expanded, |text| text.line_clamp(3))
            .child(Self::rich_text(&summary, &theme));

        // « Voir plus » : le détail de chaque version, dans une zone qui défile.
        let details = expanded.then(|| {
            let several = notes.len() > 1;
            let mut list = div().flex().flex_col().gap(sp(10.)).pr(sp(6.));
            for (index, (release, note)) in notes.iter().enumerate() {
                let mut section = div().flex().flex_col().gap(sp(2.));
                if several {
                    let heading = if release.date.is_empty() {
                        format!("Version {}", release.version)
                    } else {
                        format!("Version {} — {}", release.version, release.date)
                    };
                    section = section.child(div().label_large().text_color(theme.primary).child(heading));
                    // Le résumé de la plus récente est déjà affiché au-dessus.
                    if index > 0 && !note.summary.is_empty() {
                        section = section.child(
                            div().body_medium().text_color(theme.on_surface_variant).child(Self::rich_text(&note.summary, &theme)),
                        );
                    }
                }
                list = list.child(section.child(Self::render_notes(&note.blocks, &theme)));
            }
            div()
                .flex()
                .flex_col()
                .gap(sp(8.))
                .child(crate::ui::divider(&theme))
                .child(div().id("update-toast-notes").max_h(px(280.)).overflow_y_scroll().child(list))
                .child(
                    div().flex().child(
                        text_button("update-toast-page", "Ouvrir la page des nouveautés", theme.primary)
                            .h(sp(30.))
                            .px(sp(8.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_toast = None;
                                this.show_page(InternalPage::Updates, window, cx);
                            })),
                    ),
                )
        });

        let progress = downloading.filter(|(_, total)| *total > 0).map(|(received, total)| {
            let fraction = (received as f32 / total as f32).clamp(0.0, 1.0);
            div()
                .flex()
                .flex_col()
                .gap(sp(4.))
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme.secondary_container)
                        .child(div().h_full().w(gpui::relative(fraction)).rounded_full().bg(theme.primary)),
                )
                .child(div().body_small().text_color(theme.on_surface_variant).child(format!(
                    "{} sur {}",
                    super::settings_page::human_size(received),
                    super::settings_page::human_size(total)
                )))
        });
        let error = failed.map(|error| div().body_small().text_color(theme.error).child(format!("Échec : {error}")));

        // Pied : « Voir plus » à gauche, actions à droite.
        let toggle = has_more.then(|| {
            let (label, glyph) = if expanded { ("Voir moins", Icon::ExpandLess) } else { ("Voir plus", Icon::ExpandMore) };
            let hover = theme.primary.opacity(0.08);
            div()
                .id("update-toast-more")
                .h(sp(32.))
                .pl(sp(8.))
                .pr(sp(4.))
                .flex()
                .items_center()
                .gap(sp(2.))
                .rounded_full()
                .label_large()
                .text_color(theme.primary)
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(toast) = this.update_toast.as_mut() {
                        toast.expanded = !toast.expanded;
                    }
                    cx.notify();
                }))
                .child(label)
                .child(icon(glyph, ic(18.), theme.primary))
        });
        let primary = if matches!(self.update, UpdateStatus::Blocked(_)) {
            Some(self.blocked_action("update-toast-blocked", &theme, cx))
        } else if ready {
            Some(
                filled_button("update-toast-restart", "Redémarrer", &theme)
                    .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
            )
        } else if downloading.is_some() {
            None
        } else if self.can_install(&latest) {
            Some(
                filled_button("update-toast-install", "Mettre à jour", &theme)
                    .on_click(cx.listener(|this, _, window, cx| this.install_update(window, cx))),
            )
        } else {
            let url = latest.page_url.clone();
            Some(filled_button("update-toast-open", "Télécharger", &theme).on_click(cx.listener(move |this, _, window, cx| {
                this.update_toast = None;
                this.open_url_in_new_tab(url.clone(), window, cx);
            })))
        };
        let footer = div()
            .flex()
            .items_center()
            .gap(sp(4.))
            .children(toggle)
            .child(div().flex_1())
            .child(
                text_button("update-toast-later", "Plus tard", theme.primary)
                    .h(sp(32.))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_update_toast(cx))),
            )
            .children(primary.map(|button| button.h(sp(32.)).px(sp(16.))));

        let card = div()
            .w(px(TOAST_WIDTH))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(header)
            .child(summary_text)
            .children(details)
            .children(progress)
            .children(error)
            .child(footer);
        let card = self
            .floating(card, self.update_toast_rect.clone(), window, cx)
            .bg(theme.surface_container_high)
            .shadow_xl();

        // Arrivée en douceur, en glissant depuis le haut.
        let version = &toast.version;
        let key = version.major * 1_000_000 + version.minor * 1_000 + version.patch;
        let card = card.with_animation(
            ("update-toast", key),
            Animation::new(Duration::from_millis(280)).with_easing(gpui::ease_out_quint()),
            |card, delta| card.opacity(delta).top(px(-14. * (1. - delta))),
        );

        // En haut à droite de la zone de page, sous les barres.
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
    fn automatic_checks_follow_the_chosen_interval() {
        let hour = 3600;
        assert!(check_due(0, 1_000_000, 60), "jamais vérifié");
        assert!(!check_due(1_000_000, 1_000_000 + hour - 1, 60));
        assert!(check_due(1_000_000, 1_000_000 + hour, 60));
        assert!(!check_due(1_000_000, 1_000_000 + 20 * 60, 30));
        assert!(check_due(1_000_000, 1_000_000 + 30 * 60, 30));
        // Jamais moins de 5 minutes, même avec un réglage à 0.
        assert!(!check_due(1_000_000, 1_000_000 + 60, 0));
        // Horloge remise en arrière : on vérifie.
        assert!(check_due(1_000_000, 999_000, 60));
    }

    #[test]
    fn interval_choices_include_the_default() {
        let default = crate::settings::Settings::default().update_check_minutes;
        assert_eq!(default, 60, "toutes les heures par défaut");
        assert!(CHECK_INTERVALS.iter().any(|(minutes, _)| *minutes == default));
    }
}
