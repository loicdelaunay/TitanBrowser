//! Téléchargements : demande du moteur, bouton de la barre d'outils, panneau
//! rapide et page `titanfox://downloads` (gestionnaire façon Free Download
//! Manager : segments, pause et reprise, torrents).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    Anchor, Bounds, ClickEvent, Context, Div, PathPromptOptions, Pixels, Stateful, Window, canvas, div, point,
    prelude::*, px, relative,
};
use serde_json::{Value, json};
use titanfox_addons::{MediaAsk, Reply};
use titanfox_downloads::{DownloadId, DownloadInfo, HttpRequest, Kind, Manager, MediaRequest, Session, State, TorrentSource, wants_account};
use titanfox_ipc::ShellMsg;

use super::Browser;
use super::TabId;
use super::media_session::{Work, is_youtube};
use super::overlay::OverlayKind;
use super::settings_page::human_size;
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::platform;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, icon_button, progress_ring, switch, text_button};

pub(super) const CLASSIC_HELP: &str = "La page télécharge elle-même le fichier, en une seule fois, comme dans Chrome : à activer si un site \
    refuse les téléchargements de TitanFox. Sans découpage, ni pause, ni reprise.";

/// Rafraîchissement de l'affichage pendant un téléchargement.
pub(super) const REFRESH: Duration = Duration::from_millis(500);

/// Le gestionnaire commun à toutes les fenêtres.
fn manager(cx: &gpui::App) -> Manager {
    cx.global::<crate::Downloads>().0.clone()
}

/// Durée lisible : « 1 h 05 min », « 3 min 20 s », « 12 s ».
fn human_duration(seconds: u64) -> String {
    match seconds {
        s if s >= 3600 => format!("{} h {:02} min", s / 3600, (s % 3600) / 60),
        s if s >= 60 => format!("{} min {:02} s", s / 60, s % 60),
        s => format!("{s} s"),
    }
}

/// Ligne d'état : taille, vitesse, temps restant ou fin.
fn status_line(info: &DownloadInfo) -> String {
    if let (State::Running, Some(stage)) = (&info.state, &info.stage) {
        return if stage.fraction > 0. { format!("{} · {} %", stage.label, (stage.fraction * 100.) as u32) } else { format!("{}…", stage.label) };
    }
    let size = match info.total {
        Some(total) => format!("{} sur {}", human_size(info.received), human_size(total)),
        None => human_size(info.received),
    };
    match &info.state {
        State::Queued => format!("En attente · {size}"),
        State::Paused => format!("En pause · {size}"),
        State::Failed(reason) => format!("Échec : {reason}"),
        State::Completed => match info.total {
            Some(total) => format!("Terminé · {}", human_size(total)),
            None => format!("Terminé · {}", human_size(info.received)),
        },
        State::Seeding => {
            let up = info.uploaded.map(|up| format!(" · {} envoyés", human_size(up))).unwrap_or_default();
            format!("Terminé, en partage{up}")
        },
        State::Running => {
            let mut parts = vec![size];
            if info.speed > 0 {
                parts.push(format!("{}/s", human_size(info.speed)));
                if let Some(total) = info.total {
                    let left = total.saturating_sub(info.received) / info.speed.max(1);
                    parts.push(format!("{} restantes", human_duration(left)));
                }
            }
            if let Some(peers) = info.peers {
                parts.push(format!("{peers} pair{}", if peers > 1 { "s" } else { "" }));
            }
            parts.join(" · ")
        },
    }
}

fn progress(info: &DownloadInfo) -> Option<f32> {
    if let Some(stage) = &info.stage {
        return Some(stage.fraction.clamp(0., 1.));
    }
    let total = info.total.filter(|total| *total > 0)?;
    Some((info.received as f32 / total as f32).clamp(0., 1.))
}

fn is_active(info: &DownloadInfo) -> bool {
    matches!(info.state, State::Running | State::Queued)
}

/// Avancement de l'ensemble des téléchargements en cours : en octets quand
/// leurs tailles sont connues, sinon la moyenne de ceux qui en annoncent un.
fn overall(active: &[&DownloadInfo]) -> Option<f32> {
    let sizes: Option<u64> = active.iter().map(|info| info.total.filter(|total| *total > 0 && info.stage.is_none())).sum();
    if let Some(total) = sizes.filter(|total| *total > 0) {
        let received: u64 = active.iter().map(|info| info.received).sum();
        return Some((received as f64 / total as f64).clamp(0., 1.) as f32);
    }
    let known: Vec<f32> = active.iter().filter_map(|info| progress(info)).collect();
    (!known.is_empty()).then(|| known.iter().sum::<f32>() / known.len() as f32)
}

/// Téléchargements en cours et leur avancement, pour l'icône du système.
pub(super) fn summary(cx: &gpui::App) -> (usize, Option<f32>) {
    let list = manager(cx).list();
    let active: Vec<&DownloadInfo> = list.iter().filter(|info| is_active(info)).collect();
    (active.len(), overall(&active))
}

/// Téléchargements que le moteur de la fenêtre écrit lui-même : ticket du
/// moteur et numéro dans la liste.
pub(super) struct EngineDownloads {
    manager: Manager,
    active: HashMap<u64, DownloadId>,
}

impl EngineDownloads {
    pub(super) fn new(cx: &gpui::App) -> Self {
        Self { manager: manager(cx), active: HashMap::new() }
    }

    /// Le moteur s'est arrêté : plus personne ne les écrit.
    pub(super) fn interrupt(&mut self) {
        for (_, id) in self.active.drain() {
            self.manager.browser_interrupted(id);
        }
    }
}

impl Drop for EngineDownloads {
    fn drop(&mut self) {
        self.interrupt();
    }
}

fn is_torrent(url: &str) -> bool {
    url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:"))
        || url::Url::parse(url).is_ok_and(|url| url.path().to_ascii_lowercase().ends_with(".torrent"))
}

/// Adresse affichée. Les données elles-mêmes, ou l'identifiant interne d'un
/// fichier de la page, n'apprennent rien : le site suffit.
fn shown_url(url: &str) -> String {
    match url.strip_prefix("blob:") {
        Some(inner) => format!("blob:{}", super::permissions::origin_of(inner).unwrap_or_default()),
        None if url.starts_with("data:") => "data:".to_owned(),
        None => url.to_owned(),
    }
}

/// Qui télécharge : le moteur (classique), ou le gestionnaire de TitanFox ?
fn by_engine(url: &str, engine_only: bool, classic: bool) -> bool {
    (engine_only || classic) && !is_torrent(url)
}

impl Browser {
    /// Le moteur a intercepté un téléchargement : il passe au gestionnaire.
    pub(super) fn start_download(&mut self, request: HttpRequest, window: &Window, cx: &mut Context<Self>) {
        let manager = manager(cx);
        if is_torrent(&request.url) {
            let magnet = request.url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:"));
            manager.add_torrent(if magnet { TorrentSource::Magnet(request.url) } else { TorrentSource::Url(request.url) }, None);
        } else if self.settings().download_ask && request.dir.is_none() {
            // « Toujours demander où enregistrer » : boîte « Enregistrer sous » du système.
            self.ask_download_path(request, cx);
            return;
        } else {
            manager.add_http(request);
        }
        self.downloads_seen = true;
        self.open_downloads_panel(window, cx);
        cx.notify();
    }

    /// L'addon `addon` demande les qualités d'une vidéo, ou son téléchargement.
    pub(super) fn on_addon_media(&mut self, id: TabId, addon: String, ask: MediaAsk, reply: Reply, window: &Window, cx: &mut Context<Self>) {
        match ask {
            MediaAsk::Status => {
                let (ready, received, total) = manager(cx).media_status();
                self.run_in_page(id, reply.script(Ok(json!({ "ready": ready, "received": received, "total": total }))));
            },
            MediaAsk::Info { url, session: true } => self.ask_media_session(id, addon, Work::Info { url }, reply, cx),
            MediaAsk::Info { url, session: false } => self.find_media(id, url, None, reply, cx),
            MediaAsk::Download { url, mut value } => {
                value["url"] = Value::String(url);
                // Le dossier ne se choisit jamais depuis une page.
                value["dir"] = Value::Null;
                let request = serde_json::from_value::<MediaRequest>(value).map_err(|error| format!("demande illisible : {error}"));
                match request.and_then(|request| request.check().map(|()| request)) {
                    Ok(request) if request.session => self.ask_media_session(id, addon, Work::Download { request }, reply, cx),
                    Ok(request) => self.add_media(id, request, None, reply, window, cx),
                    Err(error) => self.run_in_page(id, reply.script(Err(error))),
                }
            },
        }
    }

    /// Qualités d'une vidéo, demandées au site hors du fil d'interface.
    pub(super) fn find_media(&mut self, id: TabId, url: String, session: Option<Session>, reply: Reply, cx: &mut Context<Self>) {
        let manager = manager(cx);
        // Seule la session de YouTube peut être prêtée.
        let can_sign_in = session.is_none() && is_youtube(&url);
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { manager.media_info(&url, session.as_ref()) }).await;
            let script = match found {
                Err(reason) if can_sign_in && wants_account(&reason) => reply.refusal(&reason, "account"),
                found => reply.script(found),
            };
            let _ = this.update(cx, |this, _| this.run_in_page(id, script));
        })
        .detach();
    }

    /// Ajoute une vidéo aux téléchargements, déjà vérifiée.
    pub(super) fn add_media(
        &mut self,
        id: TabId,
        request: MediaRequest,
        session: Option<Session>,
        reply: Reply,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let manager = manager(cx);
        if !self.settings().download_ask {
            let added = manager.add_media(request, session).map(|id| json!(id));
            self.run_in_page(id, reply.script(added));
            self.downloads_seen = true;
            self.open_downloads_panel(window, cx);
            cx.notify();
            return;
        }
        // « Toujours demander où enregistrer » : le nom vient de la vidéo, seul le dossier se choisit.
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Enregistrer ici".into()) });
        cx.spawn(async move |this, cx| {
            let folder = receiver.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next());
            let _ = this.update(cx, |this, cx| {
                let added = match folder {
                    Some(dir) => manager.add_media(MediaRequest { dir: Some(dir), ..request }, session).map(|id| json!(id)),
                    None => Err("téléchargement annulé".into()),
                };
                this.downloads_seen |= added.is_ok();
                this.run_in_page(id, reply.script(added));
                cx.notify();
            });
        })
        .detach();
    }

    /// Demande où enregistrer le fichier, puis le télécharge là (rien si on annule).
    fn ask_download_path(&mut self, mut request: HttpRequest, cx: &mut Context<Self>) {
        let folder = self.settings().download_dir.as_ref().map(PathBuf::from).unwrap_or_else(platform::downloads_dir);
        let suggested = request.filename.clone().or_else(|| {
            url::Url::parse(&request.url)
                .ok()
                .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_owned)))
                .filter(|name| !name.is_empty())
        });
        let receiver = cx.prompt_for_new_path(&folder, suggested.as_deref());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else { return };
            request.filename = path.file_name().map(|name| name.to_string_lossy().into_owned());
            request.dir = path.parent().map(PathBuf::from);
            let _ = this.update(cx, |this, cx| {
                manager(cx).add_http(request);
                this.downloads_seen = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Le moteur attend de savoir quoi faire d'un téléchargement (`ticket`).
    pub(super) fn on_engine_download(
        &mut self,
        ticket: u64,
        engine_only: bool,
        size: Option<u64>,
        request: HttpRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !by_engine(&request.url, engine_only, self.settings().download_classic) {
            self.send(ShellMsg::SaveDownload { ticket, path: None });
            self.start_download(request, window, cx);
            return;
        }
        let url = shown_url(&request.url);
        let name = request.filename.unwrap_or_default();
        if !self.settings().download_ask {
            self.save_by_engine(ticket, &url, &name, size, None, cx);
            self.open_downloads_panel(window, cx);
            return;
        }
        let folder = self.settings().download_dir.as_ref().map(PathBuf::from).unwrap_or_else(platform::downloads_dir);
        let receiver = cx.prompt_for_new_path(&folder, Some(&name).filter(|name| !name.is_empty()).map(String::as_str));
        cx.spawn(async move |this, cx| {
            let target = receiver.await.ok().and_then(Result::ok).flatten();
            let _ = this.update(cx, |this, cx| match target {
                Some(target) => this.save_by_engine(ticket, &url, &name, size, Some(target), cx),
                None => this.send(ShellMsg::SaveDownload { ticket, path: None }),
            });
        })
        .detach();
    }

    /// Réserve la place du fichier, l'ajoute à la liste et laisse le moteur l'écrire.
    fn save_by_engine(&mut self, ticket: u64, url: &str, name: &str, size: Option<u64>, target: Option<PathBuf>, cx: &mut Context<Self>) {
        let path = match manager(cx).add_browser(url, name, size, target) {
            Ok((id, path)) => {
                self.engine_downloads.active.insert(ticket, id);
                Some(path.to_string_lossy().into_owned())
            },
            Err(error) => {
                log::warn!("téléchargement classique impossible : {error}");
                manager(cx).add_failed(url, name, &format!("Enregistrement impossible : {error}"));
                None
            },
        };
        self.send(ShellMsg::SaveDownload { ticket, path });
        self.downloads_seen = true;
        cx.notify();
    }

    pub(super) fn on_download_progress(&mut self, ticket: u64, received: u64, total: Option<u64>) {
        let Some(id) = self.engine_downloads.active.get(&ticket) else { return };
        // Retiré de la liste, peut-être depuis une autre fenêtre.
        if !self.engine_downloads.manager.browser_progress(*id, received, total) {
            self.engine_downloads.active.remove(&ticket);
            self.send(ShellMsg::CancelDownload { ticket });
        }
    }

    pub(super) fn on_download_ended(&mut self, ticket: u64, error: Option<String>) {
        if let Some(id) = self.engine_downloads.active.remove(&ticket) {
            self.engine_downloads.manager.browser_ended(id, error);
        }
    }

    /// Retire de la liste ; ce qui n'est pas fini est arrêté et effacé.
    fn remove_download(&mut self, id: DownloadId, finished: bool, cx: &mut Context<Self>) {
        let ticket = self.engine_downloads.active.iter().find(|(_, active)| **active == id).map(|(ticket, _)| *ticket);
        if let Some(ticket) = ticket {
            self.engine_downloads.active.remove(&ticket);
            self.send(ShellMsg::CancelDownload { ticket });
        }
        manager(cx).cancel(id, !finished);
        cx.notify();
    }

    pub(super) fn toggle_classic_downloads(&mut self, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.download_classic = !s.download_classic);
    }

    /// Adresse ou lien magnet saisi sur la page des téléchargements.
    pub(super) fn add_download_from_input(&mut self, window: &Window, cx: &mut Context<Self>) {
        let input = self.download_input.read(cx).text().trim().to_owned();
        if input.is_empty() {
            return;
        }
        let valid = input.to_ascii_lowercase().starts_with("magnet:")
            || url::Url::parse(&input).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !valid {
            self.notice = Some("Adresse invalide : saisissez une adresse http(s) ou un lien magnet.".into());
            cx.notify();
            return;
        }
        self.download_input.update(cx, |input, cx| input.set_text("", cx));
        self.start_download(
            HttpRequest { url: input, referrer: None, cookies: None, user_agent: None, filename: None, dir: None },
            window,
            cx,
        );
    }

    /// Ajoute un fichier .torrent de l'ordinateur.
    fn add_torrent_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = this.update(cx, |this, cx| {
                    let manager = manager(cx);
                    for path in paths {
                        manager.add_torrent(TorrentSource::File(path), None);
                    }
                    this.downloads_seen = true;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Ctrl+J : la page des téléchargements.
    pub(super) fn show_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_page(InternalPage::Downloads, window, cx);
    }

    /// Ouvre le panneau rapide sous le bouton de la barre d'outils.
    fn open_downloads_panel(&mut self, window: &Window, cx: &mut Context<Self>) {
        let fallback = point(window.viewport_size().width - sp(136.), sp(92.));
        let position = self.download_button_at.unwrap_or(fallback);
        self.open_overlay(OverlayKind::Downloads, position, Anchor::TopRight, cx);
    }

    /// Le bouton de la barre d'outils, une fois un téléchargement lancé.
    pub(super) fn render_download_button(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let list = manager(cx).list();
        if !self.downloads_seen && !list.iter().any(is_active) {
            return None;
        }
        let theme = Theme::get(cx);
        let active: Vec<&DownloadInfo> = list.iter().filter(|info| is_active(info)).collect();
        let count = active.len();
        let failed = list.iter().take(5).any(|info| matches!(info.state, State::Failed(_)));
        // Terminé depuis la dernière ouverture du panneau : cercle plein.
        let fresh = count == 0 && self.downloads_fresh;
        let color = match count {
            0 if failed => theme.error,
            0 if !fresh => theme.on_surface_variant,
            _ => theme.primary,
        };
        let hover = theme.hover(theme.on_surface_variant);
        // Place du bouton : le panneau s'ouvre dessous, même sans clic.
        let browser = cx.entity().downgrade();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                let anchor = point(bounds.origin.x + bounds.size.width, bounds.origin.y + bounds.size.height + sp(4.));
                let _ = browser.update(cx, |this, _| this.download_button_at = Some(anchor));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        // Cercle qui se remplit ; taille inconnue : un arc qui tourne.
        let ring = (count > 0 || (fresh && !failed)).then(|| {
            let (start, sweep) = match (count, overall(&active)) {
                (0, _) => (0., 1.),
                (_, Some(fraction)) => (0., fraction.max(0.03)),
                (_, None) => {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                    ((now.as_millis() % 4000) as f32 / 4000., 0.25)
                },
            };
            div().absolute().inset(sp(4.)).child(progress_ring(theme.surface_container_highest, theme.primary, start, sweep))
        });
        let badge = (count > 0).then(|| {
            div()
                .absolute()
                .top(px(0.))
                .right(px(0.))
                .min_w(px(16.))
                .h(px(16.))
                .px(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme.primary)
                .text_color(theme.on_primary)
                .text_size(px(10.))
                .line_height(px(16.))
                .child(if count > 99 { "99+".to_owned() } else { count.to_string() })
        });
        Some(
            div()
                .id("downloads-button")
                .occlude()
                .relative()
                .size(sp(40.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .hover(move |style| style.bg(hover))
                .tooltip(crate::ui::tooltip(if active.is_empty() {
                    self.with_keys("Téléchargements", titanfox_ipc::Shortcut::ShowDownloads)
                } else {
                    let progress = overall(&active).map(|fraction| format!(" ({} %)", (fraction * 100.) as u32));
                    format!("{count} téléchargement(s) en cours{}", progress.unwrap_or_default())
                }))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    let position = this.download_button_at.unwrap_or(event.position());
                    this.toggle_overlay(OverlayKind::Downloads, position, Anchor::TopRight, cx);
                }))
                .child(measure)
                .children(ring)
                .child(icon(Icon::Download, if count > 0 || fresh { ic(18.) } else { ic(22.) }, color))
                .children(badge),
        )
    }

    /// Panneau rapide : les derniers téléchargements.
    pub(super) fn render_downloads_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let list = manager(cx).list();
        let mut body = div().w(px(400.)).flex().flex_col().py(sp(8.)).child(
            div()
                .px(sp(16.))
                .py(sp(6.))
                .flex()
                .items_center()
                .child(div().flex_1().title_small().child("Téléchargements"))
                .child(text_button("downloads-all", "Tout afficher", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.close_overlay(cx);
                        this.show_downloads(window, cx);
                    },
                ))),
        );
        if list.is_empty() {
            body = body.child(div().px(sp(16.)).py(sp(12.)).body_medium().text_color(theme.on_surface_variant).child("Aucun téléchargement."));
        }
        for info in list.into_iter().take(5) {
            body = body.child(self.render_download_row(&info, true, cx));
        }
        body
    }

    /// Une ligne de téléchargement ; `compact` : panneau rapide.
    fn render_download_row(&mut self, info: &DownloadInfo, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let id = info.id;
        let path = info.path.clone();
        let finished = matches!(info.state, State::Completed | State::Seeding);
        let glyph = match info.kind {
            Kind::Torrent => Icon::Sensors,
            Kind::Media => Icon::PlayArrow,
            Kind::Http | Kind::Browser if info.name.to_ascii_lowercase().ends_with(".pdf") => Icon::Pdf,
            Kind::Http | Kind::Browser => Icon::Description,
        };
        let status = status_line(info);
        let status_color = if matches!(info.state, State::Failed(_)) { theme.error } else { theme.on_surface_variant };

        // Barre de progression : un trait par segment, comme FDM.
        let bar = (!finished).then(|| {
            let mut bar = div().relative().w_full().h(px(6.)).rounded_full().overflow_hidden().bg(theme.surface_container_highest);
            let fill = if matches!(info.state, State::Running) { theme.primary } else { theme.outline };
            match (info.total, info.segments.is_empty() || info.stage.is_some()) {
                (Some(total), false) if total > 0 => {
                    for (start, end, received) in &info.segments {
                        let left = *start as f32 / total as f32;
                        let width = (*received).min(end.saturating_sub(*start)) as f32 / total as f32;
                        bar = bar.child(div().absolute().top_0().bottom_0().left(relative(left)).w(relative(width)).bg(fill));
                    }
                },
                _ => {
                    let width = progress(info).unwrap_or(if info.received > 0 { 0.5 } else { 0. });
                    bar = bar.child(div().h_full().w(relative(width)).bg(fill));
                },
            }
            bar
        });

        // Un clic sur ces boutons, ou entre eux, s'arrête là : la ligne
        // ouvrirait le fichier (« Retirer de la liste » le lançait).
        let mut actions = div()
            .id(("download-actions", id))
            .flex()
            .items_center()
            .gap(sp(2.))
            .flex_none()
            .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation());
        let small = |id: (&'static str, u64), glyph: Icon, tip: &'static str| {
            icon_button(id, glyph, &theme).size(sp(32.)).tooltip(crate::ui::tooltip(tip))
        };
        match &info.state {
            // Écrit par le moteur : ni pause, ni reprise.
            _ if info.kind == Kind::Browser => {},
            State::Running | State::Queued | State::Seeding => {
                actions = actions.child(small(("download-pause", id), Icon::Pause, "Mettre en pause").on_click(cx.listener(
                    move |_, _: &ClickEvent, _, cx| {
                        manager(cx).pause(id);
                        cx.notify();
                    },
                )));
            },
            State::Paused => {
                actions = actions.child(small(("download-resume", id), Icon::PlayArrow, "Reprendre").on_click(cx.listener(
                    move |_, _: &ClickEvent, _, cx| {
                        manager(cx).resume(id);
                        cx.notify();
                    },
                )));
            },
            State::Failed(_) => {
                actions = actions.child(small(("download-retry", id), Icon::Refresh, "Réessayer").on_click(cx.listener(
                    move |_, _: &ClickEvent, _, cx| {
                        manager(cx).retry(id);
                        cx.notify();
                    },
                )));
            },
            State::Completed => {},
        }
        if finished || (!compact && !path.as_os_str().is_empty()) {
            let reveal = path.clone();
            actions = actions.child(small(("download-folder", id), Icon::FolderOpen, "Afficher dans le dossier").on_click(
                move |_: &ClickEvent, _, _| platform::reveal_file(&reveal),
            ));
        }
        actions = actions.child(
            small(("download-remove", id), if finished { Icon::Close } else { Icon::Delete }, if finished {
                "Retirer de la liste (le fichier reste)"
            } else {
                "Annuler et supprimer le fichier partiel"
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_download(id, finished, cx))),
        );

        let hover = theme.hover(theme.on_surface);
        let open = path.clone();
        div()
            .id(("download-row", id))
            .w_full()
            .px(sp(if compact { 12. } else { 16. }))
            .py(sp(8.))
            .flex()
            .items_center()
            .gap(sp(12.))
            .rounded(shape::SMALL)
            .hover(move |style| style.bg(hover))
            .when(finished && info.kind != Kind::Torrent, |row| {
                row.cursor_pointer().on_click(move |_: &ClickEvent, _, _| platform::open_file(&open))
            })
            .child(icon(glyph, ic(if compact { 22. } else { 28. }), theme.on_surface_variant))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(sp(4.))
                    .child(div().truncate().body_medium().text_color(theme.on_surface).child(if info.name.is_empty() {
                        info.url.clone()
                    } else {
                        info.name.clone()
                    }))
                    .children(bar)
                    .child(div().truncate().body_small().text_color(status_color).child(status))
                    .children((!compact).then(|| {
                        div().truncate().body_small().text_color(theme.outline).child(info.url.clone())
                    })),
            )
            .child(actions)
    }

    /// Page `titanfox://downloads`.
    pub(super) fn render_downloads_page(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let list = manager(cx).list();
        let folder: PathBuf = self
            .settings()
            .download_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(platform::downloads_dir);
        let header = div()
            .w_full()
            .pt(px(28.))
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().headline_small().text_color(theme.on_surface).child("Téléchargements"))
            .child(div().flex_1())
            .child({
                let folder = folder.clone();
                text_button("downloads-open-folder", "Ouvrir le dossier", theme.primary).on_click(move |_: &ClickEvent, _, _| {
                    let _ = std::fs::create_dir_all(&folder);
                    platform::open_folder(&folder);
                })
            })
            .child(text_button("downloads-clear", "Effacer les terminés", theme.primary).on_click(cx.listener(
                |_, _: &ClickEvent, _, cx| {
                    manager(cx).clear_finished();
                    cx.notify();
                },
            )));
        let add = div()
            .w_full()
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(44.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded_full()
                    .bg(theme.surface_container_high)
                    .child(icon(Icon::Link, px(18.), theme.on_surface_variant))
                    .child(self.download_input.clone()),
            )
            .child(filled_button("download-add", "Télécharger", &theme).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.add_download_from_input(window, cx),
            )))
            .child(text_button("download-torrent-file", "Fichier .torrent…", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.add_torrent_file(cx),
            )));
        let classic = self.settings().download_classic;
        let mode = div()
            .w_full()
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().body_medium().text_color(theme.on_surface).child("Téléchargement classique"))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(CLASSIC_HELP)),
            )
            .child(switch("downloads-classic", classic, &theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.toggle_classic_downloads(cx),
            )));
        let mut rows = div().w_full().flex().flex_col().gap(px(2.)).pb(px(24.));
        if list.is_empty() {
            rows = rows.child(Self::empty_state(&theme, Icon::Download, "Aucun téléchargement pour l'instant."));
        }
        for info in &list {
            rows = rows.child(self.render_download_row(info, false, cx));
        }
        let (segments, concurrent) = (self.settings().download_segments, self.settings().download_concurrent);
        let folder = folder.display();
        let footer = div().w_full().pb(px(16.)).body_small().text_color(theme.on_surface_variant).child(if classic {
            format!("Dossier : {folder}. Réglages › Général › Téléchargements pour le changer.")
        } else {
            format!(
                "Dossier : {folder} · {segments} connexions par fichier · {concurrent} téléchargements à la fois. \
                 Réglages › Général › Téléchargements pour les changer."
            )
        });
        div().size_full().child(
            div().id("downloads-page").size_full().overflow_y_scroll().flex().justify_center().child(
                div().w_full().max_w(px(920.)).px(px(24.)).flex().flex_col().child(header).child(add).child(mode).child(rows).child(footer),
            ),
        )
    }

    /// Choix du dossier des téléchargements (réglages).
    pub(super) fn pick_download_dir(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.update_settings(cx, |s| s.download_dir = Some(dir.to_string_lossy().into_owned()));
                    let settings = this.settings().clone();
                    crate::configure_downloads(&settings, cx);
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(state: State, received: u64, total: Option<u64>, speed: u64) -> DownloadInfo {
        DownloadInfo {
            id: 1,
            kind: Kind::Http,
            url: "https://x.test/a.zip".into(),
            name: "a.zip".into(),
            path: PathBuf::from("a.zip"),
            total,
            received,
            speed,
            state,
            segments: Vec::new(),
            stage: None,
            peers: None,
            uploaded: None,
            created_at: 0,
            resumable: true,
        }
    }

    #[test]
    fn the_ring_follows_every_running_download() {
        let half = info(State::Running, 50, Some(100), 0);
        let empty = info(State::Queued, 0, Some(300), 0);
        let unknown = info(State::Running, 10, None, 0);
        assert_eq!(overall(&[&half]), Some(0.5));
        assert_eq!(overall(&[&half, &empty]), Some(0.125), "selon les octets");
        assert_eq!(overall(&[&half, &unknown]), Some(0.5), "seule taille connue");
        assert_eq!(overall(&[&unknown]), None);
        assert_eq!(overall(&[]), None);
    }

    #[test]
    fn status_lines_are_readable() {
        let running = status_line(&info(State::Running, 1024 * 1024, Some(10 * 1024 * 1024), 1024 * 1024));
        assert!(running.contains("1,0 Mo sur 10,0 Mo"), "{running}");
        assert!(running.contains("1,0 Mo/s") && running.contains("9 s restantes"), "{running}");
        assert!(status_line(&info(State::Paused, 0, None, 0)).starts_with("En pause"));
        assert_eq!(status_line(&info(State::Failed("404".into()), 0, None, 0)), "Échec : 404");
        let converting = DownloadInfo { stage: Some(titanfox_downloads::Stage { label: "Conversion en MP3".into(), fraction: 0.43 }), ..info(State::Running, 5, Some(5), 0) };
        assert_eq!(status_line(&converting), "Conversion en MP3 · 43 %");
        assert_eq!(progress(&converting), Some(0.43));
        assert_eq!(human_duration(3725), "1 h 02 min");
        assert_eq!(human_duration(75), "1 min 15 s");
    }
}
