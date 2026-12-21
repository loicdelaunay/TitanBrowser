//! Flèche tout à gauche de la barre d'onglets : les fenêtres de TitanFox,
//! ouvertes ou fermées, avec leurs onglets.
//!
//! Chaque fenêtre a sa session (voir `session`). Une fenêtre fermée depuis
//! plus de dix minutes n'est plus rouverte au lancement suivant : ses onglets
//! sont gardés, et se retrouvent ici. Un clic les affiche à la place de cette
//! fenêtre, dont les onglets rejoignent à leur tour la liste.

use gpui::{Anchor, AnyElement, ClickEvent, Context, Div, Stateful, Window, WindowHandle, div, img, point, prelude::*};

use super::overlay::{MenuEntry, MenuItem, OverlayKind};
use super::{Browser, Mode};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::store::{SessionTab, WindowSession};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{icon, icon_button};

/// Titre d'une fenêtre d'après ses onglets : celui de l'onglet affiché.
fn session_title(tabs: &[SessionTab]) -> String {
    let Some(tab) = tabs.iter().find(|tab| tab.active).or_else(|| tabs.first()) else {
        return "Nouvel onglet".to_owned();
    };
    if let Some(page) = InternalPage::from_url(&tab.url) {
        return page.title().to_owned();
    }
    match tab.title.trim() {
        "" => super::host_of(&tab.url).unwrap_or_else(|| tab.url.clone()),
        title => title.to_owned(),
    }
}

fn tab_count(count: usize) -> String {
    if count > 1 { format!("{count} onglets") } else { "1 onglet".to_owned() }
}

/// « à 14:32 » le jour même, sinon « le 21/12 à 14:32 ».
fn closed_label(at: i64, now: i64, zone: &jiff::tz::TimeZone) -> Option<String> {
    let at = jiff::Timestamp::from_second(at).ok()?.to_zoned_datetime(zone.clone());
    let now = jiff::Timestamp::from_second(now).ok()?.to_zoned_datetime(zone.clone());
    let time = format!("{:02}:{:02}", at.hour(), at.minute());
    Some(if at.date() == now.date() {
        format!("à {time}")
    } else {
        format!("le {:02}/{:02} à {time}", at.day(), at.month())
    })
}

fn blank(tab: &SessionTab) -> bool {
    InternalPage::from_url(&tab.url) == Some(InternalPage::NewTab)
}

/// Sessions qu'aucune fenêtre n'affiche, la plus récemment fermée d'abord.
/// Celles marquées « ouvertes » (arrêt brutal, session non rouverte au
/// lancement) y sont aussi : leurs onglets seraient introuvables autrement.
/// Rien à retrouver dans une fenêtre qui n'avait que des nouveaux onglets.
fn closed_sessions(sessions: Vec<WindowSession>, live: &[String]) -> Vec<WindowSession> {
    let mut closed: Vec<WindowSession> =
        sessions.into_iter().filter(|s| !live.contains(&s.key) && s.tabs.iter().any(|tab| !blank(tab))).collect();
    closed.sort_by_key(|s| std::cmp::Reverse((s.closed_at.unwrap_or(i64::MAX), s.position)));
    closed
}

impl Browser {
    /// Les fenêtres privées et d'applications web n'ont pas de session.
    fn has_windows_menu(&self) -> bool {
        matches!(self.mode, Mode::Main | Mode::Window)
    }

    /// La flèche, à placer au début de la barre d'onglets.
    pub(super) fn render_windows_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let theme = Theme::get(cx);
        let open = self.overlay.as_ref().is_some_and(|overlay| matches!(overlay.kind, OverlayKind::Windows));
        self.has_windows_menu().then(|| {
            icon_button("windows-menu", Icon::ExpandMore, &theme)
                .occlude()
                // Pas d'infobulle par-dessus le menu ouvert.
                .when(!open, |button| button.tooltip(crate::ui::tooltip("Fenêtres ouvertes et fermées")))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    let position = event.position();
                    this.toggle_overlay(
                        OverlayKind::Windows,
                        point(position.x - sp(18.), position.y + sp(20.)),
                        Anchor::TopLeft,
                        cx,
                    );
                }))
        })
    }

    pub(super) fn windows_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let me = window.window_handle().window_id();
        let mut entries = vec![MenuEntry::Header("Fenêtres ouvertes".into())];
        let mut live: Vec<String> = self.session_key.clone().into_iter().collect();
        let current = self.session_snapshot().0;
        entries.push(
            MenuItem::new(format!("{} · {}", session_title(&current), tab_count(self.tabs.len())), |_, _, _| {})
                .checked(true)
                .into(),
        );
        let others: Vec<WindowHandle<Browser>> =
            cx.windows().into_iter().filter(|w| w.window_id() != me).filter_map(|w| w.downcast::<Browser>()).collect();
        for other in others {
            let Ok(browser) = other.read(cx) else { continue };
            if !browser.has_windows_menu() {
                continue;
            }
            live.extend(browser.session_key.clone());
            let label = format!("{} · {}", session_title(&browser.session_snapshot().0), tab_count(browser.tabs.len()));
            entries.push(
                MenuItem::new(label, move |_, _, cx| {
                    cx.defer(move |cx| {
                        let _ = other.update(cx, |browser, window, cx| browser.reveal(Vec::new(), window, cx));
                    });
                })
                .icon(Icon::Layers)
                .into(),
            );
        }

        // Une session encore en file compte aussi (fenêtre à peine fermée).
        self.flush_writes();
        let sessions = self.store.as_ref().and_then(|store| store.window_sessions().ok()).unwrap_or_default();
        let closed = closed_sessions(sessions, &live);
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::Header("Fenêtres fermées".into()));
        if closed.is_empty() {
            entries.push(MenuItem::new("Aucune", |_, _, _| {}).enabled(false).into());
        }
        for (index, session) in closed.into_iter().enumerate() {
            entries.push(MenuEntry::Custom(self.closed_window_row(index, session, cx)));
        }
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuItem::new("Nouvelle fenêtre", |_, _, cx| crate::open_detached_window(Vec::new(), None, 1.0, cx))
                .icon(Icon::Add)
                .into(),
        );
        entries
    }

    /// Fenêtre fermée : un clic la met à la place de celle-ci, le bouton de
    /// droite l'ouvre à part.
    fn closed_window_row(&mut self, index: usize, session: WindowSession, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let hover = theme.hover(theme.on_surface);
        let active = session.tabs.iter().find(|tab| tab.active).or_else(|| session.tabs.first());
        let favicon = active.map(|tab| tab.url.clone()).and_then(|url| self.favicon_for(&url));
        let count = tab_count(session.tabs.len());
        let closed = session.closed_at.and_then(|at| closed_label(at, super::now_secs(), &jiff::tz::TimeZone::system()));
        let detail = closed.map_or_else(|| count.clone(), |closed| format!("{count} · fermée {closed}"));
        let (here, apart) = (session.key.clone(), session.key.clone());
        div()
            .id(("closed-window", index))
            .min_h(sp(48.))
            .pl(sp(12.))
            .pr(sp(6.))
            .flex()
            .items_center()
            .gap(sp(12.))
            .text_color(theme.on_surface)
            .hover(move |style| style.bg(hover))
            .tooltip(crate::ui::tooltip("Afficher ici (les onglets de cette fenêtre sont gardés dans la liste)"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_overlay(cx);
                this.save_session(true);
                let me = window.window_handle().downcast::<Browser>();
                crate::open_closed_window(here.clone(), me, cx);
            }))
            .child(match favicon {
                Some(image) => img(image).size(ic(18.)).flex_none().into_any_element(),
                None => icon(Icon::Layers, ic(18.), theme.on_surface_variant).into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().body_medium().truncate().child(session_title(&session.tabs)))
                    .child(div().body_small().text_color(theme.on_surface_variant).truncate().child(detail)),
            )
            .child(
                icon_button(("closed-window-apart", index), Icon::OpenInNew, &theme)
                    .rounded(shape::SMALL)
                    .tooltip(crate::ui::tooltip("Ouvrir dans une autre fenêtre"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_overlay(cx);
                        crate::open_closed_window(apart.clone(), None, cx);
                    })),
            )
            .into_any_element()
    }

    /// Une autre session a pris la place de cette fenêtre : elle se ferme,
    /// ses onglets sont gardés.
    pub(crate) fn close_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.record_window_close(window, cx);
        if let (Some(store), Some(key)) = (self.store.as_ref(), self.session_key.as_deref()) {
            super::session::set_session_aside(store, key);
        }
        window.remove_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(url: &str, title: &str, active: bool) -> SessionTab {
        SessionTab { url: url.into(), title: title.into(), active, hibernated: false, zoom: 1.0, keep_awake: false, group_id: None }
    }

    fn session(key: &str, open: bool, closed_at: Option<i64>, tabs: Vec<SessionTab>) -> WindowSession {
        WindowSession { key: key.into(), position: 1, open, closed_at, tabs, groups: Vec::new(), geometry: None }
    }

    #[test]
    fn every_window_without_a_screen_is_listed() {
        let tabs = || vec![tab("https://a.test/", "A", true)];
        let list = closed_sessions(
            vec![
                session("ouverte", true, None, tabs()),
                session("ancienne", false, Some(100), tabs()),
                session("récente", false, Some(900), tabs()),
                session("vide", false, Some(950), Vec::new()),
                session("accueil", false, Some(960), vec![tab("titanfox://newtab", "", true)]),
                // Marquée ouverte, mais aucune fenêtre ne l'affiche.
                session("perdue", true, None, tabs()),
            ],
            &["ouverte".to_owned()],
        );
        assert_eq!(list.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["perdue", "récente", "ancienne"]);
    }

    #[test]
    fn titles_and_dates_are_readable() {
        assert_eq!(session_title(&[tab("https://a.test/", "A", false), tab("https://b.test/", "B", true)]), "B");
        assert_eq!(session_title(&[tab("https://a.test/x", " ", true)]), "a.test");
        assert_eq!(session_title(&[]), "Nouvel onglet");
        assert_eq!(session_title(&[tab("titanfox://settings", "", true)]), "Réglages");
        assert_eq!((tab_count(1), tab_count(3)), ("1 onglet".to_owned(), "3 onglets".to_owned()));
        let utc = jiff::tz::TimeZone::UTC;
        assert_eq!(closed_label(3_600, 7_200, &utc).unwrap(), "à 01:00");
        assert_eq!(closed_label(3_600, 90_000, &utc).unwrap(), "le 01/01 à 01:00");
    }
}
