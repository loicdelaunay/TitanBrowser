//! Autocomplétion de la barre d'adresse : liste de suggestions sous la barre
//! et complétion de l'adresse pendant la frappe.
//!
//! L'historique et les marque-pages sont cherchés hors du fil d'interface
//! (`db`, fil de recherche) : chaque frappe affiche aussitôt les résultats
//! précédents qui correspondent encore, puis ceux de la base à leur arrivée.
//! Une réponse dépassée par une frappe plus récente est ignorée.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, Entity, Pixels, Task, Window, anchored, deferred, div, img, point, prelude::*,
    px,
};

use super::db::Matches;
use super::{Browser, Mode};
use crate::assets::Icon;
use crate::suggest::{self, Kind, Sources, Suggestion};
use crate::text_input::TextInput;
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::icon;

/// Attente avant de demander des suggestions au moteur de recherche.
const REMOTE_DELAY: Duration = Duration::from_millis(150);

/// Barre d'adresse étroite (barre unique) : les adresses proposées restent lisibles.
const SUGGESTIONS_MIN_WIDTH: f32 = 440.;

#[derive(Default)]
pub(super) struct SuggestState {
    pub open: bool,
    pub rows: Vec<Suggestion>,
    pub selected: Option<usize>,
    /// Texte tapé par l'utilisateur, sans la complétion.
    pub typed: String,
    /// Complétion affichée : suite sélectionnée et adresse complète.
    pub completion: Option<(String, String)>,
    /// La dernière frappe a ajouté du texte en fin de saisie : la
    /// complétion est permise (effacer ne doit pas la faire revenir).
    pub appended: bool,
    /// Historique et marque-pages correspondant à la saisie.
    pub matches: Matches,
    /// Recherche en cours dans la base.
    pub local_task: Option<Task<()>>,
    pub remote: Vec<String>,
    pub remote_task: Option<Task<()>>,
    /// Place de la barre d'adresse, mesurée à chaque image.
    pub bar_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// La saisie vient du champ de recherche de la page d'accueil.
    pub home: bool,
    /// Place de ce champ, mesurée à chaque image.
    pub home_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Browser {
    /// Champ où l'utilisateur tape : barre d'adresse, ou recherche de l'accueil.
    fn suggest_input(&self) -> &Entity<TextInput> {
        if self.suggest.home { &self.new_tab_search } else { &self.address }
    }

    /// L'utilisateur a modifié le texte de la barre d'adresse.
    pub(super) fn on_address_typed(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let previous = std::mem::take(&mut self.suggest.typed);
        if previous.is_empty() {
            self.refresh_web_apps();
        }
        self.suggest.appended = text.len() > previous.len() && text.starts_with(previous.as_str());
        self.suggest.typed = text.clone();
        self.suggest.selected = None;
        self.suggest.completion = None;
        // Tout de suite : les résultats précédents qui correspondent encore.
        self.suggest.matches = self.suggest.matches.still_matching(&text);
        self.offer_inline_completion(cx);
        self.suggest.remote.clear();
        self.rebuild_suggestions(cx);
        self.search_local(window, cx);
        self.schedule_remote_suggestions(window, cx);
    }

    /// Complète l'adresse pendant la frappe d'après l'historique trouvé, si
    /// la dernière frappe a ajouté du texte en fin de saisie et que le champ
    /// affiche encore cette saisie (avec la complétion déjà proposée).
    fn offer_inline_completion(&mut self, cx: &mut Context<Self>) {
        if !self.settings().inline_autocomplete || !self.suggest.appended {
            return;
        }
        let typed = self.suggest.typed.clone();
        let shown = match &self.suggest.completion {
            Some((suffix, _)) => format!("{typed}{suffix}"),
            None => typed.clone(),
        };
        let input = self.suggest_input().read(cx);
        if !input.cursor_at_end() || input.text() != shown {
            return;
        }
        let Some((suffix, url)) = suggest::inline_completion(&typed, &self.suggest.matches.history) else { return };
        if self.suggest.completion.as_ref().is_some_and(|(current, _)| *current == suffix) {
            return;
        }
        self.suggest_input().clone().update(cx, |input, cx| input.set_text_with_completion(&typed, &suffix, cx));
        self.suggest.completion = Some((suffix, url));
    }

    /// Cherche la saisie dans l'historique et les marque-pages, sur le fil
    /// de recherche de la base.
    fn search_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.suggest.typed.trim().to_owned();
        if text.is_empty() {
            self.suggest.local_task = None;
            return;
        }
        let Some((generation, receiver)) = self.db.search(text.clone()) else {
            // Fil de recherche indisponible : sur la connexion du fil d'interface.
            if let Some(store) = &self.store {
                self.suggest.matches = Matches::find(store, &text);
                self.offer_inline_completion(cx);
                self.rebuild_suggestions(cx);
            }
            return;
        };
        self.suggest.local_task = Some(cx.spawn_in(window, async move |this, cx| {
            // Abandonnée pour une frappe plus récente : rien à afficher.
            let Ok(matches) = receiver.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.db.latest_search() != generation || this.suggest.typed.trim() != text {
                    return;
                }
                this.suggest.matches = matches;
                // Une ligne déjà choisie aux flèches : la liste ne bouge pas
                // sous elle (Entrée ouvrirait une autre ligne que celle affichée).
                if this.suggest.selected.is_some() {
                    return;
                }
                this.offer_inline_completion(cx);
                this.rebuild_suggestions(cx);
            });
        }));
    }

    fn rebuild_suggestions(&mut self, cx: &mut Context<Self>) {
        let typed = self.suggest.typed.clone();
        let matches = std::mem::take(&mut self.suggest.matches);
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| *index != self.active && tab.is_web())
            .map(|(_, tab)| (tab.id, tab.display_title(), tab.url.clone()))
            .collect();
        let apps: Vec<_> = self.web_apps.iter().map(|app| (app.id, app.name.clone(), app.start_url.clone())).collect();
        let completed = self.suggest.completion.as_ref().map(|(suffix, url)| (format!("{typed}{suffix}"), url.clone()));
        self.suggest.rows = suggest::build(
            &typed,
            completed.as_ref().map(|(fill, url)| (fill.as_str(), url.as_str())),
            &self.settings().engines(),
            Sources {
                apps: &apps,
                history: &matches.history,
                bookmarks: &matches.bookmarks,
                tabs: &tabs,
                remote: &self.suggest.remote,
            },
        );
        self.suggest.matches = matches;
        self.suggest.open = !self.suggest.rows.is_empty() && !matches!(self.mode, Mode::App(_));
        if !self.suggest.open {
            self.suggest_rect.set(None);
            self.sync_occlusion();
        }
        cx.notify();
    }

    /// Demande des suggestions au moteur de recherche, après une courte
    /// pause dans la frappe.
    fn schedule_remote_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.suggest.typed.trim().to_owned();
        let engines = self.settings().engines();
        let search = engines.pick(&typed);
        let query = search.text.to_owned();
        let looks_like_url = !search.by_keyword && !query.contains(' ') && query.contains(['.', '/', ':']);
        // Les moteurs ajoutés n'ont pas de suggestions.
        let prefix = search.engine.suggest.filter(|_| self.settings().search_suggestions && !query.is_empty() && !looks_like_url);
        let Some(prefix) = prefix else {
            self.suggest.remote_task = None;
            return;
        };
        let executor = cx.background_executor().clone();
        self.suggest.remote_task = Some(cx.spawn_in(window, async move |this, cx| {
            executor.timer(REMOTE_DELAY).await;
            let result = executor.spawn(async move { suggest::fetch_remote(prefix, &query) }).await;
            let _ = this.update(cx, |this, cx| {
                // Réponse périmée : l'utilisateur a continué à taper.
                if this.suggest.typed.trim() != typed || !this.suggest.open {
                    return;
                }
                match result {
                    Ok(remote) => {
                        this.suggest.remote = remote;
                        this.rebuild_suggestions(cx);
                    },
                    Err(error) => log::debug!("suggestions : {error:#}"),
                }
            });
        }));
    }

    pub(super) fn close_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggest.open = false;
        self.suggest.selected = None;
        self.suggest.remote_task = None;
        self.suggest.local_task = None;
        self.suggest.matches = Matches::default();
        self.suggest.typed.clear();
        self.suggest.completion = None;
        self.suggest_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// Flèches haut et bas : la ligne choisie s'affiche dans la barre.
    pub(super) fn move_suggestion(&mut self, down: bool, cx: &mut Context<Self>) {
        if !self.suggest.open || self.suggest.rows.is_empty() {
            return;
        }
        let count = self.suggest.rows.len();
        self.suggest.selected = match (self.suggest.selected, down) {
            (None, true) => Some(0),
            (None, false) => Some(count - 1),
            (Some(i), true) if i + 1 < count => Some(i + 1),
            (Some(_), true) => None,
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        let text = match self.suggest.selected {
            Some(i) => self.suggest.rows[i].fill.clone(),
            None => self.suggest.typed.clone(),
        };
        self.suggest_input().clone().update(cx, |input, cx| input.set_text(text, cx));
        cx.notify();
    }

    /// Entrée dans la barre d'adresse.
    pub(super) fn submit_address(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.suggest.selected.and_then(|i| self.suggest.rows.get(i).cloned());
        let completed = self.suggest.completion.clone().filter(|(suffix, _)| text == format!("{}{suffix}", self.suggest.typed));
        self.close_suggestions(cx);
        match (chosen, completed) {
            (Some(row), _) => self.open_suggestion(row, window, cx),
            (None, Some((_, url))) => self.navigate_input(&url, window, cx),
            (None, None) => self.navigate_input(&text, window, cx),
        }
    }

    fn open_suggestion(&mut self, row: Suggestion, window: &mut Window, cx: &mut Context<Self>) {
        self.close_suggestions(cx);
        match row.kind {
            Kind::Tab(id) => self.activate_id(id, window, cx),
            Kind::App(id) => {
                // La page affichée ne change pas : son adresse revient.
                if self.suggest.home {
                    self.new_tab_search.update(cx, |input, cx| input.set_text("", cx));
                } else {
                    let url = crate::omnibox::display_url(&self.tabs[self.active].url).to_owned();
                    self.address.update(cx, |input, cx| input.set_text(url, cx));
                    self.focus_content(window, cx);
                }
                super::web_apps::open(id, cx);
            },
            _ => self.navigate_input(&row.url, window, cx),
        }
    }

    pub(super) fn render_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.suggest.open || self.suggest.rows.is_empty() {
            return None;
        }
        let bounds = if self.suggest.home { self.suggest.home_bounds.get()? } else { self.suggest.bar_bounds.get()? };
        let theme = Theme::get(cx);
        let engine = self.settings().engines().pick(&self.suggest.typed).engine.name.clone();
        let mut list = div().w(bounds.size.width.max(sp(SUGGESTIONS_MIN_WIDTH))).py(sp(6.)).flex().flex_col();
        let rows = self.suggest.rows.clone();
        for (index, row) in rows.into_iter().enumerate() {
            let selected = self.suggest.selected == Some(index);
            let favicon = matches!(row.kind, Kind::History | Kind::Bookmark).then(|| self.favicon_for(&row.url)).flatten();
            let glyph = match row.kind {
                Kind::Url => Icon::Public,
                Kind::Search => Icon::Search,
                Kind::History => Icon::History,
                Kind::Bookmark => Icon::StarFill,
                Kind::Tab(_) => Icon::Tab,
                Kind::App(_) => Icon::Web,
            };
            let detail: Option<String> = match row.kind {
                Kind::Search => Some(format!("Rechercher avec {engine}")),
                Kind::Tab(_) => Some("Basculer vers cet onglet".into()),
                Kind::App(_) => Some("Ouvrir dans sa fenêtre".into()),
                Kind::Url => None,
                Kind::History | Kind::Bookmark => (row.title != row.url).then(|| row.url.clone()),
            };
            let hover = theme.hover(theme.on_surface);
            let lead = match favicon {
                _ if let Kind::App(id) = row.kind => self.web_app_icon(id, &theme),
                Some(image) => img(image).size(ic(16.)).into_any_element(),
                None => icon(glyph, ic(18.), if row.kind == Kind::Bookmark { theme.primary } else { theme.on_surface_variant })
                    .into_any_element(),
            };
            let row_clone = row.clone();
            let mut element = div()
                .id(("suggestion", index))
                .h(sp(36.))
                .px(sp(16.))
                .flex()
                .items_center()
                .gap(sp(12.))
                .body_medium()
                .hover(move |s| s.bg(hover))
                // Au clic (bouton enfoncé) : la barre d'adresse garde le focus
                // jusque-là, sinon la liste se fermerait avant le clic.
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_suggestion(row_clone.clone(), window, cx);
                    }),
                )
                .child(div().w(ic(18.)).flex().justify_center().child(lead))
                .child(div().min_w_0().truncate().text_color(theme.on_surface).child(row.title.clone()))
                .children(detail.map(|d| {
                    div().flex_1().min_w_0().truncate().body_small().text_color(theme.on_surface_variant).child(format!("— {d}"))
                }))
                .children(matches!(row.kind, Kind::App(_)).then(|| super::web_apps::badge(&theme)));
            if selected {
                element = element.bg(theme.secondary_container);
            }
            list = list.child(element);
        }
        let panel = self.floating(list, self.suggest_rect.clone(), window, cx).rounded(px(16.));
        Some(
            deferred(anchored().position(point(bounds.left(), bounds.bottom() + sp(4.))).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }
}
