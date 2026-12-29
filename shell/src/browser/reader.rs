//! Mode lecture (F9) : l'article de la page, affiché par-dessus elle sans la
//! recharger. L'extraction et la vue sont des scripts communs aux moteurs
//! (`titanfox_pages::reader`) ; ici : quand proposer la lecture, l'ouvrir et la
//! quitter, et garder ses réglages.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{ClickEvent, Context, Window, div, prelude::*, px};
use titanfox_ipc::{LoadState, ShellMsg, Shortcut, TabId};
use titanfox_pages::reader::{self as pages, EnterOptions, PageCheck, ReaderMessage};

use super::overlay::{MenuEntry, MenuItem};
use super::settings_page::{Block, Row};
use super::tools::Pending;
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::settings::{ReaderLook, ReaderTheme};
use crate::theme::{Theme, Typography};
use crate::ui::{icon_button, segmented, text_button};

/// Question posée à la page, avec la page (voir [`TabReader::page`]) à
/// laquelle la réponse s'applique.
#[derive(Clone, Debug)]
pub(super) enum Query {
    Check { tab: TabId, serial: u64 },
    Enter { tab: TabId, serial: u64 },
    /// Réponse sans intérêt.
    Ignore,
}

/// Mode lecture d'un onglet.
#[derive(Default)]
struct TabReader {
    /// Adresse de la page, sans ancre ni paramètres de suivi.
    page: String,
    /// Change à chaque page : une réponse pour la précédente est ignorée.
    serial: u64,
    readerable: bool,
    open: bool,
    /// Jeton remis à la vue, que la page ne connaît pas.
    token: String,
}

#[derive(Default)]
pub(super) struct ReaderState {
    tabs: HashMap<TabId, TabReader>,
    next_serial: u64,
}

/// Contrôles d'une page pendant son chargement (certaines se remplissent
/// ensuite), puis une fois chargée ; ils s'arrêtent dès qu'un article est vu.
const WHILE_LOADING: [u64; 3] = [700, 2000, 4500];
const ONCE_LOADED: [u64; 3] = [0, 1500, 4000];
/// Navigation à l'intérieur d'une page (sites sans rechargement).
const SAME_DOCUMENT: [u64; 2] = [800, 2500];

/// Ce qui distingue deux pages : une ancre ou un paramètre de suivi retiré
/// après coup ne changent pas l'article.
fn page_key(url: &str) -> String {
    let url = titanfox_pages::scripts::strip_tracking_params(url).unwrap_or_else(|| url.to_owned());
    url.split('#').next().unwrap_or_default().to_owned()
}

impl Browser {
    /// Nouvelle page dans l'onglet : la lecture repart de zéro. Le jeton reste :
    /// une navigation annulée (téléchargement) laisse la vue affichée.
    fn reset_reader(&mut self, id: TabId, page: String) -> u64 {
        self.reader.next_serial += 1;
        let serial = self.reader.next_serial;
        let tab = self.reader.tabs.entry(id).or_default();
        *tab = TabReader { page, serial, token: std::mem::take(&mut tab.token), ..TabReader::default() };
        serial
    }

    pub(super) fn reader_on_load_state(&mut self, id: TabId, state: LoadState, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let page = page_key(&self.tabs[index].url);
        if state != LoadState::Started {
            self.aloud_on_load(id);
        }
        match state {
            LoadState::Started => {
                let known: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
                self.reader.tabs.retain(|id, _| known.contains(id));
                self.reset_reader(id, page);
            },
            LoadState::HeadParsed => {
                let serial = self.reset_reader(id, page);
                self.check_reader(id, serial, &WHILE_LOADING, cx);
            },
            LoadState::Complete => {
                let serial = match self.reader.tabs.get(&id) {
                    Some(tab) if tab.page == page => tab.serial,
                    _ => self.reset_reader(id, page),
                };
                self.check_reader(id, serial, &ONCE_LOADED, cx);
            },
        }
    }

    /// Adresse changée : sans rechargement, la vue ouverte montrerait l'article
    /// de la page précédente.
    pub(super) fn reader_on_url(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let page = page_key(&self.tabs[index].url);
        let Some(tab) = self.reader.tabs.get(&id).filter(|tab| tab.page != page) else { return };
        if tab.open {
            self.exit_reader(id);
        }
        let serial = self.reset_reader(id, page);
        self.check_reader(id, serial, &SAME_DOCUMENT, cx);
        self.aloud_on_new_page(id, cx);
    }

    /// Demande à la page, après chacun des `delays` (en ms), si c'est un article.
    fn check_reader(&mut self, id: TabId, serial: u64, delays: &'static [u64], cx: &mut Context<Self>) {
        if self.index_of(id).is_none_or(|index| !pages::may_be_article(&self.tabs[index].url)) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut waited = 0;
            for &delay in delays {
                cx.background_executor().timer(Duration::from_millis(delay - waited)).await;
                waited = delay;
                let wanted = this.update(cx, |this, _| {
                    let current = this.reader.tabs.get(&id).is_some_and(|tab| tab.serial == serial && !tab.readerable);
                    let loaded = this.index_of(id).is_some_and(|index| this.tabs[index].in_engine);
                    if current && loaded {
                        this.request(Pending::Reader(Query::Check { tab: id, serial }), |request| ShellMsg::EvalJs {
                            id,
                            request,
                            script: pages::check_script(),
                        });
                    }
                    current
                });
                if !matches!(wanted, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn on_reader_result(&mut self, query: Query, result: Result<String, String>, cx: &mut Context<Self>) {
        let (Query::Check { tab: id, serial } | Query::Enter { tab: id, serial }) = query else { return };
        let answer = result.unwrap_or_default();
        let Some(tab) = self.reader.tabs.get_mut(&id).filter(|tab| tab.serial == serial) else {
            // La page a changé sous la vue sans être rechargée.
            if matches!(query, Query::Enter { .. }) && self.index_of(id).is_some() {
                self.exit_reader(id);
            }
            return;
        };
        match query {
            Query::Check { .. } => {
                let Some(page) = pages::parse_result::<PageCheck>(&answer) else { return };
                let first = page.readerable && !tab.readerable;
                tab.readerable |= page.readerable;
                tab.open = page.open;
                if first && !page.open && !page.left && self.always_reads(id) {
                    self.enter_reader(id, false);
                }
            },
            Query::Enter { .. } => {
                tab.open = pages::parse_result::<bool>(&answer) == Some(true);
                self.refresh_find_in(id, cx);
            },
            Query::Ignore => {},
        }
        cx.notify();
    }

    /// Recherche ouverte : refaite dans ce qui est maintenant affiché.
    fn refresh_find_in(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|find| find.tab == id) {
            self.refresh_find(cx);
        }
    }

    /// Le site de l'onglet s'ouvre-t-il toujours en mode lecture ?
    fn always_reads(&self, id: TabId) -> bool {
        self.index_of(id)
            .and_then(|index| host_of(&self.tabs[index].url))
            .is_some_and(|host| self.settings().reader.sites.contains(&host))
    }

    fn eval_reader(&mut self, id: TabId, script: String) {
        self.request(Pending::Reader(Query::Ignore), |request| ShellMsg::EvalJs { id, request, script });
    }

    fn exit_reader(&mut self, id: TabId) {
        // Sans attendre la vue : Servo n'a pas de canal pour ses messages.
        if let Some(tab) = self.reader.tabs.get_mut(&id) {
            tab.open = false;
        }
        self.eval_reader(id, pages::exit_script());
    }

    /// `manual` : demandé par l'utilisateur, un échec lui est signalé.
    fn enter_reader(&mut self, id: TabId, manual: bool) {
        let Some(index) = self.index_of(id).filter(|index| self.tabs[*index].in_engine) else { return };
        let url = self.tabs[index].url.clone();
        if !self.reader.tabs.contains_key(&id) {
            self.reset_reader(id, page_key(&url));
        }
        // Navigation privée : aucun site n'est retenu.
        let always = host_of(&url).filter(|_| !self.is_private()).map(|_| self.always_reads(id));
        let site = host_of(&url).unwrap_or_else(|| "cette page".to_owned());
        let token = crate::engine::random_token();
        let script = pages::enter_script(&EnterOptions { token: &token, site: &site, always, manual, look: self.settings().reader.look });
        let Some(tab) = self.reader.tabs.get_mut(&id) else { return };
        tab.token = token;
        let serial = tab.serial;
        self.request(Pending::Reader(Query::Enter { tab: id, serial }), |request| ShellMsg::EvalJs { id, request, script });
    }

    /// F9, bouton de la barre d'adresse, menu.
    pub(super) fn toggle_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web() && tab.in_engine) else { return };
        let id = tab.id;
        if self.reader.tabs.get(&id).is_some_and(|tab| tab.open) {
            self.exit_reader(id);
        } else {
            self.enter_reader(id, true);
            // Échap et le défilement au clavier vont à l'article.
            self.focus_content(window, cx);
        }
        cx.notify();
    }

    /// Message de la vue de lecture de l'onglet `id`.
    pub(super) fn on_reader_message(&mut self, id: TabId, body: &str, cx: &mut Context<Self>) {
        // Même canal pour la lecture à voix haute, avec son propre jeton.
        if self.on_aloud_message(id, body, cx) {
            return;
        }
        let Some(tab) = self.reader.tabs.get_mut(&id) else { return };
        match pages::parse_message(body, &tab.token) {
            Some(ReaderMessage::Look(look)) => self.set_reader_look(look, cx),
            Some(ReaderMessage::Always(always)) => {
                let Some(host) = self.index_of(id).and_then(|index| host_of(&self.tabs[index].url)) else { return };
                if !self.is_private() {
                    self.set_always_read(host, always, cx);
                }
            },
            Some(ReaderMessage::Closed(_)) => {
                tab.open = false;
                self.refresh_find_in(id, cx);
            },
            // L'impression vise l'onglet affiché.
            Some(ReaderMessage::Print(_)) if self.index_of(id) == Some(self.active) => self.print(cx),
            Some(ReaderMessage::Speak(_)) => self.start_aloud(id, cx),
            Some(ReaderMessage::Print(_)) | None => {},
        }
    }

    fn set_reader_look(&mut self, look: ReaderLook, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.reader.look = look.clamped());
        self.refresh_readers();
    }

    fn set_always_read(&mut self, host: String, always: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.reader.sites.retain(|site| *site != host);
            if always {
                s.reader.sites.push(host);
            }
        });
        self.refresh_readers();
    }

    /// Les vues ouvertes de cette fenêtre reprennent les réglages.
    pub(super) fn refresh_readers(&mut self) {
        let open: Vec<TabId> = self.reader.tabs.iter().filter(|(_, tab)| tab.open).map(|(id, _)| *id).collect();
        for id in open {
            if self.index_of(id).is_some_and(|index| self.tabs[index].in_engine) {
                let script = pages::look_script(self.settings().reader.look, Some(self.always_reads(id)));
                self.eval_reader(id, script);
            }
        }
    }

    /// Bouton de la barre d'adresse : absent hors d'un article, sinon vrai si
    /// la vue est ouverte.
    pub(super) fn reader_button(&self) -> Option<bool> {
        let tab = self.tabs.get(self.active).filter(|tab| tab.is_web() && tab.in_engine && tab.crashed.is_none())?;
        let reader = self.reader.tabs.get(&tab.id)?;
        (reader.readerable || reader.open).then_some(reader.open)
    }

    pub(super) fn reader_menu_item(&self) -> Option<MenuEntry> {
        let open = self.reader_button()?;
        let label = if open { "Quitter le mode lecture" } else { "Mode lecture" };
        Some(MenuItem::new(label, |this, window, cx| this.toggle_reader(window, cx)).icon(Icon::MenuBook).keys(self.key_label(Shortcut::ReaderMode)).into())
    }

    // --- Réglages ----------------------------------------------------------

    pub(super) fn reader_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let reader = self.settings().reader.clone();
        let look = reader.look;
        let themes = segmented(
            "reader-theme",
            &[
                (ReaderTheme::Auto, "Comme TitanFox"),
                (ReaderTheme::Light, "Clair"),
                (ReaderTheme::Sepia, "Sépia"),
                (ReaderTheme::Dark, "Sombre"),
            ],
            look.theme,
            theme,
            Self::setter(cx, move |this, theme, _, cx| this.set_reader_look(ReaderLook { theme, ..look }, cx)),
        );
        let fonts = segmented(
            "reader-serif",
            &[(true, "Avec empattements"), (false, "Sans empattements")],
            look.serif,
            theme,
            Self::setter(cx, move |this, serif, _, cx| this.set_reader_look(ReaderLook { serif, ..look }, cx)),
        );
        let sizes = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon_button("reader-smaller", Icon::Minimize, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_reader_look(ReaderLook { font_size: look.font_size.saturating_sub(1), ..look }, cx)
            })))
            .child(div().w(px(32.)).text_center().body_medium().child(look.font_size.to_string()))
            .child(icon_button("reader-larger", Icon::Add, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_reader_look(ReaderLook { font_size: look.font_size.saturating_add(1), ..look }, cx)
            })));
        let mut sites = div().flex().flex_col().gap(px(4.));
        for (index, site) in reader.sites.iter().enumerate() {
            let host = site.clone();
            sites = sites.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().body_medium().child(site.clone()))
                    .child(text_button(("reader-site", index), "Retirer", theme.error).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_always_read(host.clone(), false, cx),
                    ))),
            );
        }
        Block {
            id: "reader",
            title: "Mode lecture",
            rows: vec![
                Row::new(
                    "Thème de lecture",
                    "Un article s'affiche sans distraction avec le livre de la barre d'adresse, présent quand la page s'y prête, ou son raccourci.",
                )
                .keywords("mode lecture reader article sepia sombre clair f9")
                .wide(themes),
                Row::new("Police", "La largeur du texte et l'interligne se règlent dans la vue de lecture.")
                    .keywords("mode lecture serif empattement")
                    .wide(fonts),
                Row::new("Taille du texte", "En pixels, avant le zoom de la page.").keywords("mode lecture agrandir").control(sizes),
            ],
            advanced: vec![
                Row::new(
                    "Sites toujours ouverts en mode lecture",
                    if reader.sites.is_empty() { "Aucun. Se choisit dans la vue de lecture, bouton « Thème et texte »." } else { "Leurs articles s'ouvrent directement en lecture." },
                )
                .keywords("site automatique toujours")
                .wide(sites),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::page_key;

    #[test]
    fn anchors_and_tracking_do_not_change_the_page() {
        let key = page_key("https://exemple.fr/article?id=3");
        assert_eq!(page_key("https://exemple.fr/article?id=3#partie-2"), key);
        assert_eq!(page_key("https://exemple.fr/article?id=3&utm_source=lettre#haut"), key);
        assert_ne!(page_key("https://exemple.fr/article?id=4"), key);
    }
}
