//! Lecture à voix haute : la barre de TitanFox (pause, phrases, vitesse, voix)
//! et la page qui lit (`titanfox_pages::aloud`). Une seule à la fois par
//! fenêtre ; elle continue quand on change d'onglet, comme une musique, et
//! s'arrête quand sa page est quittée.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Anchor, AnyElement, ClickEvent, Context, Window, anchored, deferred, div, point, prelude::*, px};
use serde_json::json;
use titanfox_ipc::{Rect, ShellMsg, Shortcut, TabId};
use titanfox_pages::aloud::{ACTIVE_SCRIPT, AloudMessage, Command, RATES, Voice, command_script, parse_message, start_script};

use super::overlay::{MenuEntry, MenuItem, OverlayKind};
use super::tools::Pending;
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::settings::EngineKind;
use crate::theme::{Theme, Typography, sp};
use crate::ui::{icon_button, tooltip};

/// Lecture en cours.
struct Reading {
    tab: TabId,
    /// Remis à la page, pour reconnaître ses messages.
    token: String,
    at: usize,
    count: usize,
    playing: bool,
    /// Langue de la page (« fr »), et ses voix.
    lang: String,
    voices: Vec<Voice>,
    voice: String,
}

#[derive(Default)]
pub(super) struct Aloud {
    reading: Option<Reading>,
    pub(super) rect: Rc<Cell<Option<Rect>>>,
}

/// Menus de la barre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AloudMenu {
    Rate,
    Voice,
}

/// « 1,25× »
fn rate_label(rate: f32) -> String {
    format!("{rate}×").replace('.', ",")
}

/// Nom court d'une voix : « Microsoft Denise Online (Natural) - French (France) » → « Denise Online (Natural) ».
fn voice_label(name: &str) -> String {
    let name = name.split(" - ").next().unwrap_or(name);
    name.trim_start_matches("Microsoft ").trim_start_matches("Google ").to_owned()
}

impl Browser {
    /// L'onglet est-il lu à voix haute ? (Il reste alors éveillé.)
    pub(super) fn is_read_aloud(&self, id: TabId) -> bool {
        self.aloud.reading.as_ref().is_some_and(|reading| reading.tab == id)
    }

    /// Menu, raccourci : commence la lecture de la page affichée, ou l'arrête.
    pub(super) fn toggle_read_aloud(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_web_tab().map(|tab| tab.id) else { return };
        if self.is_read_aloud(id) {
            self.aloud_command(Command::Stop);
            self.drop_reading(cx);
        } else {
            self.start_aloud(id, cx);
        }
    }

    pub(super) fn start_aloud(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.aloud_command(Command::Stop);
        self.drop_reading(cx);
        let token = crate::engine::random_token();
        let script = start_script(&token, &self.settings().read_aloud);
        self.aloud.reading =
            Some(Reading { tab: id, token, at: 0, count: 0, playing: true, lang: String::new(), voices: Vec::new(), voice: String::new() });
        // Chromium ne laisse parler qu'une page où l'utilisateur est intervenu :
        // son clic dans TitanFox en tient lieu.
        if cfg!(windows) && self.settings().engine == EngineKind::System {
            let params = json!({ "expression": script, "userGesture": true, "returnByValue": true }).to_string();
            self.request(Pending::Aloud(id), |request| ShellMsg::Cdp { id, request, session: None, method: "Runtime.evaluate".into(), params });
        } else {
            self.request(Pending::Aloud(id), |request| ShellMsg::EvalJs { id, request, script });
        }
        if let Some(index) = self.index_of(id) {
            self.send_keep_awake(index);
        }
        cx.notify();
    }

    /// Réponse du moteur au lancement, ou à « lit-elle encore ? ».
    pub(super) fn on_aloud_result(&mut self, id: TabId, result: Result<String, String>, cx: &mut Context<Self>) {
        if !self.is_read_aloud(id) {
            return;
        }
        match result {
            Ok(answer) if answer == "false" => self.drop_reading(cx),
            Ok(_) => {},
            Err(error) => {
                log::warn!("lecture à voix haute : {error}");
                self.drop_reading(cx);
                self.show_toast("Cette page ne se laisse pas lire à voix haute.", None, cx);
            },
        }
    }

    /// Nouveau document dans l'onglet : si la lecture n'y est plus, elle est finie.
    /// (Un téléchargement commence aussi comme une navigation, sans quitter la page.)
    pub(super) fn aloud_on_load(&mut self, id: TabId) {
        if self.is_read_aloud(id) {
            self.request(Pending::Aloud(id), |request| ShellMsg::EvalJs { id, request, script: ACTIVE_SCRIPT.into() });
        }
    }

    /// Changement de page sans rechargement : le texte lu n'est plus là.
    pub(super) fn aloud_on_new_page(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.is_read_aloud(id) {
            self.aloud_command(Command::Stop);
            self.drop_reading(cx);
        }
    }

    fn drop_reading(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = self.aloud.reading.take() else { return };
        self.aloud.rect.set(None);
        self.sync_occlusion();
        if let Some(index) = self.index_of(reading.tab) {
            self.send_keep_awake(index);
        }
        cx.notify();
    }

    fn aloud_command(&mut self, command: Command) {
        let Some(id) = self.aloud.reading.as_ref().map(|reading| reading.tab) else { return };
        if self.index_of(id).is_some_and(|index| self.tabs[index].in_engine) {
            let script = command_script(&command);
            // Sans réponse attendue : la page annonce ce qui change.
            self.send(ShellMsg::EvalJs { id, request: 0, script });
        }
    }

    /// Message de la page ; faux s'il n'est pas de la lecture en cours.
    pub(super) fn on_aloud_message(&mut self, id: TabId, body: &str, cx: &mut Context<Self>) -> bool {
        let Some(reading) = self.aloud.reading.as_mut().filter(|reading| reading.tab == id) else { return false };
        let Some(message) = parse_message(body, &reading.token) else { return false };
        match message {
            AloudMessage::Progress { at, count, playing } => (reading.at, reading.count, reading.playing) = (at, count, playing),
            AloudMessage::Voices { lang, voices, used } => (reading.lang, reading.voices, reading.voice) = (lang, voices, used),
            AloudMessage::Ended(_) => self.drop_reading(cx),
            AloudMessage::Refused(reason) => {
                self.drop_reading(cx);
                let text = if reason == "voix" { "Aucune voix n'est installée sur cet ordinateur : elles s'ajoutent dans les réglages du système." } else { "Cette page n'a pas de texte à lire." };
                self.show_toast(text, None, cx);
            },
            AloudMessage::Failed(reason) => {
                log::warn!("lecture à voix haute interrompue : {reason}");
                self.drop_reading(cx);
                self.show_toast("La lecture à voix haute s'est interrompue. Essayez une autre voix.", None, cx);
            },
        }
        cx.notify();
        true
    }

    pub(super) fn aloud_menu_item(&self) -> MenuEntry {
        let tab = self.active_web_tab();
        let reading = tab.is_some_and(|tab| self.is_read_aloud(tab.id));
        MenuItem::new(if reading { "Arrêter la lecture à voix haute" } else { "Lire à voix haute" }, |this, _, cx| this.toggle_read_aloud(cx))
            .icon(Icon::Speak)
            .keys(self.key_label(Shortcut::ReadAloud))
            .enabled(tab.is_some() && self.native_ui)
            .into()
    }

    /// Vitesses, ou voix de la langue de la page.
    pub(super) fn aloud_menu(&self, menu: AloudMenu) -> Vec<MenuEntry> {
        let Some(reading) = self.aloud.reading.as_ref() else { return Vec::new() };
        match menu {
            AloudMenu::Rate => {
                let current = self.settings().read_aloud.rate;
                RATES
                    .iter()
                    .map(|&rate| {
                        MenuItem::new(rate_label(rate), move |this, _, cx| {
                            this.update_settings(cx, |s| s.read_aloud.rate = rate);
                            this.aloud_command(Command::Rate(rate));
                        })
                        .checked((rate - current).abs() < 0.01)
                        .into()
                    })
                    .collect()
            },
            AloudMenu::Voice => reading
                .voices
                .iter()
                .map(|voice| {
                    let (id, lang) = (voice.id.clone(), reading.lang.clone());
                    MenuItem::new(voice_label(&voice.name), move |this, _, cx| {
                        this.update_settings(cx, |s| drop(s.read_aloud.voices.insert(lang.clone(), id.clone())));
                        this.aloud_command(Command::Voice(id.clone()));
                    })
                    .checked(voice.id == reading.voice)
                    .shortcut(voice.lang.replace('_', "-"))
                    .into()
                })
                .collect(),
        }
    }

    /// Place occupée en bas de la fenêtre : les messages brefs se mettent au-dessus.
    pub(super) fn aloud_height(&self) -> f32 {
        if self.aloud.reading.is_some() { 60. } else { 0. }
    }

    pub(super) fn render_aloud(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.aloud.reading.as_ref()?.tab;
        // Onglet fermé, déchargé ou planté : sa voix s'est tue avec lui.
        let Some(index) = self.index_of(tab).filter(|index| self.tabs[*index].in_engine && self.tabs[*index].crashed.is_none()) else {
            self.drop_reading(cx);
            return None;
        };
        let theme = Theme::get(cx);
        let elsewhere = (index != self.active).then(|| host_of(&self.tabs[index].url).unwrap_or_else(|| self.tabs[index].display_title()));
        let rate = rate_label(self.settings().read_aloud.rate);
        let reading = self.aloud.reading.as_ref()?;
        let (playing, ready) = (reading.playing, reading.count > 0);
        let place = if ready { format!("{} / {}", reading.at + 1, reading.count) } else { "Préparation…".into() };
        let voice = reading.voices.iter().find(|voice| voice.id == reading.voice).map_or_else(|| "Voix".to_owned(), |voice| voice_label(&voice.name));
        let hover = theme.hover(theme.on_surface);
        let choice = |id: &'static str, text: String, tip: &'static str, menu: AloudMenu| {
            div()
                .id(id)
                .h(sp(32.))
                .max_w(sp(170.))
                .px(sp(10.))
                .flex()
                .items_center()
                .rounded_full()
                .label_large()
                .hover(move |style| style.bg(hover))
                .tooltip(tooltip(tip))
                .child(div().min_w_0().truncate().child(text))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    // Au-dessus de la barre.
                    let position = point(event.position().x, window.viewport_size().height - sp(80.));
                    this.toggle_overlay(OverlayKind::Aloud(menu), position, Anchor::BottomCenter, cx);
                }))
        };
        let step = |id: &'static str, glyph: Icon, tip: &'static str, command: Command| {
            icon_button(id, glyph, &theme)
                .tooltip(tooltip(tip))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| this.aloud_command(command.clone())))
        };
        let bar = div()
            .h(sp(48.))
            .px(sp(8.))
            .flex()
            .items_center()
            .gap(sp(2.))
            .children(elsewhere.map(|site| {
                div()
                    .id("aloud-tab")
                    .max_w(sp(160.))
                    .px(sp(8.))
                    .truncate()
                    .body_small()
                    .text_color(theme.primary)
                    .tooltip(tooltip("Aller à l'onglet lu"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.activate_id(tab, window, cx)))
                    .child(site)
            }))
            .child(step("aloud-previous", Icon::SkipPrevious, "Phrase précédente", Command::Previous))
            .child(step(
                "aloud-toggle",
                if playing { Icon::Pause } else { Icon::PlayArrow },
                if playing { "Pause" } else { "Reprendre" },
                Command::Toggle,
            ))
            .child(step("aloud-next", Icon::SkipNext, "Phrase suivante", Command::Next))
            .child(div().min_w(sp(72.)).px(sp(6.)).text_center().body_small().text_color(theme.on_surface_variant).child(place))
            .child(choice("aloud-rate", rate, "Vitesse", AloudMenu::Rate))
            .child(choice("aloud-voice", voice, "Voix", AloudMenu::Voice))
            .child(icon_button("aloud-close", Icon::Close, &theme).tooltip(tooltip("Arrêter la lecture")).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.aloud_command(Command::Stop);
                    this.drop_reading(cx);
                },
            )));
        let bar = self.floating(bar, self.aloud.rect.clone(), window, cx).rounded_full().bg(theme.surface_container_high);
        let size = window.viewport_size();
        Some(
            deferred(
                anchored()
                    .position(point(size.width / 2., size.height - sp(24.)))
                    .anchor(Anchor::BottomCenter)
                    .snap_to_window_with_margin(px(8.))
                    .child(bar),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_short() {
        assert_eq!(voice_label("Microsoft Denise Online (Natural) - French (France)"), "Denise Online (Natural)");
        assert_eq!(voice_label("Thomas"), "Thomas");
        assert_eq!((rate_label(1.0), rate_label(1.25)), ("1×".into(), "1,25×".into()));
    }
}
