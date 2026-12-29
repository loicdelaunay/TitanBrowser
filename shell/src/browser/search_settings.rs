//! Réglages › Recherche : moteur par défaut, moteurs ajoutés et mots-clés.

use gpui::{AnyElement, ClickEvent, Context, Div, Entity, Subscription, Window, div, prelude::*, px};

use super::Browser;
use super::settings_page::{Block, Row};
use crate::assets::Icon;
use crate::search_engines::{Engine, EngineId};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape, sp};
use crate::ui::{chip, filled_button, icon_button, switch, text_button, tooltip};

/// Moteur en cours d'ajout ou de modification.
pub(super) struct EngineForm {
    /// `None` : nouveau moteur.
    id: Option<EngineId>,
    name: Entity<TextInput>,
    url: Entity<TextInput>,
    keyword: Entity<TextInput>,
    error: Option<&'static str>,
    _subscriptions: [Subscription; 3],
}

impl Browser {
    /// Ouvre le formulaire, vide (`None`) ou rempli avec `engine`.
    pub(super) fn edit_engine(&mut self, engine: Option<Engine>, window: &mut Window, cx: &mut Context<Self>) {
        let mut input = |placeholder: &'static str, text: &str| {
            let text = text.to_owned();
            let input = cx.new(|cx| {
                let mut input = TextInput::new(placeholder, window, cx);
                input.set_text(text, cx);
                input
            });
            let subscription = cx.subscribe_in(&input, window, |this: &mut Self, _, event, _, cx| match event {
                TextInputEvent::Submit(_) => this.save_engine_form(cx),
                TextInputEvent::Cancel => this.close_engine_form(cx),
                _ => {},
            });
            (input, subscription)
        };
        let text = |field: fn(&Engine) -> &str| engine.as_ref().map_or("", field);
        let (name, on_name) = input("Nom (ex. Wikipédia)", text(|engine| &engine.name));
        let (url, on_url) = input("https://fr.wikipedia.org/w/index.php?search=%s", text(|engine| &engine.url));
        let (keyword, on_keyword) = input("Mot-clé, facultatif (ex. w)", text(|engine| &engine.keyword));
        let id = engine.as_ref().map(|engine| engine.id);
        let first = if matches!(id, Some(EngineId::BuiltIn(_))) { &keyword } else { &name };
        first.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        self.engine_form = Some(EngineForm { id, name, url, keyword, error: None, _subscriptions: [on_name, on_url, on_keyword] });
        cx.notify();
    }

    fn close_engine_form(&mut self, cx: &mut Context<Self>) {
        self.engine_form = None;
        cx.notify();
    }

    fn save_engine_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.engine_form.as_ref() else { return };
        let text = |input: &Entity<TextInput>| input.read(cx).text().to_owned();
        let (id, name, url, keyword) = (form.id, text(&form.name), text(&form.url), text(&form.keyword));
        let mut result = Ok(());
        self.update_settings(cx, |settings| result = settings.save_engine(id, &name, &url, &keyword));
        match (result, self.engine_form.as_mut()) {
            (Err(error), Some(form)) => form.error = Some(error),
            _ => self.engine_form = None,
        }
        cx.notify();
    }

    fn render_engine_form(&self, form: &EngineForm, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let field = |input: &Entity<TextInput>| {
            div()
                .h(px(40.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container_highest)
                .text_color(theme.on_surface)
                .child(input.clone())
        };
        let built_in = matches!(form.id, Some(EngineId::BuiltIn(_)));
        let mut panel = div().w_full().p(px(12.)).flex().flex_col().gap(px(8.)).rounded(shape::MEDIUM).bg(theme.surface_container_high);
        if !built_in {
            panel = panel
                .child(field(&form.name))
                .child(field(&form.url))
                .child(div().body_small().text_color(theme.on_surface_variant).child(
                    "Lancez une recherche sur le site, copiez son adresse ici et mettez %s à la place du texte cherché.",
                ));
        }
        panel
            .child(field(&form.keyword))
            .children(form.error.map(|error| div().body_small().text_color(theme.error).child(error)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(text_button("engine-cancel", "Annuler", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_engine_form(cx))))
                    .child(filled_button("engine-save", "Enregistrer", theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_engine_form(cx)))),
            )
    }

    fn engine_row(&self, index: usize, engine: &Engine, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(form) = self.engine_form.as_ref().filter(|form| form.id == Some(engine.id)) {
            return self.render_engine_form(form, theme, cx).into_any_element();
        }
        let site = super::host_of(&engine.url).unwrap_or_else(|| engine.url.clone());
        let edited = engine.clone();
        div()
            .w_full()
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().flex_none().body_medium().text_color(theme.on_surface).child(engine.name.clone()))
                    .child(div().min_w_0().truncate().body_small().text_color(theme.on_surface_variant).child(site)),
            )
            .children((!engine.keyword.is_empty()).then(|| {
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_highest)
                    .body_small()
                    .text_color(theme.on_surface)
                    .child(engine.keyword.clone())
            }))
            .child(
                icon_button(("engine-edit", index), Icon::Edit, theme)
                    .tooltip(tooltip(if matches!(engine.id, EngineId::BuiltIn(_)) { "Changer le mot-clé" } else { "Modifier" }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.edit_engine(Some(edited.clone()), window, cx))),
            )
            .child(match engine.id {
                EngineId::Custom(id) => icon_button(("engine-delete", index), Icon::Delete, theme)
                    .tooltip(tooltip("Supprimer"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.remove_engine(id))))
                    .into_any_element(),
                // Même largeur : les boutons « Modifier » restent alignés.
                EngineId::BuiltIn(_) => div().size(sp(36.)).into_any_element(),
            })
            .into_any_element()
    }

    pub(super) fn search_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let engines = settings.engines();
        let mut choices = div().flex().flex_wrap().gap(px(8.));
        let mut list = div().w_full().flex().flex_col();
        for (index, engine) in engines.iter().enumerate() {
            let id = engine.id;
            choices = choices.child(
                chip(("search-engine", index), engine.name.clone(), engines.default().id == id, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.set_default_engine(id)))),
            );
            list = list.child(self.engine_row(index, engine, theme, cx));
        }
        list = match self.engine_form.as_ref().filter(|form| form.id.is_none()) {
            Some(form) => list.child(self.render_engine_form(form, theme, cx)),
            None => list.child(
                div().flex().child(
                    text_button("engine-add", "Ajouter un moteur", theme.primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit_engine(None, window, cx))),
                ),
            ),
        };
        let suggestions = if engines.default().suggest.is_some() {
            "Le moteur de recherche propose des requêtes pendant la frappe (la saisie lui est envoyée)."
        } else {
            "Le moteur par défaut n'en propose pas ; les moteurs intégrés, si, derrière leur mot-clé (la saisie leur est envoyée)."
        };
        Block {
            id: "search",
            title: "Recherche",
            rows: vec![
                Row::new("Moteur de recherche", "Utilisé depuis la barre d'adresse.")
                    .keywords("duckduckgo qwant google bing brave defaut")
                    .wide(choices),
                Row::new("Suggestions de recherche", suggestions).keywords("autocompletion suggestion").control(
                    switch("search-suggestions", settings.search_suggestions, theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.search_suggestions = !s.search_suggestions))),
                ),
                Row::new(
                    "Moteurs et mots-clés",
                    "Dans la barre d'adresse, un mot-clé suivi d'un espace cherche avec son moteur : « @google météo ».",
                )
                .keywords("ajouter moteur personnalise mot cle raccourci wikipedia")
                .wide(list),
            ],
            advanced: vec![
                Row::new("Compléter l'adresse pendant la frappe", "« you » devient « youtube.com » si vous avez déjà visité ce site.")
                    .keywords("autocompletion inline")
                    .control(switch("inline-autocomplete", settings.inline_autocomplete, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.inline_autocomplete = !s.inline_autocomplete),
                    ))),
            ],
        }
    }
}
