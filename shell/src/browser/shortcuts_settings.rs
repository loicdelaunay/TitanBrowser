//! Réglages › Raccourcis clavier : un clic sur une combinaison, puis la
//! nouvelle au clavier. La table est commune aux moteurs
//! (`titanfox_ipc::shortcuts`).

use gpui::{ClickEvent, Context, Div, KeystrokeEvent, Subscription, Window, div, prelude::*, px};
use titanfox_ipc::shortcuts::{ACTIONS, Action, Chord, active_chords, set_chords};
use titanfox_ipc::{ShellMsg, Shortcut, shortcuts};

use super::settings_page::{Block, Row, SHORTCUTS_CATEGORY};
use super::{Browser, TabContent};
use crate::assets::Icon;
use crate::keys::{self, MAC};
use crate::omnibox::InternalPage;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{chip, icon_button, text_button, tooltip};

/// Combinaison en cours de frappe.
pub(super) struct Recording {
    action: &'static Action,
    /// Rang de la combinaison remplacée ; `None` : une de plus.
    index: Option<usize>,
    /// Combinaison déjà prise, et par qui : on demande avant de la prendre.
    taken: Option<(Chord, &'static Action)>,
    refusal: Option<&'static str>,
    _keys: Subscription,
}

impl Browser {
    /// Texte du raccourci d'une action, pour les menus.
    pub(super) fn key_label(&self, shortcut: Shortcut) -> Option<String> {
        keys::label(&self.settings().shortcuts, shortcut)
    }

    /// « Texte (Ctrl+T) », pour une infobulle.
    pub(super) fn with_keys(&self, text: &str, shortcut: Shortcut) -> String {
        self.key_label(shortcut).map_or_else(|| text.to_owned(), |keys| format!("{text} ({keys})"))
    }

    pub(super) fn send_shortcuts(&self) {
        self.send(ShellMsg::SetShortcuts { keys: shortcuts::keymap(&self.settings().shortcuts, MAC) });
    }

    /// Change des raccourcis : tout de suite dans l'interface et les pages.
    fn change_shortcuts(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut shortcuts::Overrides)) {
        self.recording = None;
        self.update_settings(cx, |settings| change(&mut settings.shortcuts));
        keys::install(&self.settings().shortcuts, cx);
        self.send_shortcuts();
    }

    fn record_shortcut(&mut self, action: &'static Action, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let (browser, own) = (cx.entity().downgrade(), window.window_handle());
        // Avant tout le monde : la frappe ne doit pas lancer l'action qu'elle a déjà.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == own {
                let _ = browser.update(cx, |this, cx| this.on_recorded_key(event, cx));
            }
        });
        // Un champ de texte garderait la frappe.
        window.focus(&self.focus_handle, cx);
        self.recording = Some(Recording { action, index, taken: None, refusal: None, _keys: keys });
        cx.notify();
    }

    fn on_recorded_key(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) {
        // Page quittée : la frappe est pour autre chose. (La recherche des
        // réglages montre aussi les raccourcis.)
        let shown = self.tabs[self.active].content == TabContent::Page(InternalPage::Settings)
            && (self.settings_category == SHORTCUTS_CATEGORY || !self.settings_search.read(cx).text().is_empty());
        let Some(recording) = self.recording.as_mut().filter(|_| shown) else {
            self.recording = None;
            return;
        };
        cx.stop_propagation();
        cx.notify();
        let chord = keys::chord(&event.keystroke, cx);
        let (action, index) = (recording.action, recording.index);
        match (chord.to_string().as_str(), index) {
            ("escape", _) => {
                self.recording = None;
                return;
            },
            ("backspace" | "delete", Some(index)) => return self.put_shortcut(action, Some(index), None, cx),
            _ => {},
        }
        recording.refusal = chord.refusal(MAC);
        recording.taken = None;
        if recording.refusal.is_some() {
            return;
        }
        let overrides = &self.settings.settings.shortcuts;
        let owner = shortcuts::keymap(overrides, MAC).get(&chord.to_string()).and_then(|shortcut| shortcuts::action_of(*shortcut));
        match owner.filter(|owner| owner.id != action.id) {
            Some(owner) => {
                if let Some(recording) = self.recording.as_mut() {
                    recording.taken = Some((chord, owner));
                }
            },
            None => self.put_shortcut(action, index, Some(chord), cx),
        }
    }

    /// Met `chord` au rang `index` (retiré si `None`), en le prenant à l'action
    /// qui l'avait.
    fn put_shortcut(&mut self, action: &'static Action, index: Option<usize>, chord: Option<Chord>, cx: &mut Context<Self>) {
        self.change_shortcuts(cx, |overrides| {
            let mut own = active_chords(action, overrides, MAC);
            match (index.filter(|index| *index < own.len()), chord.clone()) {
                (Some(index), Some(chord)) => own[index] = chord,
                (Some(index), None) => drop(own.remove(index)),
                (None, Some(chord)) => own.push(chord),
                (None, None) => {},
            }
            // Déjà parmi les siennes : une seule fois.
            let mut seen = Vec::new();
            own.retain(|known| !seen.contains(known) && {
                seen.push(known.clone());
                true
            });
            if let Some(chord) = &chord {
                free(overrides, action, chord);
            }
            set_chords(overrides, action, &own, MAC);
        });
    }

    /// Une action retrouve ses combinaisons d'origine, reprises à celles qui
    /// les auraient eues depuis.
    fn reset_shortcut(&mut self, action: &'static Action, cx: &mut Context<Self>) {
        self.change_shortcuts(cx, |overrides| {
            overrides.remove(action.id);
            for chord in action.defaults(MAC).iter().filter_map(|key| Chord::parse(key)) {
                free(overrides, action, &chord);
            }
        });
    }

    fn shortcut_row(&self, action: &'static Action, theme: &Theme, cx: &mut Context<Self>) -> Row {
        let overrides = &self.settings().shortcuts;
        let recording = self.recording.as_ref().filter(|recording| recording.action.id == action.id);
        let chords = active_chords(action, overrides, MAC);
        let waiting = "Tapez la combinaison…";
        let mut control = div().flex().flex_wrap().justify_end().items_center().gap(px(6.));
        for (index, chord) in chords.iter().enumerate() {
            let recorded = recording.is_some_and(|recording| recording.index == Some(index));
            control = control.child(
                chip((action.id, index), if recorded { waiting.into() } else { chord.label(MAC) }, recorded, theme)
                    .tooltip(tooltip("Cliquer pour changer"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.record_shortcut(action, Some(index), window, cx))),
            );
        }
        control = if recording.is_some_and(|recording| recording.index.is_none()) {
            control.child(chip((action.id, usize::MAX), waiting, true, theme))
        } else if chords.is_empty() {
            control.child(
                chip((action.id, usize::MAX), "Aucun", false, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.record_shortcut(action, None, window, cx))),
            )
        } else {
            control.child(
                icon_button((action.id, usize::MAX), Icon::Add, theme)
                    .tooltip(tooltip("Ajouter un raccourci"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.record_shortcut(action, None, window, cx))),
            )
        };
        control = control.child(if overrides.contains_key(action.id) {
            icon_button((action.id, usize::MAX - 1), Icon::Reset, theme)
                .tooltip(tooltip("Remettre d'origine"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.reset_shortcut(action, cx)))
                .into_any_element()
        } else {
            div().size(crate::theme::sp(36.)).into_any_element()
        });
        let help = recording.map(|recording| self.recording_help(recording, theme, cx));
        Row::new(action.label, "")
            .keywords("raccourci clavier touche combinaison")
            .control(div().flex().flex_col().items_end().gap(px(6.)).child(control).children(help))
    }

    /// Sous la combinaison en cours de frappe : quoi taper, ou ce qui bloque.
    fn recording_help(&self, recording: &Recording, theme: &Theme, cx: &mut Context<Self>) -> Div {
        if let Some((chord, owner)) = recording.taken.clone() {
            let (action, index) = (recording.action, recording.index);
            return div()
                .flex()
                .items_center()
                .gap(px(8.))
                .body_small()
                .px(px(10.))
                .rounded(shape::SMALL)
                .bg(theme.error_container)
                .text_color(theme.on_error_container)
                .child(format!("{} sert déjà à « {} ».", chord.label(MAC), owner.label))
                .child(
                    text_button("shortcut-take", "Remplacer", theme.on_error_container)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.put_shortcut(action, index, Some(chord.clone()), cx))),
                );
        }
        let line = div().w(px(360.)).text_right().body_small();
        match recording.refusal {
            Some(refusal) => line.text_color(theme.error).child(refusal),
            None => line.text_color(theme.on_surface_variant).child(if recording.index.is_some() {
                "Échap : annuler. Retour arrière : retirer ce raccourci."
            } else {
                "Échap : annuler."
            }),
        }
    }

    pub(super) fn shortcut_blocks(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Vec<Block> {
        let changed = !self.settings().shortcuts.is_empty();
        let reset = changed.then(|| {
            text_button("shortcuts-reset", "Tout remettre d'origine", theme.primary)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.change_shortcuts(cx, |overrides| overrides.clear())))
        });
        let mut blocks = vec![Block {
            id: "shortcuts",
            title: "Raccourcis clavier",
            rows: vec![
                Row::new(
                    "Changer un raccourci",
                    "Cliquez sur une combinaison, puis tapez la nouvelle. Les raccourcis valent dans l'interface comme dans les pages, sur cet appareil.",
                )
                .keywords("raccourci clavier touche combinaison personnaliser origine")
                .control(div().children(reset)),
            ],
            advanced: Vec::new(),
        }];
        // Bord à bord n'existe que sur Mac ; ⌘Q y est au menu de l'application.
        let other_system = if MAC { Shortcut::Quit } else { Shortcut::EdgeToEdge };
        for action in ACTIONS.iter().filter(|action| action.shortcut != other_system) {
            if blocks.last().is_none_or(|block| block.title != action.group) {
                blocks.push(Block { id: action.id, title: action.group, rows: Vec::new(), advanced: Vec::new() });
            }
            let row = self.shortcut_row(action, theme, cx);
            if let Some(block) = blocks.last_mut() {
                block.rows.push(row);
            }
        }
        blocks
    }
}

/// Retire `chord` à toute autre action que `keeper`.
fn free(overrides: &mut shortcuts::Overrides, keeper: &Action, chord: &Chord) {
    for other in ACTIONS.iter().filter(|other| other.id != keeper.id) {
        let mut chords = active_chords(other, overrides, MAC);
        let before = chords.len();
        chords.retain(|known| known != chord);
        if chords.len() != before {
            set_chords(overrides, other, &chords, MAC);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use titanfox_ipc::shortcuts::{Overrides, action_of};

    #[test]
    fn a_combination_taken_from_an_action_leaves_it() {
        let mut overrides = Overrides::new();
        let (reload, close) = (action_of(Shortcut::Reload).unwrap(), action_of(Shortcut::CloseTab).unwrap());
        let chord = active_chords(close, &overrides, MAC)[0].clone();
        free(&mut overrides, reload, &chord);
        assert!(!active_chords(close, &overrides, MAC).contains(&chord));
        assert_eq!(active_chords(close, &overrides, MAC).len(), close.defaults(MAC).len() - 1, "ses autres combinaisons restent");
        assert!(overrides.len() == 1);
    }
}
