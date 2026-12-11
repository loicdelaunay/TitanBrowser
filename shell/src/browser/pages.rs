//! Pages internes, dessinées par le shell : nouvel onglet, historique,
//! marque-pages et réglages.

use gpui::{App, Context, Div, Hsla, SharedString, Stateful, Window, div, prelude::*, px, rgb};
use jiff::civil::Date;

use super::Browser;
use crate::assets::Icon;
use crate::omnibox::{Destination, InternalPage};
use crate::platform::{self, GpuPreference};
use crate::settings::{SearchEngine, TabLayout};
use crate::theme::{
    ColorSource, Contrast, SEED_PRESETS, Theme, ThemeMode, ThemeStyle, Typography, shape,
};
use crate::ui::{
    card, chip, divider, filled_button, icon, icon_button, segmented, setting_row, switch,
    text_button,
};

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

/// Nombre avec séparateur de milliers (espace fine insécable).
fn thousands(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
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
        }
    }

    /// Rappel de réglage : applique `apply` à la fenêtre du navigateur.
    fn setter<T: 'static>(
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

    fn empty_state(theme: &Theme, glyph: Icon, text: &'static str) -> Div {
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
                            .child(initial(&site.title, &site.url)),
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

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .child(div().flex_1().max_h(px(120.)))
            .child(div().display_small().text_color(theme.primary).child("TitanFox"))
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
                    .children(tiles),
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
        for entry in &self.page_data.history {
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
            let (entry_id, url) = (entry.id, entry.url.clone());
            let lead = div()
                .w(px(44.))
                .flex_none()
                .body_small()
                .text_color(theme.on_surface_variant)
                .child(time);
            list = list.child(
                Self::page_row(&theme, ("history", entry.id as u64), lead, entry.title.clone(), entry.url.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_url_in_new_tab(url.clone(), window, cx)
                    }))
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
        for bookmark in &self.page_data.bookmarks {
            let (url, url_to_remove) = (bookmark.url.clone(), bookmark.url.clone());
            let lead = div().flex_none().child(icon(Icon::StarFill, px(20.), theme.primary));
            list = list.child(
                Self::page_row(
                    &theme,
                    ("bookmark", bookmark.id as u64),
                    lead,
                    bookmark.title.clone(),
                    bookmark.url.clone(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_url_in_new_tab(url.clone(), window, cx)
                }))
                .child(
                    icon_button(("bookmark-delete", bookmark.id as u64), Icon::Delete, &theme).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.with_store(|store| store.remove_bookmark(&url_to_remove));
                            this.refresh_page_data(cx);
                            cx.notify();
                        }),
                    ),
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
        Self::list_page("bookmarks-scroll", self.list_header(&theme, "Marque-pages", None), list)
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

    // --- Réglages --------------------------------------------------------

    fn section(theme: &Theme, glyph: Icon, title: &'static str) -> Div {
        div()
            .pt(px(28.))
            .pb(px(10.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(glyph, px(20.), theme.primary))
            .child(div().title_medium().text_color(theme.on_surface).child(title))
    }

    fn swatch(
        theme: &Theme,
        id: (&'static str, usize),
        color: Hsla,
        label: &'static str,
        selected: bool,
    ) -> Stateful<Div> {
        let ring = if selected { theme.primary } else { theme.surface_container_low };
        div()
            .id(id)
            .w(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(
                div().size(px(44.)).flex().items_center().justify_center().rounded_full().border_2().border_color(ring).child(
                    div()
                        .size(px(34.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(color)
                        .when(selected, |dot| dot.child(icon(Icon::Check, px(18.), gpui::white()))),
                ),
            )
            .child(div().label_medium().text_color(theme.on_surface_variant).child(label))
    }

    fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let settings = self.settings().clone();

        // Apparence.
        let mode = segmented(
            "theme-mode",
            &[(ThemeMode::System, "Système"), (ThemeMode::Light, "Clair"), (ThemeMode::Dark, "Sombre")],
            settings.theme_mode,
            &theme,
            Self::setter(cx, |this, mode, window, cx| {
                this.update_settings(cx, |settings| settings.theme_mode = mode);
                this.apply_theme(window, cx);
            }),
        );

        let pick_color = Self::setter(cx, |this, color: ColorSource, window, cx| {
            this.update_settings(cx, |settings| settings.color = color);
            this.apply_theme(window, cx);
        });
        let system_accent = platform::accent_color().unwrap_or(crate::theme::BASELINE_SEED);
        let mut swatches = div().flex().flex_wrap().gap(px(4.)).child({
            let pick = pick_color.clone();
            Self::swatch(&theme, ("swatch", 0), rgb(system_accent).into(), "Système", settings.color == ColorSource::System)
                .on_click(move |_, window, cx| pick(ColorSource::System, window, cx))
        });
        for (index, (label, seed)) in SEED_PRESETS.iter().copied().enumerate() {
            let pick = pick_color.clone();
            swatches = swatches.child(
                Self::swatch(&theme, ("swatch", index + 1), rgb(seed).into(), label, settings.color == ColorSource::Seed(seed))
                    .on_click(move |_, window, cx| pick(ColorSource::Seed(seed), window, cx)),
            );
        }

        let pick_style = Self::setter(cx, |this, style: ThemeStyle, window, cx| {
            this.update_settings(cx, |settings| settings.style = style);
            this.apply_theme(window, cx);
        });
        let mut styles = div().flex().flex_wrap().gap(px(8.));
        for (index, (style, label)) in ThemeStyle::ALL.iter().copied().enumerate() {
            let pick = pick_style.clone();
            styles = styles.child(
                chip(("style", index), label, settings.style == style, &theme)
                    .on_click(move |_, window, cx| pick(style, window, cx)),
            );
        }

        let contrast = segmented(
            "contrast",
            &Contrast::ALL,
            settings.contrast,
            &theme,
            Self::setter(cx, |this, contrast, window, cx| {
                this.update_settings(cx, |settings| settings.contrast = contrast);
                this.apply_theme(window, cx);
            }),
        );

        let layout = segmented(
            "tab-layout",
            &[(TabLayout::Horizontal, "En haut"), (TabLayout::Vertical, "Sur le côté")],
            settings.tab_layout,
            &theme,
            Self::setter(cx, |this, layout, _, cx| {
                this.update_settings(cx, |settings| settings.tab_layout = layout);
            }),
        );

        // Recherche.
        let pick_engine = Self::setter(cx, |this, engine: SearchEngine, _, cx| {
            this.update_settings(cx, |settings| settings.search_engine = engine);
        });
        let mut engines = div().flex().flex_wrap().gap(px(8.));
        for (index, (engine, label)) in SearchEngine::ALL.iter().copied().enumerate() {
            let pick = pick_engine.clone();
            engines = engines.child(
                chip(("search-engine", index), label, settings.search_engine == engine, &theme)
                    .on_click(move |_, window, cx| pick(engine, window, cx)),
            );
        }

        // Bloqueur.
        let blocker_status: SharedString = if !settings.adblock_enabled {
            "Aucune requête n'est filtrée.".into()
        } else {
            match self.adblock_rules {
                Some(rules) => format!("{} règles de filtrage chargées.", thousands(rules)).into(),
                None => "Chargement des listes de filtres…".into(),
            }
        };
        let toggle_blocker = cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
            this.update_settings(cx, |settings| settings.adblock_enabled = !settings.adblock_enabled);
            this.send_adblock_settings();
        });
        let mut lists = div().flex().flex_col().gap(px(2.));
        for url in &settings.filter_lists {
            lists = lists.child(div().truncate().body_small().text_color(theme.on_surface_variant).child(url.clone()));
        }

        // Graphismes.
        let gpu = segmented(
            "gpu",
            &[
                (GpuPreference::Auto, "Automatique"),
                (GpuPreference::PowerSaving, "Économie d'énergie"),
                (GpuPreference::HighPerformance, "Hautes performances"),
            ],
            settings.gpu,
            &theme,
            Self::setter(cx, |this, preference, _, cx| this.set_gpu_preference(preference, cx)),
        );
        let interface_gpu = window
            .gpu_specs()
            .map(|specs| specs.device_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "non communiqué".into());
        let pages_gpu = self.engine_gpu.clone().unwrap_or_else(|| "moteur non démarré".into());
        let detected = if self.gpu_names.is_empty() {
            "aucun GPU détecté".to_owned()
        } else {
            self.gpu_names.join(" · ")
        };
        let info_line = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(8.))
                .body_medium()
                .child(div().w(px(150.)).flex_none().text_color(theme.on_surface_variant).child(label))
                .child(div().flex_1().min_w_0().text_color(theme.on_surface).child(value))
        };

        let content = div()
            .w_full()
            .max_w(px(760.))
            .flex()
            .flex_col()
            .pb(px(40.))
            .child(div().pt(px(28.)).headline_small().text_color(theme.on_surface).child("Réglages"))
            // --- Apparence
            .child(Self::section(&theme, Icon::Palette, "Apparence"))
            .child(
                card(&theme)
                    .child(setting_row("Thème", "Clair, sombre, ou comme le système.", &theme).child(mode))
                    .child(divider(&theme))
                    .child(
                        setting_row(
                            "Couleur",
                            "« Système » reprend la couleur d'accentuation du système.",
                            &theme,
                        )
                        .child(div().w_full().child(swatches)),
                    )
                    .child(divider(&theme))
                    .child(
                        setting_row("Style de palette", "Manière de dériver les teintes de la couleur.", &theme)
                            .child(div().w_full().child(styles)),
                    )
                    .child(divider(&theme))
                    .child(setting_row("Contraste", "", &theme).child(contrast))
                    .child(divider(&theme))
                    .child(setting_row("Onglets", "Barre en haut ou rail sur le côté.", &theme).child(layout)),
            )
            // --- Recherche
            .child(Self::section(&theme, Icon::Search, "Recherche"))
            .child(card(&theme).child(
                setting_row("Moteur de recherche", "Utilisé depuis la barre d'adresse.", &theme)
                    .child(div().w_full().child(engines)),
            ))
            // --- Bloqueur
            .child(Self::section(&theme, Icon::ShieldFill, "Bloqueur de publicités"))
            .child(
                card(&theme)
                    .child(
                        setting_row("Bloquer les publicités et les traqueurs", blocker_status, &theme)
                            .child(switch("adblock-switch", settings.adblock_enabled, &theme).on_click(toggle_blocker)),
                    )
                    .child(divider(&theme))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(div().body_medium().text_color(theme.on_surface).child("Listes de filtres"))
                            .child(lists),
                    ),
            )
            // --- Graphismes
            .child(Self::section(&theme, Icon::Memory, "Graphismes"))
            .child(
                card(&theme)
                    .child(
                        setting_row(
                            "Processeur graphique",
                            "Préférence transmise au système ; prise en compte au prochain démarrage de TitanFox.",
                            &theme,
                        )
                        .child(div().w_full().child(gpu)),
                    )
                    .children(self.gpu_notice.clone().map(|notice| {
                        div()
                            .px(px(16.))
                            .pb(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .body_medium()
                            .text_color(theme.primary)
                            .child(icon(Icon::Info, px(18.), theme.primary))
                            .child(notice)
                    }))
                    .child(divider(&theme))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(info_line("Interface", interface_gpu))
                            .child(info_line("Pages web", pages_gpu))
                            .child(info_line("GPU présents", detected)),
                    ),
            )
            // --- Pilotage
            .child(Self::section(&theme, Icon::Settings, "Pilotage par MCP"))
            .child(card(&theme).child(
                setting_row(
                    "Autoriser le contrôle par un assistant",
                    match self.mcp_address {
                        Some(address) => format!(
                            "Actif : http://{address}/mcp — jeton dans le fichier mcp-token du profil."
                        ),
                        None if settings.mcp_enabled => {
                            "Sera actif au prochain démarrage de TitanFox.".to_owned()
                        },
                        None => "Serveur local protégé par jeton ; désactivé par défaut.".to_owned(),
                    },
                    &theme,
                )
                .child(switch("mcp-switch", settings.mcp_enabled, &theme).on_click(cx.listener(
                    |this, _: &gpui::ClickEvent, _, cx| {
                        this.update_settings(cx, |settings| settings.mcp_enabled = !settings.mcp_enabled)
                    },
                ))),
            ))
            // --- À propos
            .child(Self::section(&theme, Icon::Info, "À propos"))
            .child(
                card(&theme).child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(info_line("Version", format!("TitanFox {}", env!("CARGO_PKG_VERSION"))))
                        .child(info_line("Interface", "GPUI 0.3, Material Design 3".into()))
                        .child(info_line("Moteur", "Servo 0.9".into()))
                        .child(info_line("Profil", self.profile_dir.display().to_string())),
                ),
            );

        div().size_full().child(
            div()
                .id("settings-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px(px(24.)).child(content)),
        )
    }

    fn set_gpu_preference(&mut self, preference: GpuPreference, cx: &mut Context<Self>) {
        let mut executables = Vec::new();
        if let Ok(shell) = std::env::current_exe() {
            let engine = shell.with_file_name(format!("titanfox-engine{}", std::env::consts::EXE_SUFFIX));
            executables.push(shell);
            executables.push(engine);
        }
        match platform::apply_gpu_preference(preference, &executables) {
            Ok(()) => {
                self.update_settings(cx, |settings| settings.gpu = preference);
                self.gpu_notice = Some("Choix enregistré : redémarrez TitanFox pour l'appliquer.".into());
            },
            Err(error) => {
                log::error!("préférence de GPU non enregistrée : {error:#}");
                self.gpu_notice = Some(format!("Le choix n'a pas pu être enregistré : {error}"));
            },
        }
        cx.notify();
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
