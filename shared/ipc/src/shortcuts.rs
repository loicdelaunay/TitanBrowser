//! Table unique des raccourcis clavier. L'interface (GPUI), WebView2, WebKit
//! et Servo la consultent tous : une combinaison fait la même chose que le
//! clavier soit dans la page ou dans l'interface.
//!
//! Une combinaison s'écrit comme pour GPUI, dans cet ordre : « ctrl-alt-shift-cmd-touche ».
//! Avec Maj, une touche qui n'est pas une lettre s'écrit par le signe qu'elle
//! donne, sans « shift- » (« ctrl-+ », « cmd-} ») : seul ce signe est commun
//! aux trois moteurs. Un chiffre désigne sa touche, même en AZERTY.

use std::collections::BTreeMap;
use std::fmt;

use crate::Shortcut;

/// Combinaison → ce qu'elle fait.
pub type Keymap = BTreeMap<String, Shortcut>;
/// Raccourcis changés par l'utilisateur : identifiant de l'action →
/// combinaisons (aucune : action sans raccourci).
pub type Overrides = BTreeMap<String, Vec<String>>;

/// Action qui peut avoir un raccourci.
#[derive(Debug)]
pub struct Action {
    /// Nom stable, écrit dans les réglages.
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub shortcut: Shortcut,
    keys: &'static [&'static str],
    mac_keys: &'static [&'static str],
}

impl Action {
    /// Combinaisons d'origine sur ce système.
    pub fn defaults(&self, mac: bool) -> &'static [&'static str] {
        if mac { self.mac_keys } else { self.keys }
    }
}

const TABS: &str = "Onglets et fenêtres";
const NAVIGATION: &str = "Navigation";
const PAGE: &str = "Page";
const LIBRARY: &str = "Marque-pages, historique et téléchargements";
const APP: &str = "TitanFox";

const fn action(
    group: &'static str,
    id: &'static str,
    label: &'static str,
    shortcut: Shortcut,
    keys: &'static [&'static str],
    mac_keys: &'static [&'static str],
) -> Action {
    Action { id, label, group, shortcut, keys, mac_keys }
}

/// Toutes les actions, dans l'ordre des réglages.
pub static ACTIONS: &[Action] = &[
    action(TABS, "new_tab", "Nouvel onglet", Shortcut::NewTab, &["ctrl-t"], &["cmd-t"]),
    action(TABS, "close_tab", "Fermer l'onglet", Shortcut::CloseTab, &["ctrl-w", "ctrl-f4"], &["cmd-w"]),
    action(TABS, "reopen_closed_tab", "Rouvrir l'onglet fermé", Shortcut::ReopenClosedTab, &["ctrl-shift-t"], &["shift-cmd-t"]),
    action(TABS, "next_tab", "Onglet suivant", Shortcut::NextTab, &["ctrl-tab", "ctrl-pagedown"], &["ctrl-tab", "cmd-}", "ctrl-pagedown"]),
    action(TABS, "previous_tab", "Onglet précédent", Shortcut::PreviousTab, &["ctrl-shift-tab", "ctrl-pageup"], &["ctrl-shift-tab", "cmd-{", "ctrl-pageup"]),
    action(TABS, "new_private_window", "Nouvelle fenêtre privée", Shortcut::NewPrivateWindow, &["ctrl-shift-n"], &["shift-cmd-n"]),
    action(TABS, "select_tab_1", "Aller à l'onglet 1", Shortcut::SelectTab(0), &["ctrl-1"], &["cmd-1"]),
    action(TABS, "select_tab_2", "Aller à l'onglet 2", Shortcut::SelectTab(1), &["ctrl-2"], &["cmd-2"]),
    action(TABS, "select_tab_3", "Aller à l'onglet 3", Shortcut::SelectTab(2), &["ctrl-3"], &["cmd-3"]),
    action(TABS, "select_tab_4", "Aller à l'onglet 4", Shortcut::SelectTab(3), &["ctrl-4"], &["cmd-4"]),
    action(TABS, "select_tab_5", "Aller à l'onglet 5", Shortcut::SelectTab(4), &["ctrl-5"], &["cmd-5"]),
    action(TABS, "select_tab_6", "Aller à l'onglet 6", Shortcut::SelectTab(5), &["ctrl-6"], &["cmd-6"]),
    action(TABS, "select_tab_7", "Aller à l'onglet 7", Shortcut::SelectTab(6), &["ctrl-7"], &["cmd-7"]),
    action(TABS, "select_tab_8", "Aller à l'onglet 8", Shortcut::SelectTab(7), &["ctrl-8"], &["cmd-8"]),
    action(TABS, "select_last_tab", "Aller au dernier onglet", Shortcut::SelectTab(u8::MAX), &["ctrl-9"], &["cmd-9"]),
    action(NAVIGATION, "focus_address_bar", "Aller à la barre d'adresse", Shortcut::FocusAddressBar, &["ctrl-l", "alt-d", "f6"], &["cmd-l", "f6"]),
    action(NAVIGATION, "back", "Page précédente", Shortcut::Back, &["alt-left"], &["cmd-["]),
    action(NAVIGATION, "forward", "Page suivante", Shortcut::Forward, &["alt-right"], &["cmd-]"]),
    action(NAVIGATION, "reload", "Actualiser", Shortcut::Reload, &["ctrl-r", "f5"], &["cmd-r", "f5"]),
    action(NAVIGATION, "hard_reload", "Actualiser sans le cache", Shortcut::HardReload, &["ctrl-shift-r", "ctrl-f5", "shift-f5"], &["shift-cmd-r", "shift-f5"]),
    action(NAVIGATION, "open_file", "Ouvrir un fichier", Shortcut::OpenFile, &["ctrl-o"], &["cmd-o"]),
    action(PAGE, "find", "Rechercher dans la page", Shortcut::Find, &["ctrl-f"], &["cmd-f"]),
    action(PAGE, "find_next", "Résultat suivant", Shortcut::FindNext, &["f3"], &["cmd-g", "f3"]),
    action(PAGE, "find_previous", "Résultat précédent", Shortcut::FindPrevious, &["shift-f3"], &["shift-cmd-g", "shift-f3"]),
    action(PAGE, "zoom_in", "Agrandir la page", Shortcut::ZoomIn, &["ctrl-+", "ctrl-="], &["cmd-+", "cmd-="]),
    action(PAGE, "zoom_out", "Réduire la page", Shortcut::ZoomOut, &["ctrl--"], &["cmd--"]),
    action(PAGE, "zoom_reset", "Taille d'origine de la page", Shortcut::ZoomReset, &["ctrl-0"], &["cmd-0"]),
    action(PAGE, "print", "Imprimer", Shortcut::Print, &["ctrl-p"], &["cmd-p"]),
    action(PAGE, "save_page", "Enregistrer la page", Shortcut::SavePage, &["ctrl-s"], &["cmd-s"]),
    action(PAGE, "reader_mode", "Mode lecture", Shortcut::ReaderMode, &["f9"], &["f9"]),
    action(PAGE, "read_aloud", "Lire la page à voix haute", Shortcut::ReadAloud, &[], &[]),
    action(LIBRARY, "toggle_bookmark", "Ajouter la page aux favoris", Shortcut::ToggleBookmark, &["ctrl-d"], &["cmd-d"]),
    action(LIBRARY, "show_bookmarks", "Tous les marque-pages", Shortcut::ShowBookmarks, &["ctrl-shift-o"], &["shift-cmd-o"]),
    action(LIBRARY, "toggle_bookmarks_bar", "Afficher ou masquer la barre de favoris", Shortcut::ToggleBookmarksBar, &["ctrl-shift-b"], &["shift-cmd-b"]),
    action(LIBRARY, "read_later", "Lire la page plus tard", Shortcut::ReadLater, &[], &[]),
    action(LIBRARY, "show_reading_list", "Liste de lecture", Shortcut::ShowReadingList, &[], &[]),
    action(LIBRARY, "show_history", "Historique", Shortcut::ShowHistory, &["ctrl-h"], &["cmd-y"]),
    action(LIBRARY, "show_downloads", "Téléchargements", Shortcut::ShowDownloads, &["ctrl-j"], &["cmd-j", "shift-cmd-j"]),
    action(APP, "fullscreen", "Plein écran", Shortcut::Fullscreen, &["f11"], &["f11"]),
    action(APP, "edge_to_edge", "Bord à bord (Mac)", Shortcut::EdgeToEdge, &[], &["ctrl-cmd-e"]),
    action(APP, "show_settings", "Réglages", Shortcut::ShowSettings, &["ctrl-,"], &["cmd-,"]),
    action(APP, "dev_tools", "Outils de développement", Shortcut::DevTools, &["f12", "ctrl-shift-i"], &["f12", "alt-cmd-i", "shift-cmd-i"]),
    action(APP, "quit", "Quitter TitanFox", Shortcut::Quit, &["ctrl-shift-q"], &[]),
];

/// Action de ce raccourci.
pub fn action_of(shortcut: Shortcut) -> Option<&'static Action> {
    ACTIONS.iter().find(|action| action.shortcut == shortcut)
}

/// Une combinaison de touches.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Commande (Mac), touche Windows ailleurs.
    pub cmd: bool,
    /// En minuscules : « t », « 1 », « + », « tab », « f5 »…
    pub key: String,
}

impl Chord {
    /// Forme commune aux moteurs (voir le début du module).
    pub fn normalized(mut self) -> Self {
        self.key = self.key.to_lowercase();
        if self.is_character() && !self.key.chars().all(char::is_alphabetic) {
            self.shift = false;
        }
        self
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut chord = Self::default();
        let mut rest = text.trim();
        loop {
            let (word, after) = match rest.split_once('-') {
                // « ctrl-- » : la touche est le tiret lui-même.
                Some((word, after)) if !word.is_empty() && !after.is_empty() => (word, after),
                _ => break,
            };
            match word {
                "ctrl" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                "cmd" => chord.cmd = true,
                _ => return None,
            }
            rest = after;
        }
        let named = NAMED.iter().any(|(name, ..)| *name == rest) || function_key(rest).is_some();
        if !named && rest.chars().count() != 1 {
            return None;
        }
        chord.key = rest.to_owned();
        Some(chord.normalized())
    }

    /// La touche écrit-elle un caractère ?
    fn is_character(&self) -> bool {
        self.key.chars().count() == 1
    }

    /// Texte affiché : « Ctrl+Maj+T » ou « ⇧⌘T ».
    pub fn label(&self, mac: bool) -> String {
        let key = match NAMED.iter().find(|(name, ..)| *name == self.key) {
            Some((_, label, mac_label)) => if mac { *mac_label } else { *label }.to_owned(),
            None => self.key.to_uppercase(),
        };
        if mac {
            let signs = [(self.ctrl, "⌃"), (self.alt, "⌥"), (self.shift, "⇧"), (self.cmd, "⌘")];
            return signs.iter().filter(|(held, _)| *held).map(|(_, sign)| *sign).collect::<String>() + &key;
        }
        let names = [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Maj+"), (self.cmd, "Win+")];
        names.iter().filter(|(held, _)| *held).map(|(_, name)| *name).collect::<String>() + &key
    }

    /// Pourquoi cette combinaison ne peut pas servir de raccourci.
    pub fn refusal(&self, mac: bool) -> Option<&'static str> {
        let key = self.key.as_str();
        let written = self.to_string();
        let system = if mac { MAC_SYSTEM } else { WINDOWS_SYSTEM };
        if system.contains(&written.as_str()) || (!mac && self.cmd) {
            return Some("Cette combinaison est réservée au système.");
        }
        if key == "escape" {
            return Some("Échap sert à fermer ce qui est ouvert.");
        }
        let function = function_key(key).is_some();
        if !(self.ctrl || self.alt || self.cmd || function) {
            return Some(if mac { "Ajoutez ⌘ ou ⌃, ou choisissez une touche de fonction (F1, F2…)." } else { "Ajoutez Ctrl ou Alt, ou choisissez une touche de fonction (F1, F2…)." });
        }
        if function {
            return None;
        }
        if mac && self.alt && !self.ctrl && !self.cmd {
            return Some("Sur Mac, ⌥ sert à écrire des caractères et à se déplacer dans le texte.");
        }
        if !mac && self.ctrl && self.alt {
            return Some("Ctrl+Alt équivaut à AltGr, qui sert à écrire des caractères.");
        }
        let primary = if mac { self.cmd && !self.ctrl } else { self.ctrl };
        let editing = primary && !self.alt && {
            let moving = ["left", "right", "up", "down", "home", "end", "backspace", "delete", "insert", "enter", "space"].contains(&key);
            let letters: &[&str] = match (self.shift, mac) {
                (false, true) => &["a", "c", "v", "x", "z"],
                (false, false) => &["a", "c", "v", "x", "y", "z"],
                (true, _) => &["v", "z"],
            };
            moving || letters.contains(&key)
        };
        // Sur Mac, ⌃ sert aussi à se déplacer dans le texte (⌃A, ⌃E, ⌃K…).
        let emacs = mac && self.ctrl && !self.cmd && !self.alt && !self.shift && ["a", "b", "d", "e", "f", "h", "k", "n", "o", "p", "t", "v", "y"].contains(&key);
        (editing || emacs).then_some("Cette combinaison sert à la saisie du texte (copier, coller, se déplacer…).")
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [(self.ctrl, "ctrl-"), (self.alt, "alt-"), (self.shift, "shift-"), (self.cmd, "cmd-")] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

/// Touches qui ont un nom : celui de GPUI, puis ce qui s'affiche sous Windows et sur Mac.
const NAMED: &[(&str, &str, &str)] = &[
    ("tab", "Tab", "⇥"),
    ("space", "Espace", "Espace"),
    ("enter", "Entrée", "↩"),
    ("backspace", "Retour arrière", "⌫"),
    ("delete", "Suppr", "⌦"),
    ("insert", "Inser", "Inser"),
    ("escape", "Échap", "⎋"),
    ("left", "←", "←"),
    ("right", "→", "→"),
    ("up", "↑", "↑"),
    ("down", "↓", "↓"),
    ("home", "Début", "↖"),
    ("end", "Fin", "↘"),
    ("pageup", "Page préc.", "⇞"),
    ("pagedown", "Page suiv.", "⇟"),
];

const WINDOWS_SYSTEM: &[&str] = &["alt-f4", "alt-tab", "alt-shift-tab", "alt-space", "alt-escape", "alt-shift-escape", "ctrl-escape", "ctrl-shift-escape", "ctrl-alt-delete", "ctrl-alt-tab"];
const MAC_SYSTEM: &[&str] = &[
    "cmd-q", "shift-cmd-q", "ctrl-cmd-q", "alt-cmd-q", "cmd-h", "alt-cmd-h", "cmd-m", "alt-cmd-m", "cmd-tab", "shift-cmd-tab", "cmd-space",
    "alt-cmd-space", "ctrl-space", "ctrl-cmd-space", "cmd-`", "cmd-~", "cmd-f5", "alt-cmd-escape", "ctrl-cmd-f", "ctrl-up", "ctrl-down",
    "ctrl-left", "ctrl-right",
    // Captures d'écran (⇧⌘3, 4 et 5, en QWERTY puis en AZERTY).
    "cmd-#", "cmd-$", "cmd-%",
];

/// Rang d'une touche de fonction : 5 pour « f5 ».
fn function_key(key: &str) -> Option<u8> {
    key.strip_prefix('f')?.parse().ok().filter(|rank| (1..=24).contains(rank))
}

/// Combinaisons en vigueur. Celles de l'utilisateur passent d'abord : une
/// combinaison qu'il a prise à une autre action ne lui revient pas.
pub fn keymap(overrides: &Overrides, mac: bool) -> Keymap {
    let mut keymap = Keymap::new();
    for changed in [true, false] {
        for action in ACTIONS.iter().filter(|action| overrides.contains_key(action.id) == changed) {
            for chord in chords(action, overrides, mac) {
                keymap.entry(chord.to_string()).or_insert(action.shortcut);
            }
        }
    }
    keymap
}

/// Combinaisons d'une action, sans tenir compte des autres.
fn chords(action: &Action, overrides: &Overrides, mac: bool) -> Vec<Chord> {
    match overrides.get(action.id) {
        // Écrites à la main ou venues d'une autre version : revérifiées.
        Some(keys) => keys.iter().filter_map(|key| Chord::parse(key)).filter(|chord| chord.refusal(mac).is_none()).collect(),
        None => action.defaults(mac).iter().filter_map(|key| Chord::parse(key)).collect(),
    }
}

/// Combinaisons qui déclenchent vraiment `action`, la principale d'abord.
pub fn active_chords(action: &Action, overrides: &Overrides, mac: bool) -> Vec<Chord> {
    let keymap = keymap(overrides, mac);
    chords(action, overrides, mac).into_iter().filter(|chord| keymap.get(&chord.to_string()) == Some(&action.shortcut)).collect()
}

/// Remplace les combinaisons d'une action ; revenue à celles d'origine, elle
/// n'est plus retenue.
pub fn set_chords(overrides: &mut Overrides, action: &Action, chords: &[Chord], mac: bool) {
    let keys: Vec<String> = chords.iter().map(Chord::to_string).collect();
    let same = keys == action.defaults(mac).iter().filter_map(|key| Chord::parse(key)).map(|chord| chord.to_string()).collect::<Vec<_>>();
    if same {
        overrides.remove(action.id);
    } else {
        overrides.insert(action.id.to_owned(), keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shortcuts_are_valid_and_unique() {
        for mac in [false, true] {
            let mut seen = BTreeMap::new();
            for action in ACTIONS {
                for key in action.defaults(mac) {
                    let chord = Chord::parse(key).unwrap_or_else(|| panic!("{key}"));
                    assert_eq!(chord.to_string(), *key, "forme habituelle");
                    assert_eq!(chord.refusal(mac), None, "{key}");
                    assert_eq!(seen.insert(*key, action.id), None, "{key} sert deux fois");
                }
            }
            assert_eq!(keymap(&Overrides::new(), mac).len(), seen.len());
        }
        let mut ids: Vec<_> = ACTIONS.iter().map(|action| action.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ACTIONS.len());
    }

    #[test]
    fn chords_are_written_one_way() {
        let written = |text: &str| Chord::parse(text).map(|chord| chord.to_string());
        assert_eq!(written("cmd-shift-T").as_deref(), Some("shift-cmd-t"));
        assert_eq!(written("ctrl--").as_deref(), Some("ctrl--"));
        assert_eq!(written("ctrl-shift-+").as_deref(), Some("ctrl-+"), "le signe dit déjà Maj");
        assert_eq!(written("shift-f5").as_deref(), Some("shift-f5"));
        for bad in ["", "ctrl-", "hyper-t", "ctrl-touche", "f25", "ctrl-t-u"] {
            assert_eq!(written(bad), None, "{bad}");
        }
        let chord = Chord::parse("ctrl-shift-tab").unwrap();
        assert_eq!((chord.label(false), chord.label(true)), ("Ctrl+Maj+Tab".into(), "⌃⇧⇥".into()));
        assert_eq!(Chord::parse("shift-cmd-n").unwrap().label(true), "⇧⌘N");
    }

    #[test]
    fn typing_and_the_system_keep_their_keys() {
        let refused = |key: &str, mac| Chord::parse(key).unwrap().refusal(mac).is_some();
        for key in ["t", "shift-t", "1", "tab", "escape", "ctrl-escape", "ctrl-c", "ctrl-v", "ctrl-shift-v", "ctrl-z", "ctrl-y", "ctrl-left", "ctrl-enter", "ctrl-alt-e", "alt-f4", "alt-tab", "cmd-t"] {
            assert!(refused(key, false), "{key}");
        }
        for key in ["ctrl-t", "alt-t", "alt-left", "f2", "shift-f2", "ctrl-shift-c", "ctrl-alt-f2", "ctrl-é"] {
            assert!(!refused(key, false), "{key}");
        }
        for key in ["cmd-c", "cmd-q", "cmd-h", "cmd-left", "alt-e", "alt-left", "ctrl-a", "cmd-space", "e"] {
            assert!(refused(key, true), "{key}");
        }
        for key in ["cmd-t", "cmd-y", "alt-cmd-e", "ctrl-cmd-e", "ctrl-tab", "shift-cmd-c"] {
            assert!(!refused(key, true), "{key}");
        }
    }

    #[test]
    fn the_user_wins_over_the_defaults() {
        let mut overrides = Overrides::new();
        let (reload, print) = (action_of(Shortcut::Reload).unwrap(), action_of(Shortcut::Print).unwrap());
        // Ctrl+P, pris à l'impression par l'actualisation.
        set_chords(&mut overrides, reload, &[Chord::parse("ctrl-p").unwrap()], false);
        let map = keymap(&overrides, false);
        assert_eq!(map.get("ctrl-p"), Some(&Shortcut::Reload));
        assert_eq!((map.get("ctrl-r"), map.get("f5")), (None, None), "les anciennes sont libres");
        assert!(active_chords(print, &overrides, false).is_empty());
        // Action sans raccourci, puis remise à l'origine.
        set_chords(&mut overrides, reload, &[], false);
        assert!(active_chords(reload, &overrides, false).is_empty());
        let defaults: Vec<Chord> = reload.defaults(false).iter().filter_map(|key| Chord::parse(key)).collect();
        set_chords(&mut overrides, reload, &defaults, false);
        assert!(overrides.is_empty());
    }

    #[test]
    fn damaged_settings_are_ignored() {
        let overrides = Overrides::from([("find".into(), vec!["ctrl-c".into(), "n'importe quoi".into(), "ctrl-k".into()]), ("inconnue".into(), vec!["ctrl-t".into()])]);
        let map = keymap(&overrides, false);
        assert_eq!((map.get("ctrl-c"), map.get("ctrl-k"), map.get("ctrl-t")), (None, Some(&Shortcut::Find), Some(&Shortcut::NewTab)));
        // La table voyage en JSON jusqu'aux moteurs.
        let text = serde_json::to_string(&map).unwrap();
        assert_eq!(serde_json::from_str::<Keymap>(&text).unwrap(), map);
    }
}
