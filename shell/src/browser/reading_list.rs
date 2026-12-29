//! Liste de lecture : « Lire plus tard » (onglet, page, lien, menu ⋮) et sa
//! page, `titanfox://reading-list`.

use std::rc::Rc;

use gpui::{ClickEvent, Context, Div, MouseButton, SharedString, div, img, prelude::*, px};

use super::overlay::{Handler, MenuEntry, MenuItem};
use super::pages::{day_label, local_date_time};
use super::{Browser, TabContent, host_of, is_web_url, now};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::store::ReadingItem;
use crate::theme::{Theme, Typography};
use crate::ui::{icon, icon_button, text_button, tooltip};

/// « aujourd'hui », « le 12 mars »…
fn day(timestamp: i64) -> String {
    let today = jiff::ZonedDateTime::now().date();
    let day = local_date_time(timestamp).map(|(date, _)| day_label(date, today).to_lowercase()).unwrap_or_default();
    if day.starts_with(|c: char| c.is_ascii_digit()) { format!("le {day}") } else { day }
}

impl Browser {
    /// Garde des pages (adresse, titre) pour plus tard ; seules celles du Web.
    /// Toujours à la demande de l'utilisateur, y compris en navigation privée.
    pub(super) fn read_later(&mut self, pages: &[(String, String)], cx: &mut Context<Self>) {
        let kept: Vec<_> = pages.iter().filter(|(url, _)| is_web_url(url)).collect();
        self.with_store(|store| kept.iter().try_for_each(|(url, title)| store.add_to_reading_list(url, title, now())));
        let message: SharedString = match kept.as_slice() {
            [] => "Cette page ne peut pas être gardée dans la liste de lecture.".into(),
            [_] => "Ajoutée à la liste de lecture.".into(),
            several => format!("{} pages ajoutées à la liste de lecture.", several.len()).into(),
        };
        let open: Handler = Rc::new(|this, window, cx| this.show_page(InternalPage::ReadingList, window, cx));
        self.show_toast(message, (!kept.is_empty()).then_some(("Ouvrir", open)), cx);
        self.refresh_reading_lists(cx);
    }

    pub(super) fn read_active_page_later(&mut self, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        self.read_later(&[(tab.url.clone(), tab.title.clone())], cx);
    }

    /// Onglets `ids`, depuis leur menu.
    fn read_tabs_later(&mut self, ids: &[titanfox_ipc::TabId], cx: &mut Context<Self>) {
        let pages: Vec<_> =
            ids.iter().filter_map(|id| self.index_of(*id)).map(|index| (self.tabs[index].url.clone(), self.tabs[index].title.clone())).collect();
        self.read_later(&pages, cx);
    }

    pub(super) fn read_tabs_later_item(&self, ids: Vec<titanfox_ipc::TabId>) -> Option<MenuEntry> {
        let web = ids.iter().filter_map(|id| self.index_of(*id)).filter(|index| is_web_url(&self.tabs[*index].url)).count();
        let label = match (web, ids.len()) {
            (0, _) => return None,
            (_, 1) => "Lire plus tard".to_owned(),
            (web, _) => format!("Lire les {web} onglets plus tard"),
        };
        Some(MenuItem::new(label, move |this, _, cx| this.read_tabs_later(&ids, cx)).icon(Icon::Later).into())
    }

    /// La liste a changé : les pages qui la montrent, dans toutes les fenêtres.
    fn refresh_reading_lists(&mut self, cx: &mut Context<Self>) {
        self.refresh_page_data(cx);
        cx.notify();
        for other in cx.windows().into_iter().filter_map(|window| window.downcast::<Browser>()) {
            // Celle-ci, en cours de mise à jour, n'est pas disponible : ignorée.
            let _ = other.update(cx, |browser, _, cx| {
                if browser.tabs.get(browser.active).is_some_and(|tab| tab.content == TabContent::Page(InternalPage::ReadingList)) {
                    browser.refresh_page_data(cx);
                    cx.notify();
                }
            });
        }
    }

    fn change_reading_list(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&crate::store::Store) -> anyhow::Result<()>) {
        self.with_store(change);
        self.refresh_reading_lists(cx);
    }

    fn reading_row(&mut self, item: &ReadingItem, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, read) = (item.id, item.read_at.is_some());
        let lead = div().flex_none().child(match self.favicon_for(&item.url) {
            Some(image) => img(image).size(px(18.)).into_any_element(),
            None => icon(Icon::Public, px(18.), theme.on_surface_variant).into_any_element(),
        });
        let site = host_of(&item.url).unwrap_or_else(|| item.url.clone());
        let detail = match item.read_at {
            Some(read_at) => format!("{site} · lue {}", day(read_at)),
            None => format!("{site} · ajoutée {}", day(item.added)),
        };
        let title = if item.title.trim().is_empty() { item.url.clone() } else { item.title.clone() };
        let (url, background) = (item.url.clone(), item.url.clone());
        Self::page_row(theme, ("reading", id as u64), lead, title, detail)
            .when(read, |row| row.opacity(0.7))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.change_reading_list(cx, |store| store.set_read(id, true, now()));
                if event.modifiers().secondary(cx) {
                    this.open_url_in_background_tab(url.clone(), cx);
                } else {
                    this.open_url_in_new_tab(url.clone(), window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    this.change_reading_list(cx, |store| store.set_read(id, true, now()));
                    this.open_url_in_background_tab(background.clone(), cx);
                }),
            )
            .child(
                icon_button(("reading-state", id as u64), if read { Icon::Reset } else { Icon::Check }, theme)
                    .tooltip(tooltip(if read { "Remettre à lire" } else { "Marquer comme lue" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.change_reading_list(cx, |store| store.set_read(id, !read, now()));
                    })),
            )
            .child(icon_button(("reading-delete", id as u64), Icon::Delete, theme).tooltip(tooltip("Retirer de la liste")).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.change_reading_list(cx, |store| store.remove_from_reading_list(id));
                },
            )))
    }

    pub(super) fn render_reading_list(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let items = self.page_data.reading_list.clone();
        let unread = items.iter().filter(|item| item.read_at.is_none()).count();
        let heading = |text: String| div().pt(px(20.)).pb(px(8.)).px(px(12.)).title_small().text_color(theme.primary).child(text);
        let mut list = div().w_full().flex().flex_col().gap(px(2.)).pb(px(24.));
        for (index, item) in items.iter().enumerate() {
            if index == 0 && unread > 0 {
                list = list.child(heading(format!("À lire ({unread})")));
            }
            if index == unread {
                list = list.child(heading(format!("Lues ({})", items.len() - unread)));
            }
            list = list.child(self.reading_row(item, &theme, cx));
        }
        if items.is_empty() {
            let searching = !self.page_search.read(cx).text().is_empty();
            list = list.child(Self::empty_state(
                &theme,
                Icon::Later,
                if searching { "Aucun résultat" } else { "Rien à lire pour l'instant : « Lire plus tard » est au clic droit d'une page, d'un lien ou d'un onglet" },
            ));
        }
        let clear = (unread < items.len()).then(|| {
            text_button("reading-clear", "Retirer les pages lues", theme.primary)
                .on_click(cx.listener(|this, _, _, cx| this.change_reading_list(cx, |store| store.clear_read_pages())))
        });
        Self::list_page("reading-scroll", self.list_header(&theme, "Liste de lecture", clear), list)
    }
}
