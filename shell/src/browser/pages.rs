//! Pages internes, dessinées par le shell : nouvel onglet, historique et
//! marque-pages (les réglages et les mises à jour ont leur module).

use std::sync::{Arc, OnceLock};

use gpui::{App, Context, Div, Image, ImageFormat, Stateful, Window, div, img, prelude::*, px};
use jiff::civil::Date;

use super::Browser;
use crate::assets::Icon;
use crate::import;
use crate::omnibox::{Destination, InternalPage};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, icon_button, text_button};

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// Date locale d'un instant Unix.
fn local_date_time(timestamp: i64) -> Option<(Date, String)> {
    let zoned = jiff::Timestamp::from_second(timestamp).ok()?.to_zoned(jiff::tz::TimeZone::system());
    Some((zoned.date(), format!("{:02}:{:02}", zoned.hour(), zoned.minute())))
}

/// Intitulé d'un jour dans l'historique.
fn day_label(date: Date, today: Date) -> String {
    if date == today {
        return "Aujourd'hui".into();
    }
    if today.yesterday().is_ok_and(|yesterday| yesterday == date) {
        return "Hier".into();
    }
    let day = if date.day() == 1 { "1er".to_owned() } else { date.day().to_string() };
    let month = MONTHS[(date.month() - 1) as usize];
    if date.year() == today.year() {
        format!("{day} {month}")
    } else {
        format!("{day} {month} {}", date.year())
    }
}

/// Première lettre d'un site, pour sa pastille.
fn initial(title: &str, url: &str) -> String {
    let source = if title.trim().is_empty() { super::host_of(url).unwrap_or_default() } else { title.trim().to_owned() };
    source.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "•".into())
}

/// Logo de TitanFox (page « Nouvel onglet », À propos).
pub(super) fn logo() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| {
        Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/titanfox-256.png").to_vec()))
    })
    .clone()
}

/// Nombre avec séparateur de milliers (espace fine insécable).
pub(super) fn thousands(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

impl Browser {
    pub(super) fn render_page(
        &mut self,
        page: InternalPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        match page {
            InternalPage::NewTab => self.render_new_tab(cx),
            InternalPage::History => self.render_history(cx),
            InternalPage::Bookmarks => self.render_bookmarks(cx),
            InternalPage::Settings => self.render_settings(window, cx),
            InternalPage::Updates => self.render_updates(cx),
            InternalPage::Downloads => self.render_downloads_page(cx),
            InternalPage::Extensions => self.render_extensions_page(cx),
        }
    }

    /// Rappel de réglage : applique `apply` à la fenêtre du navigateur.
    pub(super) fn setter<T: 'static>(
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + Clone + 'static {
        let browser = cx.entity().downgrade();
        move |value, window, cx| {
            let _ = browser.update(cx, |this, cx| apply(this, value, window, cx));
        }
    }

    fn search_field(&self, theme: &Theme, width: gpui::Pixels) -> Div {
        div()
            .w(width)
            .h(px(40.))
            .px(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded_full()
            .bg(theme.surface_container_high)
            .body_medium()
            .text_color(theme.on_surface)
            .child(icon(Icon::Search, px(18.), theme.on_surface_variant))
            .child(self.page_search.clone())
    }

    /// En-tête d'une page de liste : titre, recherche, action éventuelle.
    fn list_header(&self, theme: &Theme, title: &'static str, action: Option<Stateful<Div>>) -> Div {
        div()
            .w_full()
            .pt(px(28.))
            .pb(px(16.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().headline_small().text_color(theme.on_surface).child(title))
            .child(div().flex_1())
            .child(self.search_field(theme, px(280.)))
            .children(action)
    }

    pub(super) fn empty_state(theme: &Theme, glyph: Icon, text: &'static str) -> Div {
        div()
            .w_full()
            .py(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(icon(glyph, px(40.), theme.outline))
            .child(div().body_large().text_color(theme.on_surface_variant).child(text))
    }

    /// Ligne d'une liste de pages : titre et adresse, avec un bouton à droite.
    fn page_row(
        theme: &Theme,
        id: (&'static str, u64),
        lead: Div,
        title: String,
        url: String,
    ) -> Stateful<Div> {
        let hover = theme.hover(theme.on_surface);
        let title = if title.trim().is_empty() { url.clone() } else { title };
        div()
            .id(id)
            .w_full()
            .h(px(56.))
            .px(px(12.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(shape::SMALL)
            .hover(move |style| style.bg(hover))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().body_large().text_color(theme.on_surface).child(title))
                    .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(url)),
            )
    }

    // --- Nouvel onglet ---------------------------------------------------

    fn render_new_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let urls: Vec<String> = self.page_data.top_sites.iter().map(|site| site.url.clone()).collect();
        let favicons: std::collections::HashMap<String, Option<Arc<Image>>> =
            urls.into_iter().map(|url| (url.clone(), self.favicon_for(&url))).collect();
        let tiles: Vec<_> = self
            .page_data
            .top_sites
            .iter()
            .map(|site| {
                let url = site.url.clone();
                let title = if site.title.trim().is_empty() {
                    super::host_of(&site.url).unwrap_or_else(|| site.url.clone())
                } else {
                    site.title.clone()
                };
                let hover = theme.hover(theme.on_surface);
                let favicon = favicons.get(&site.url).cloned().flatten();
                div()
                    .id(("top-site", site.id as u64))
                    .w(px(120.))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .rounded(shape::MEDIUM)
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(Destination::Url(url.clone()), window, cx)
                    }))
                    .child(
                        div()
                            .size(px(44.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.primary_container)
                            .text_color(theme.on_primary_container)
                            .title_medium()
                            .child(match favicon {
                                Some(image) => img(image).size(px(24.)).into_any_element(),
                                None => initial(&site.title, &site.url).into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child(title),
                    )
            })
            .collect();

        let blocker = if !self.settings().adblock_enabled {
            "Bloqueur de publicités désactivé".to_owned()
        } else {
            match self.adblock_rules {
                Some(rules) => format!("Bloqueur de publicités actif · {} règles", thousands(rules)),
                None => "Bloqueur de publicités : chargement des listes…".to_owned(),
            }
        };

        // Proposition de lancement en arrière-plan, une seule fois.
        let private = self.is_private();
        let prompt = (cfg!(windows) && !private && !self.settings().background_prompt_done).then(|| {
            div()
                .mt(px(16.))
                .w_full()
                .max_w(px(600.))
                .p(px(16.))
                .flex()
                .gap(px(16.))
                .items_center()
                .rounded(shape::MEDIUM)
                .bg(theme.secondary_container)
                .text_color(theme.on_secondary_container)
                .child(icon(Icon::Rocket, px(28.), theme.on_secondary_container))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().title_small().child("Ouvrir TitanFox instantanément ?"))
                        .child(div().body_small().child(
                            "TitanFox peut démarrer en arrière-plan avec Windows : sa fenêtre \
                             s'affiche alors dès que vous cliquez sur son icône.",
                        )),
                )
                .child(
                    text_button("background-no", "Non merci", theme.on_secondary_container)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_settings(cx, |settings| settings.background_prompt_done = true)
                        })),
                )
                .child(
                    filled_button("background-yes", "Activer", &theme)
                        .on_click(cx.listener(|this, _, _, cx| this.set_background_mode(true, cx))),
                )
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .children(prompt)
            .child(div().flex_1().max_h(px(120.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(img(logo()).size(px(96.)))
                    .child(div().display_small().text_color(theme.primary).child("TitanFox")),
            )
            .child(
                div()
                    .mt(px(28.))
                    .w_full()
                    .max_w(px(600.))
                    .h(px(56.))
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded_full()
                    .bg(theme.surface_container_high)
                    .body_large()
                    .text_color(theme.on_surface)
                    .child(icon(Icon::Search, px(24.), theme.on_surface_variant))
                    .child(self.new_tab_search.clone()),
            )
            .child(
                div()
                    .mt(px(32.))
                    .w_full()
                    .max_w(px(600.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    // En navigation privée : une explication plutôt que les sites visités.
                    .when(!private, |row| row.children(tiles))
                    .when(private, |row| {
                        row.child(
                            div()
                                .w_full()
                                .p(px(16.))
                                .flex()
                                .gap(px(14.))
                                .rounded(shape::MEDIUM)
                                .bg(theme.surface_container_high)
                                .child(icon(Icon::Incognito, px(32.), theme.tertiary).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(div().title_small().text_color(theme.on_surface).child("Navigation privée"))
                                        .child(div().body_small().text_color(theme.on_surface_variant).child(
                                            "Les pages visitées, les cookies, les données des sites et les autorisations \
                                             accordées sont oubliés à la fermeture de cette fenêtre. Les favoris ajoutés \
                                             et les fichiers téléchargés sont conservés. Votre fournisseur d'accès et les \
                                             sites visités peuvent toujours voir votre activité.",
                                        )),
                                ),
                        )
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .pb(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(icon(Icon::ShieldFill, px(16.), theme.on_surface_variant))
                    .child(blocker),
            )
    }

    // --- Historique ------------------------------------------------------

    fn render_history(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let today = jiff::Zoned::now().date();

        let clear = if self.page_data.history.is_empty() {
            None
        } else if self.confirm_clear_history {
            Some(
                filled_button("clear-history", "Confirmer l'effacement", &theme)
                    .bg(theme.error_container)
                    .text_color(theme.on_error_container)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.with_store(|store| store.clear_history());
                        this.confirm_clear_history = false;
                        this.refresh_page_data(cx);
                        cx.notify();
                    })),
            )
        } else {
            Some(text_button("clear-history", "Tout effacer", theme.error).on_click(cx.listener(
                |this, _, _, cx| {
                    this.confirm_clear_history = true;
                    cx.notify();
                },
            )))
        };

        let mut list = div().w_full().flex().flex_col().pb(px(24.));
        let mut current_day = None;
        let history = self.page_data.history.clone();
        for entry in &history {
            let (date, time) = local_date_time(entry.last_visit)
                .map_or((None, String::new()), |(date, time)| (Some(date), time));
            if date != current_day {
                current_day = date;
                if let Some(date) = date {
                    list = list.child(
                        div()
                            .pt(px(20.))
                            .pb(px(8.))
                            .px(px(12.))
                            .title_small()
                            .text_color(theme.primary)
                            .child(day_label(date, today)),
                    );
                }
            }
            let (entry_id, url, bg_url) = (entry.id, entry.url.clone(), entry.url.clone());
            let favicon = self.favicon_for(&entry.url);
            let lead = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(40.)).body_small().text_color(theme.on_surface_variant).child(time))
                .child(match favicon {
                    Some(image) => img(image).size(px(16.)).into_any_element(),
                    None => icon(Icon::Public, px(16.), theme.on_surface_variant).into_any_element(),
                });
            list = list.child(
                Self::page_row(&theme, ("history", entry.id as u64), lead, entry.title.clone(), entry.url.clone())
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.modifiers().secondary(cx) {
                            this.open_url_in_background_tab(url.clone(), cx);
                        } else {
                            this.open_url_in_new_tab(url.clone(), window, cx);
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| this.open_url_in_background_tab(bg_url.clone(), cx)),
                    )
                    .child(
                        icon_button(("history-delete", entry.id as u64), Icon::Close, &theme).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.with_store(|store| store.delete_history_entry(entry_id));
                                this.refresh_page_data(cx);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        if self.page_data.history.is_empty() {
            let searching = !self.page_search.read(cx).text().is_empty();
            list = list.child(Self::empty_state(
                &theme,
                Icon::History,
                if searching { "Aucun résultat" } else { "Aucune page visitée pour l'instant" },
            ));
        }

        Self::list_page("history-scroll", self.list_header(&theme, "Historique", clear), list)
    }

    // --- Marque-pages ----------------------------------------------------

    fn render_bookmarks(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut list = div().w_full().flex().flex_col().gap(px(2.)).pb(px(24.));
        if self.import.detected {
            list = list.child(self.render_import_panel(cx));
        }
        let mut current_folder: Option<String> = None;
        let bookmarks = self.page_data.bookmarks.clone();
        for bookmark in &bookmarks {
            if current_folder.as_deref() != Some(bookmark.folder.as_str()) {
                current_folder = Some(bookmark.folder.clone());
                if !bookmark.folder.is_empty() {
                    list = list.child(
                        div()
                            .pt(px(20.))
                            .pb(px(8.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .title_small()
                            .text_color(theme.primary)
                            .child(icon(Icon::Folder, px(18.), theme.primary))
                            .child(bookmark.folder.replace('/', " › ")),
                    );
                }
            }
            let (bookmark_id, url, bg_url, url_to_remove) =
                (bookmark.id, bookmark.url.clone(), bookmark.url.clone(), bookmark.url.clone());
            let lead = div().flex_none().child(match self.favicon_for(&bookmark.url) {
                Some(image) => img(image).size(px(18.)).into_any_element(),
                None => icon(Icon::StarFill, px(20.), theme.primary).into_any_element(),
            });
            list = list.child(
                Self::page_row(
                    &theme,
                    ("bookmark", bookmark.id as u64),
                    lead,
                    bookmark.title.clone(),
                    bookmark.url.clone(),
                )
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if event.modifiers().secondary(cx) {
                        this.open_url_in_background_tab(url.clone(), cx);
                    } else {
                        this.open_url_in_new_tab(url.clone(), window, cx);
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.open_url_in_background_tab(bg_url.clone(), cx)),
                )
                .child(
                    icon_button(("bookmark-rename", bookmark.id as u64), Icon::Edit, &theme)
                        .tooltip(crate::ui::tooltip("Renommer"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.start_rename_bookmark(bookmark_id, window, cx);
                        })),
                )
                .child(
                    icon_button(("bookmark-delete", bookmark.id as u64), Icon::Delete, &theme)
                        .tooltip(crate::ui::tooltip("Supprimer"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.with_store(|store| store.remove_bookmark(&url_to_remove));
                            this.refresh_bar(cx);
                        })),
                ),
            );
        }
        if self.page_data.bookmarks.is_empty() {
            let searching = !self.page_search.read(cx).text().is_empty();
            list = list.child(Self::empty_state(
                &theme,
                Icon::Star,
                if searching {
                    "Aucun résultat"
                } else {
                    "Aucun marque-page : l'étoile de la barre d'adresse en ajoute un"
                },
            ));
        }
        let import = text_button("import-toggle", "Importer", theme.primary).on_click(cx.listener(
            |this, _, _, cx| {
                this.toggle_import_panel();
                cx.notify();
            },
        ));
        Self::list_page("bookmarks-scroll", self.list_header(&theme, "Marque-pages", Some(import)), list)
    }

    /// Affiche ou masque la liste des navigateurs dont on peut importer.
    pub(super) fn toggle_import_panel(&mut self) {
        self.import.detected = !self.import.detected;
        if self.import.detected {
            self.import.sources = import::detect_sources();
            self.import.message = None;
        }
    }

    /// Navigateurs détectés, avec un bouton d'import pour chacun.
    pub(super) fn render_import_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut panel = div()
            .w_full()
            .my(px(8.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container_low)
            .child(div().title_small().text_color(theme.on_surface).child("Importer depuis un autre navigateur"));
        if self.import.sources.is_empty() {
            panel = panel.child(
                div()
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .child("Aucun profil de Chrome, Edge, Brave, Vivaldi, Opera ou Firefox trouvé."),
            );
        }
        for (index, source) in self.import.sources.iter().enumerate() {
            panel = panel.child(
                div()
                    .h(px(48.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon(Icon::Import, px(20.), theme.on_surface_variant))
                    .child(div().flex_1().body_large().text_color(theme.on_surface).child(source.label.clone()))
                    .child(
                        crate::ui::text_button(("import-source", index), "Importer", theme.primary)
                            .on_click(cx.listener(move |this, _, _, cx| this.import_from(index, cx))),
                    ),
            );
        }
        if let Some((ok, message)) = &self.import.message {
            let color = if *ok { theme.primary } else { theme.error };
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .body_medium()
                    .text_color(color)
                    .child(icon(if *ok { Icon::CheckCircle } else { Icon::Error }, px(18.), color))
                    .child(message.clone()),
            );
        }
        panel
    }

    fn import_from(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(source) = self.import.sources.get(index).cloned() else { return };
        let result = import::read_source(&source).and_then(|bookmarks| {
            let store = self.store.as_mut().ok_or_else(|| anyhow::anyhow!("base indisponible"))?;
            let added = store.import_bookmarks(&bookmarks)?;
            Ok((bookmarks.len(), added))
        });
        self.import.message = Some(match result {
            Ok((0, _)) => (true, format!("{} ne contient aucun marque-page.", source.label)),
            Ok((found, added)) => (
                true,
                match found - added {
                    0 => format!("{added} marque-pages importés depuis {}.", source.label),
                    skipped => format!(
                        "{added} marque-pages importés depuis {} ({skipped} doublons ignorés).",
                        source.label
                    ),
                },
            ),
            Err(error) => (false, format!("Import impossible : {error:#}")),
        });
        self.refresh_bar(cx);
    }

    /// Mise en page commune : colonne centrée, en-tête fixe, liste défilante.
    fn list_page(id: &'static str, header: Div, list: Div) -> Div {
        div().size_full().flex().justify_center().px(px(24.)).child(
            div()
                .w_full()
                .max_w(px(860.))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(div().id(id).flex_1().min_h_0().overflow_y_scroll().child(list)),
        )
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn day_labels() {
        let today = date(2026, 12, 11);
        assert_eq!(day_label(today, today), "Aujourd'hui");
        assert_eq!(day_label(date(2026, 12, 10), today), "Hier");
        assert_eq!(day_label(date(2026, 12, 1), today), "1er décembre");
        assert_eq!(day_label(date(2026, 8, 15), today), "15 août");
        assert_eq!(day_label(date(2025, 2, 3), today), "3 février 2025");
        // Changement d'année : « hier » reste « Hier ».
        assert_eq!(day_label(date(2025, 12, 31), date(2026, 1, 1)), "Hier");
    }

    #[test]
    fn initials() {
        assert_eq!(initial("Rust Programming Language", "https://rust-lang.org/"), "R");
        assert_eq!(initial("", "https://www.example.org/"), "E");
        assert_eq!(initial("« élan »", ""), "É");
        assert_eq!(initial("", ""), "•");
    }

    #[test]
    fn thousands_separator() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1\u{202f}000");
        assert_eq!(thousands(87654), "87\u{202f}654");
        assert_eq!(thousands(1234567), "1\u{202f}234\u{202f}567");
    }

    #[test]
    fn timestamps_convert_to_local_time() {
        let (date, time) = local_date_time(0).unwrap();
        assert!(date.year() == 1970 || date.year() == 1969);
        assert_eq!(time.len(), 5);
    }
}
