//! Page d'accueil « Bento Flow » (Material Design 3 modulaire) :
//! recherche, météo en direct (Open-Meteo), accès rapides, horloge & note,
//! tâches rapides interactives, stats bouclier/téléchargements et tiroir
//! « Personnaliser les widgets ».

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, Image, MouseButton, Stateful, Task, Window, canvas, div,
    img, prelude::*, px, rgb,
};
use serde::Deserialize;

use super::pages::{MONTHS, initial, logo};
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::omnibox::{self, Destination};
use crate::settings::{HomeShortcut, HomeTask};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{filled_button, icon, icon_button, segmented, switch, text_button};

/// Durée de cache de la météo en mémoire avant actualisation.
const WEATHER_TTL: Duration = Duration::from_secs(15 * 60);

const WEEKDAYS_LONG: [&str; 7] = [
    "Lundi",
    "Mardi",
    "Mercredi",
    "Jeudi",
    "Vendredi",
    "Samedi",
    "Dimanche",
];

const WEEKDAYS_SHORT: [&str; 7] = ["Lun", "Mar", "Mer", "Jeu", "Ven", "Sam", "Dim"];

/// Prévision d'une journée.
#[derive(Clone, Debug)]
pub(super) struct ForecastDay {
    pub label: String,
    pub code: u32,
    pub temp_c: f32,
}

/// Données météo en direct (Open-Meteo, sans clé API).
#[derive(Clone, Debug)]
pub(super) struct WeatherData {
    pub city: String,
    pub temp_c: f32,
    pub code: u32,
    pub days: Vec<ForecastDay>,
}

#[derive(Clone, Debug, Default)]
pub(super) enum WeatherState {
    #[default]
    Idle,
    Loading,
    Ready {
        data: WeatherData,
        fetched_at: Instant,
        query_city: String,
    },
    Error {
        message: String,
        fetched_at: Instant,
        query_city: String,
    },
}

/// État dynamique de la page d'accueil dans une fenêtre [`Browser`].
pub(super) struct HomeState {
    pub weather: WeatherState,
    pub weather_task: Option<Task<()>>,
    pub customizer_open: bool,
    pub task_input: Entity<TextInput>,
    pub city_input: Entity<TextInput>,
    pub clock_note_input: Entity<TextInput>,
    pub shortcut_title_input: Entity<TextInput>,
    pub shortcut_url_input: Entity<TextInput>,
}

impl HomeState {
    pub fn new(city: &str, clock_note: &str, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let task_input = cx.new(|cx| TextInput::new("Ajouter une tâche…", window, cx));
        let city_input = cx.new(|cx| TextInput::new("Ville (ex. Paris, Lyon…)", window, cx));
        city_input.update(cx, |i, cx| i.set_text(city.to_owned(), cx));
        let clock_note_input = cx.new(|cx| TextInput::new("Ex. Réunion produit · 11:00", window, cx));
        clock_note_input.update(cx, |i, cx| i.set_text(clock_note.to_owned(), cx));
        let shortcut_title_input = cx.new(|cx| TextInput::new("Nom (ex. GitHub)", window, cx));
        let shortcut_url_input = cx.new(|cx| TextInput::new("https://…", window, cx));
        Self {
            weather: WeatherState::Idle,
            weather_task: None,
            customizer_open: false,
            task_input,
            city_input,
            clock_note_input,
            shortcut_title_input,
            shortcut_url_input,
        }
    }
}

/// Nombre entier formaté avec espace fine insécable tous les 3 chiffres.
pub(super) fn thousands_u64(value: u64) -> String {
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

/// Description, icône et couleur d'un code météo WMO.
pub(super) fn weather_info(code: u32) -> (&'static str, Icon, u32) {
    match code {
        0 => ("Ensoleillé", Icon::LightMode, 0xFBBF24),
        1 | 2 => ("Peu nuageux", Icon::PartlyCloudy, 0xF59E0B),
        3 => ("Nuageux", Icon::Cloud, 0x94A3B8),
        45 | 48 => ("Brouillard", Icon::Cloud, 0x94A3B8),
        51..=67 | 80..=82 => ("Pluvieux", Icon::Rainy, 0x60A5FA),
        71..=77 | 85..=86 => ("Neige", Icon::Snow, 0xBAE6FD),
        95..=99 => ("Orageux", Icon::Rainy, 0xA78BFA),
        _ => ("Variable", Icon::PartlyCloudy, 0xF59E0B),
    }
}

fn format_temp(temp_c: f32, fahrenheit: bool) -> i32 {
    if fahrenheit {
        (temp_c * 9.0 / 5.0 + 32.0).round() as i32
    } else {
        temp_c.round() as i32
    }
}

fn weekday_short_from_iso(iso_date: &str) -> String {
    iso_date
        .parse::<jiff::civil::Date>()
        .map(|d| WEEKDAYS_SHORT[(d.weekday().to_monday_zero_offset()) as usize].to_owned())
        .unwrap_or_else(|_| iso_date.to_owned())
}

#[derive(Deserialize)]
struct GeoResponse {
    results: Option<Vec<GeoPlace>>,
}

#[derive(Deserialize)]
struct GeoPlace {
    name: String,
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct ForecastResponse {
    current: ForecastCurrent,
    daily: ForecastDaily,
}

#[derive(Deserialize)]
struct ForecastCurrent {
    temperature_2m: f32,
    weather_code: u32,
}

#[derive(Deserialize)]
struct ForecastDaily {
    time: Vec<String>,
    weather_code: Vec<u32>,
    temperature_2m_max: Vec<f32>,
}

/// Requête HTTP Open-Meteo (géocodage + prévisions) — gratuite, sans clé API.
fn fetch_weather(city: &str) -> anyhow::Result<WeatherData> {
    let query = city.trim();
    if query.is_empty() {
        anyhow::bail!("Ville non renseignée");
    }
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded}&count=1&language=fr&format=json"
    );
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .new_agent();
    // La cause exacte va dans le journal ; la carte reste lisible.
    let unavailable = |error: ureq::Error| {
        log::warn!("météo : {error}");
        anyhow::anyhow!("Météo indisponible pour le moment")
    };
    let geo: GeoResponse = agent.get(&geo_url).call().and_then(|mut answer| answer.body_mut().read_json()).map_err(unavailable)?;
    let place = geo
        .results
        .and_then(|mut r| (!r.is_empty()).then(|| r.remove(0)))
        .ok_or_else(|| anyhow::anyhow!("Ville « {query} » introuvable"))?;

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code&daily=weather_code,temperature_2m_max&timezone=auto&forecast_days=5",
        place.latitude, place.longitude
    );
    let forecast: ForecastResponse = agent.get(&forecast_url).call().and_then(|mut answer| answer.body_mut().read_json()).map_err(unavailable)?;

    // Prend les 4 prochains jours (en sautant aujourd'hui si 5 jours renvoyés).
    let start = usize::from(forecast.daily.time.len() >= 5);
    let days: Vec<ForecastDay> = forecast
        .daily
        .time
        .iter()
        .skip(start)
        .take(4)
        .enumerate()
        .map(|(offset, iso)| {
            let idx = start + offset;
            ForecastDay {
                label: weekday_short_from_iso(iso),
                code: forecast.daily.weather_code.get(idx).copied().unwrap_or(0),
                temp_c: forecast.daily.temperature_2m_max.get(idx).copied().unwrap_or(forecast.current.temperature_2m),
            }
        })
        .collect();

    Ok(WeatherData {
        city: place.name,
        temp_c: forecast.current.temperature_2m,
        code: forecast.current.weather_code,
        days,
    })
}

impl Browser {
    /// Lance un rafraîchissement météo en arrière-plan si le cache est absent, expiré
    /// ou si la ville configurée a changé.
    pub(super) fn ensure_weather_fresh(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings().home.show_weather {
            return;
        }
        let city = self.settings().home.weather_city.trim().to_owned();
        if city.is_empty() {
            return;
        }
        if !force {
            let fresh = match &self.home.weather {
                WeatherState::Loading => true,
                WeatherState::Ready { fetched_at, query_city, .. } => {
                    query_city.eq_ignore_ascii_case(&city) && fetched_at.elapsed() < WEATHER_TTL
                },
                WeatherState::Error { fetched_at, query_city, .. } => {
                    query_city.eq_ignore_ascii_case(&city) && fetched_at.elapsed() < Duration::from_secs(60)
                },
                WeatherState::Idle => false,
            };
            if fresh {
                return;
            }
        }
        self.home.weather = WeatherState::Loading;
        let query_city = city.clone();
        let executor = cx.background_executor().clone();
        self.home.weather_task = Some(cx.spawn_in(window, async move |this, cx| {
            let fetched = executor.spawn(async move { fetch_weather(&city) }).await;
            let _ = this.update(cx, |this, cx| {
                this.home.weather = match fetched {
                    Ok(data) => WeatherState::Ready { data, fetched_at: Instant::now(), query_city },
                    Err(error) => WeatherState::Error {
                        message: error.to_string(),
                        fetched_at: Instant::now(),
                        query_city,
                    },
                };
                cx.notify();
            });
        }));
    }

    pub(super) fn on_home_task_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Submit(_) = event {
            self.add_home_task(cx);
        }
    }

    pub(super) fn on_home_city_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Submit(_) = event {
            self.apply_home_city(window, cx);
        }
    }

    pub(super) fn on_home_clock_note_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Submit(_) = event {
            self.apply_home_clock_note(cx);
        }
    }

    pub(super) fn on_home_shortcut_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TextInputEvent::Submit(_) = event {
            self.add_home_shortcut(cx);
        }
    }

    fn add_home_task(&mut self, cx: &mut Context<Self>) {
        let text = self.home.task_input.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let next_id = self.settings().home.tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        self.update_settings(cx, |s| {
            s.home.tasks.push(HomeTask { id: next_id, text, done: false });
        });
        self.home.task_input.update(cx, |i, cx| i.set_text("", cx));
    }

    fn apply_home_city(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let city = self.home.city_input.read(cx).text().trim().to_owned();
        if city.is_empty() {
            return;
        }
        self.update_settings(cx, |s| s.home.weather_city = city);
        self.ensure_weather_fresh(true, window, cx);
    }

    fn apply_home_clock_note(&mut self, cx: &mut Context<Self>) {
        let note = self.home.clock_note_input.read(cx).text().trim().to_owned();
        self.update_settings(cx, |s| s.home.clock_note = note);
    }

    fn add_home_shortcut(&mut self, cx: &mut Context<Self>) {
        let raw_url = self.home.shortcut_url_input.read(cx).text().trim().to_owned();
        if raw_url.is_empty() {
            return;
        }
        let Some(Destination::Url(url)) = omnibox::resolve(&raw_url, self.settings().search_engine) else {
            return;
        };
        let raw_title = self.home.shortcut_title_input.read(cx).text().trim().to_owned();
        let title = if raw_title.is_empty() {
            host_of(&url).unwrap_or_else(|| url.clone())
        } else {
            raw_title
        };
        self.update_settings(cx, |s| {
            if s.home.custom_shortcuts.len() < 12 {
                s.home.custom_shortcuts.push(HomeShortcut { title, url });
            }
        });
        self.home.shortcut_title_input.update(cx, |i, cx| i.set_text("", cx));
        self.home.shortcut_url_input.update(cx, |i, cx| i.set_text("", cx));
    }

    // --- Rendu Bento Flow -------------------------------------------------

    pub(super) fn render_home_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.ensure_weather_fresh(false, window, cx);
        let theme = Theme::get(cx);
        let home_cfg = self.settings().home.clone();
        let private = self.is_private();

        // Carte de proposition du lancement en arrière-plan (une seule fois).
        let prompt = (cfg!(windows) && !private && !self.settings().background_prompt_done).then(|| {
            div()
                .w_full()
                .max_w(px(620.))
                .p(px(14.))
                .flex()
                .gap(px(14.))
                .items_center()
                .rounded(px(18.))
                .bg(theme.secondary_container)
                .text_color(theme.on_secondary_container)
                .child(icon(Icon::Rocket, px(24.), theme.on_secondary_container))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().title_small().child("Ouvrir TitanFox instantanément ?"))
                        .child(div().body_small().child(
                            "TitanFox peut démarrer en arrière-plan avec Windows pour s'afficher sans délai.",
                        )),
                )
                .child(
                    text_button("background-no", "Non merci", theme.on_secondary_container).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.update_settings(cx, |s| s.background_prompt_done = true);
                        }),
                    ),
                )
                .child(
                    filled_button("background-yes", "Activer", &theme)
                        .on_click(cx.listener(|this, _, _, cx| this.set_background_mode(true, cx))),
                )
        });

        let private_banner = private.then(|| {
            div()
                .w_full()
                .max_w(px(620.))
                .px(px(16.))
                .py(px(12.))
                .rounded(px(16.))
                .bg(theme.surface_container_high)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.45))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(icon(Icon::Incognito, px(22.), theme.tertiary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .body_small()
                        .text_color(theme.on_surface_variant)
                        .child("Navigation privée : ni historique, ni cookies, ni session enregistrés."),
                )
        });

        let search_slot = self.suggest.home_bounds.clone();
        let search_bar = home_cfg.show_search.then(|| {
            div()
                .relative()
                // Page plus haute que la fenêtre : la barre garde sa hauteur.
                .flex_none()
                .child(
                    canvas(move |bounds, _, _| search_slot.set(Some(bounds)), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
                .w_full()
                .max_w(px(580.))
                .h(px(48.))
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded_full()
                .bg(theme.surface_container_high)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.45))
                .body_large()
                .text_color(theme.on_surface)
                .child(icon(Icon::Search, px(20.), theme.on_surface_variant))
                .child(self.new_tab_search.clone())
        });

        // Ligne 1 du Bento : Météo, Accès rapide, Horloge.
        let mut row1: Vec<AnyElement> = Vec::new();
        if home_cfg.show_weather {
            row1.push(self.render_weather_card(&theme, cx).into_any_element());
        }
        if home_cfg.show_shortcuts {
            row1.push(self.render_shortcuts_card(&theme, cx).into_any_element());
        }
        if home_cfg.show_clock {
            row1.push(self.render_clock_card(&theme, cx).into_any_element());
        }

        // Ligne 2 du Bento : Tâches rapides (~62 %) + Bouclier & Téléchargements (~38 %).
        let mut row2: Vec<AnyElement> = Vec::new();
        if home_cfg.show_tasks {
            row2.push(self.render_tasks_card(&theme, cx).into_any_element());
        }
        if home_cfg.show_stats {
            row2.push(self.render_stats_card(&theme, cx).into_any_element());
        }

        let mut grid = div().w_full().max_w(px(1060.)).flex().flex_col().gap(px(16.));
        if home_cfg.show_apps {
            grid = grid.children(self.render_apps_card(&theme, cx));
        }
        if !row1.is_empty() {
            grid = grid.child(div().w_full().flex().flex_wrap().gap(px(16.)).children(row1));
        }
        if !row2.is_empty() {
            grid = grid.child(div().w_full().flex().flex_wrap().gap(px(16.)).children(row2));
        }

        // Bouton flottant « Personnaliser les widgets » en bas à droite.
        let hover = theme.hover(theme.on_surface);
        let customize_btn = div()
            .id("home-customize-btn")
            .h(px(38.))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(if self.home.customizer_open { theme.secondary_container } else { theme.surface_container_high })
            .border_1()
            .border_color(theme.outline_variant.opacity(0.55))
            .text_color(if self.home.customizer_open { theme.on_secondary_container } else { theme.on_surface })
            .label_large()
            .shadow_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.home.customizer_open = !this.home.customizer_open;
                cx.notify();
            }))
            .child(icon(
                Icon::Tune,
                px(18.),
                if self.home.customizer_open { theme.on_secondary_container } else { theme.on_surface_variant },
            ))
            .child("Personnaliser les widgets");

        let customizer = self.home.customizer_open.then(|| {
            div()
                .absolute()
                .top(px(16.))
                .right(px(16.))
                .bottom(px(68.))
                .child(self.render_customizer(&theme, cx))
        });

        div()
            .relative()
            .size_full()
            .bg(theme.surface)
            .child(
                div()
                    .id("home-bento-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .pt(px(36.))
                    .pb(px(76.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(22.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .child(img(logo()).size(px(48.)).flex_none())
                            .child(
                                div()
                                    .text_size(px(30.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.on_surface)
                                    .child("TitanFox"),
                            ),
                    )
                    .children(search_bar)
                    .children(private_banner)
                    .children(prompt)
                    .child(grid),
            )
            .children(customizer)
            .child(div().absolute().bottom(px(18.)).right(px(20.)).child(customize_btn))
    }

    pub(super) fn bento_card(theme: &Theme) -> Div {
        div()
            .rounded(px(22.))
            .bg(theme.surface_container_low)
            .border_1()
            .border_color(theme.outline_variant.opacity(0.45))
            .p(px(20.))
    }

    fn render_weather_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let fahrenheit = self.settings().home.weather_fahrenheit;
        let unit = if fahrenheit { "°F" } else { "°C" };
        let card = Self::bento_card(theme)
            .flex_1()
            .min_w(px(270.))
            .min_h(px(230.))
            .flex()
            .flex_col()
            .justify_between();

        match &self.home.weather {
            WeatherState::Ready { data, .. } => {
                let (desc, glyph, color_hex) = weather_info(data.code);
                let temp = format_temp(data.temp_c, fahrenheit);
                let mut days_row = div().w_full().flex().items_center().justify_between().pt(px(8.));
                for day in &data.days {
                    let (_, d_glyph, d_hex) = weather_info(day.code);
                    let d_temp = format_temp(day.temp_c, fahrenheit);
                    days_row = days_row.child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.))
                            .child(div().body_small().text_color(theme.on_surface_variant).child(day.label.clone()))
                            .child(icon(d_glyph, px(22.), rgb(d_hex).into()))
                            .child(div().label_medium().text_color(theme.on_surface).child(format!("{d_temp}°"))),
                    );
                }
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(icon(glyph, px(52.), rgb(color_hex).into()))
                        .child(
                            div()
                                .title_small()
                                .text_color(theme.on_surface)
                                .text_center()
                                .child(format!("{} · {temp}{unit} · {desc}", data.city)),
                        ),
                )
                .child(days_row)
            },
            WeatherState::Idle | WeatherState::Loading => card.items_center().justify_center().gap(px(10.)).child(
                icon(Icon::PartlyCloudy, px(42.), theme.primary),
            ).child(
                div()
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .child(format!("Chargement de la météo ({})…", self.settings().home.weather_city)),
            ),
            WeatherState::Error { message, .. } => card
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(icon(Icon::Cloud, px(36.), theme.on_surface_variant))
                .child(div().body_small().text_color(theme.on_surface_variant).text_center().child(message.clone()))
                .child(
                    text_button("weather-retry", "Réessayer", theme.primary).on_click(cx.listener(
                        |this, _, window, cx| this.ensure_weather_fresh(true, window, cx),
                    )),
                ),
        }
    }

    fn render_shortcuts_card(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let custom = self.settings().home.custom_shortcuts.clone();
        let items: Vec<(String, String)> = if !custom.is_empty() {
            custom.into_iter().take(8).map(|s| (s.title, s.url)).collect()
        } else {
            self.page_data
                .top_sites
                .iter()
                .take(8)
                .map(|site| {
                    let title = if site.title.trim().is_empty() {
                        host_of(&site.url).unwrap_or_else(|| site.url.clone())
                    } else {
                        site.title.clone()
                    };
                    (title, site.url.clone())
                })
                .collect()
        };

        let favicons: HashMap<String, Option<Arc<Image>>> = items
            .iter()
            .map(|(_, url)| (url.clone(), self.favicon_for(url)))
            .collect();

        let hover = theme.hover(theme.on_surface);
        let tile_el = |idx: usize, title: String, url: String, fav: Option<Arc<Image>>| {
            let nav_url = url.clone();
            let mid_url = url.clone();
            div()
                .id(("home-tile", idx))
                .flex_1()
                .min_w_0()
                .py(px(6.))
                .px(px(4.))
                .rounded(shape::MEDIUM)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if event.modifiers().control || event.modifiers().platform {
                        this.open_url_in_background_tab(nav_url.clone(), cx);
                    } else {
                        this.navigate(Destination::Url(nav_url.clone()), window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.open_url_in_background_tab(mid_url.clone(), cx)),
                )
                .child(
                    div()
                        .size(px(42.))
                        .rounded(px(12.))
                        .bg(theme.surface_container_high)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.on_surface)
                        .title_small()
                        .child(match fav {
                            Some(image) => img(image).size(px(22.)).rounded(px(4.)).into_any_element(),
                            None => initial(&title, &url).into_any_element(),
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
        };

        let mut grid_rows = div().flex_1().flex().flex_col().justify_center().gap(px(6.));
        if items.is_empty() {
            grid_rows = grid_rows.items_center().child(
                div()
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .text_center()
                    .child("Vos sites les plus visités apparaîtront ici (ou épinglez-en via « Personnaliser »)."),
            );
        } else {
            for (row_idx, chunk) in items.chunks(4).enumerate() {
                let mut row = div().w_full().flex().items_center().gap(px(4.));
                for (col_idx, (title, url)) in chunk.iter().enumerate() {
                    let fav = favicons.get(url).cloned().flatten();
                    row = row.child(tile_el(row_idx * 4 + col_idx, title.clone(), url.clone(), fav));
                }
                // Complète la ligne à 4 colonnes pour garder l'alignement régulier.
                for _ in chunk.len()..4 {
                    row = row.child(div().flex_1());
                }
                grid_rows = grid_rows.child(row);
            }
        }

        Self::bento_card(theme)
            .flex_1()
            .min_w(px(300.))
            .min_h(px(230.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(Icon::Apps, px(16.), theme.on_surface_variant))
                    .child(div().title_small().text_color(theme.on_surface).child("Accès rapide")),
            )
            .child(grid_rows)
    }

    fn render_clock_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let now = jiff::ZonedDateTime::now();
        let time_str = format!("{:02}:{:02}", now.hour(), now.minute());
        let weekday = WEEKDAYS_LONG[(now.weekday().to_monday_zero_offset()) as usize];
        let day = if now.day() == 1 { "1er".to_owned() } else { now.day().to_string() };
        let month = MONTHS[(now.month() - 1) as usize];
        let date_str = format!("{weekday} {day} {month}");

        let note = self.settings().home.clock_note.trim().to_owned();
        let pill_text = if !note.is_empty() {
            note
        } else {
            match now.hour() {
                5..=11 => "Bonne matinée".into(),
                12..=17 => "Bon après-midi".into(),
                18..=21 => "Bonne soirée".into(),
                _ => "Bonne nuit".into(),
            }
        };

        Self::bento_card(theme)
            .flex_1()
            .min_w(px(260.))
            .min_h(px(230.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(46.))
                    .line_height(px(50.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.on_surface)
                    .child(time_str),
            )
            .child(div().body_medium().text_color(theme.on_surface_variant).child(date_str))
            .child(
                div()
                    .id("home-clock-pill")
                    .mt(px(4.))
                    .h(px(32.))
                    .px(px(14.))
                    .max_w(px(250.))
                    .rounded_full()
                    .bg(theme.primary)
                    .text_color(theme.on_primary)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .label_medium()
                    .cursor_pointer()
                    .tooltip(crate::ui::tooltip("Cliquer pour définir un rappel"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home.customizer_open = true;
                        cx.notify();
                    }))
                    .child(icon(Icon::CalendarToday, px(14.), theme.on_primary))
                    .child(div().min_w_0().truncate().child(pill_text)),
            )
    }

    fn render_tasks_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let tasks = self.settings().home.tasks.clone();
        let has_done = tasks.iter().any(|t| t.done);
        let hover = theme.hover(theme.on_surface);

        let mut list = div().flex_1().flex().flex_col().gap(px(6.));
        if tasks.is_empty() {
            list = list.child(
                div()
                    .py(px(6.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child("Aucune tâche pour le moment — ajoutez-en une ci-dessous."),
            );
        } else {
            for task in tasks {
                let id = task.id;
                let done = task.done;
                let checkbox = div()
                    .size(px(18.))
                    .flex_none()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(done, |s| s.bg(theme.primary).child(icon(Icon::Check, px(13.), theme.on_primary)))
                    .when(!done, |s| s.border_1().border_color(theme.outline));

                list = list.child(
                    div()
                        .id(("home-task", id))
                        .min_h(px(30.))
                        .px(px(6.))
                        .rounded(shape::SMALL)
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_settings(cx, |s| {
                                if let Some(t) = s.home.tasks.iter_mut().find(|t| t.id == id) {
                                    t.done = !t.done;
                                }
                            });
                        }))
                        .child(checkbox)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .body_medium()
                                .text_color(if done {
                                    theme.on_surface_variant.opacity(0.6)
                                } else {
                                    theme.on_surface
                                })
                                .child(task.text),
                        )
                        .child(
                            div()
                                .id(("home-task-del", id))
                                .size(px(22.))
                                .flex_none()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.update_settings(cx, |s| s.home.tasks.retain(|t| t.id != id));
                                }))
                                .child(icon(Icon::Close, px(14.), theme.on_surface_variant)),
                        ),
                );
            }
        }

        let add_row = div()
            .mt(px(4.))
            .h(px(36.))
            .px(px(10.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container)
            .flex()
            .items_center()
            .gap(px(8.))
            .body_medium()
            .text_color(theme.on_surface)
            .child(icon(Icon::Add, px(16.), theme.on_surface_variant))
            .child(self.home.task_input.clone())
            .child(
                text_button("home-task-add", "Ajouter", theme.primary)
                    .on_click(cx.listener(|this, _, _, cx| this.add_home_task(cx))),
            );

        Self::bento_card(theme)
            .flex_grow(1.6)
            .flex_basis(px(520.))
            .min_w(px(320.))
            .min_h(px(176.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().title_small().text_color(theme.on_surface).child("Tâches rapides"))
                    .children(has_done.then(|| {
                        text_button("home-tasks-clear", "Effacer terminées", theme.on_surface_variant).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.update_settings(cx, |s| s.home.tasks.retain(|t| !t.done));
                            }),
                        )
                    })),
            )
            .child(list)
            .child(add_row)
    }

    fn render_stats_card(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let total_blocked = self.settings().total_ads_blocked;
        let active_dl = cx.global::<crate::Downloads>().0.active_count();
        let dl_label = match active_dl {
            0 => "0 téléchargement".to_owned(),
            1 => "1 téléchargement en cours".to_owned(),
            n => format!("{n} téléchargements en cours"),
        };
        let summary = if !self.settings().adblock_enabled {
            format!("Bloqueur désactivé · {dl_label}")
        } else {
            format!("{} pubs bloquées · {dl_label}", thousands_u64(total_blocked))
        };
        let rules_line = if !self.settings().adblock_enabled {
            "Cliquer pour ouvrir les réglages".to_owned()
        } else {
            match self.adblock_rules {
                Some(rules) => format!("{} règles actives", super::pages::thousands(rules)),
                None => "Chargement des listes…".to_owned(),
            }
        };
        let hover = theme.hover(theme.on_surface);

        Self::bento_card(theme)
            .id("home-stats-card")
            .flex_grow(1.0)
            .flex_basis(px(320.))
            .min_w(px(280.))
            .min_h(px(176.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, window, cx| {
                this.show_downloads(window, cx);
            }))
            .child(
                div()
                    .size(px(64.))
                    .rounded_full()
                    .bg(theme.primary.opacity(0.14))
                    .border_1()
                    .border_color(theme.primary.opacity(0.3))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::ShieldFill, px(36.), theme.primary)),
            )
            .child(div().body_medium().text_color(theme.on_surface).text_center().child(summary))
            .child(div().body_small().text_color(theme.on_surface_variant).text_center().child(rules_line))
    }

    fn render_customizer(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let cfg = self.settings().home.clone();
        let input_box = |input: Entity<TextInput>| {
            div()
                .flex_1()
                .min_w_0()
                .h(px(34.))
                .px(px(10.))
                .rounded(shape::SMALL)
                .bg(theme.surface_container_high)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.5))
                .flex()
                .items_center()
                .body_small()
                .child(input)
        };

        let unit_picker = segmented(
            "home-weather-unit",
            &[(false, "°C"), (true, "°F")],
            cfg.weather_fahrenheit,
            theme,
            Self::setter(cx, |this, f, _, cx| {
                this.update_settings(cx, |s| s.home.weather_fahrenheit = f);
            }),
        );

        let mut custom_list = div().flex().flex_col().gap(px(4.));
        for (idx, sc) in cfg.custom_shortcuts.iter().enumerate() {
            custom_list = custom_list.child(
                div()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().truncate().body_small().child(sc.title.clone()))
                    .child(
                        icon_button(("home-sc-del", idx), Icon::Close, theme).size(px(22.)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.update_settings(cx, |s| {
                                    if idx < s.home.custom_shortcuts.len() {
                                        s.home.custom_shortcuts.remove(idx);
                                    }
                                });
                            },
                        )),
                    ),
            );
        }

        type ToggleFn = Box<dyn Fn(&mut Browser, &mut Context<Browser>)>;
        let toggle_row = |id: &'static str, label: &'static str, checked: bool, on_toggle: ToggleFn| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().body_medium().child(label))
                .child(switch(id, checked, theme).on_click(cx.listener(move |this, _, _, cx| on_toggle(this, cx))))
        };

        div()
            .w(px(340.))
            .h_full()
            .rounded(px(20.))
            .bg(theme.surface_container)
            .border_1()
            .border_color(theme.outline_variant.opacity(0.6))
            .shadow_lg()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .px(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.outline_variant.opacity(0.4))
                    .child(div().title_small().child("Personnaliser les widgets"))
                    .child(
                        icon_button("home-custom-close", Icon::Close, theme).size(px(28.)).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.home.customizer_open = false;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .id("home-custom-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().label_medium().text_color(theme.primary).child("Widgets visibles"))
                    .child(toggle_row(
                        "hw-search",
                        "Barre de recherche",
                        cfg.show_search,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_search = !s.home.show_search)),
                    ))
                    .child(toggle_row(
                        "hw-weather",
                        "Météo (4 jours)",
                        cfg.show_weather,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_weather = !s.home.show_weather)),
                    ))
                    .child(toggle_row(
                        "hw-shortcuts",
                        "Accès rapide",
                        cfg.show_shortcuts,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_shortcuts = !s.home.show_shortcuts)),
                    ))
                    .child(toggle_row(
                        "hw-apps",
                        "Applications installées",
                        cfg.show_apps,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_apps = !s.home.show_apps)),
                    ))
                    .child(toggle_row(
                        "hw-clock",
                        "Horloge et date",
                        cfg.show_clock,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_clock = !s.home.show_clock)),
                    ))
                    .child(toggle_row(
                        "hw-tasks",
                        "Tâches rapides",
                        cfg.show_tasks,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_tasks = !s.home.show_tasks)),
                    ))
                    .child(toggle_row(
                        "hw-stats",
                        "Bouclier et téléchargements",
                        cfg.show_stats,
                        Box::new(|this, cx| this.update_settings(cx, |s| s.home.show_stats = !s.home.show_stats)),
                    ))
                    .child(div().my(px(4.)).h(px(1.)).w_full().bg(theme.outline_variant.opacity(0.45)))
                    .child(div().label_medium().text_color(theme.primary).child("Météo"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(input_box(self.home.city_input.clone()))
                            .child(
                                filled_button("home-city-apply", "OK", theme).on_click(cx.listener(
                                    |this, _, window, cx| this.apply_home_city(window, cx),
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().body_small().text_color(theme.on_surface_variant).child("Unité"))
                            .child(unit_picker),
                    )
                    .child(div().my(px(4.)).h(px(1.)).w_full().bg(theme.outline_variant.opacity(0.45)))
                    .child(div().label_medium().text_color(theme.primary).child("Rappel sous l'horloge"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(input_box(self.home.clock_note_input.clone()))
                            .child(
                                filled_button("home-note-apply", "OK", theme)
                                    .on_click(cx.listener(|this, _, _, cx| this.apply_home_clock_note(cx))),
                            ),
                    )
                    .child(div().my(px(4.)).h(px(1.)).w_full().bg(theme.outline_variant.opacity(0.45)))
                    .child(div().label_medium().text_color(theme.primary).child("Raccourcis épinglés"))
                    .child(
                        div()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child("Vide = vos sites les plus visités automatiquement."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(input_box(self.home.shortcut_title_input.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(input_box(self.home.shortcut_url_input.clone()))
                                    .child(
                                        filled_button("home-sc-add", "+", theme)
                                            .on_click(cx.listener(|this, _, _, cx| this.add_home_shortcut(cx))),
                                    ),
                            ),
                    )
                    .child(custom_list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_temperatures_and_weather_codes() {
        assert_eq!(format_temp(18.4, false), 18);
        assert_eq!(format_temp(20.0, true), 68);
        assert_eq!(weather_info(0).0, "Ensoleillé");
        assert_eq!(weather_info(61).0, "Pluvieux");
        assert_eq!(weather_info(73).0, "Neige");
        assert_eq!(weekday_short_from_iso("2026-12-12"), "Sam");
    }

    #[test]
    fn formats_large_blocked_counts() {
        assert_eq!(thousands_u64(0), "0");
        assert_eq!(thousands_u64(142_800), "142\u{202f}800");
    }
}
