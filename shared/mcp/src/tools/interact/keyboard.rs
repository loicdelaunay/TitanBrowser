//! Les touches du clavier (disposition américaine, comme Puppeteer) et leur
//! description pour le protocole DevTools.

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    /// Valeur de `KeyboardEvent.key`, sans puis avec Maj.
    key: String,
    shifted: Option<String>,
    code: String,
    /// Code de touche de Windows.
    number: u32,
    /// 1 : gauche, 2 : droite, 3 : pavé numérique.
    location: u32,
    /// Texte saisi, s'il diffère de `key`.
    text: Option<&'static str>,
}

/// Touches qui ne saisissent rien : nom, valeur, code et position.
const NAMED: &[(&str, &str, u32, u32)] = &[
    ("Cancel", "Cancel", 3, 0),
    ("Help", "Help", 6, 0),
    ("Backspace", "Backspace", 8, 0),
    ("Tab", "Tab", 9, 0),
    ("Clear", "Clear", 12, 0),
    ("ShiftLeft", "Shift", 16, 1),
    ("ShiftRight", "Shift", 16, 2),
    ("ControlLeft", "Control", 17, 1),
    ("ControlRight", "Control", 17, 2),
    ("AltLeft", "Alt", 18, 1),
    ("AltRight", "Alt", 18, 2),
    ("Pause", "Pause", 19, 0),
    ("CapsLock", "CapsLock", 20, 0),
    ("Escape", "Escape", 27, 0),
    ("Convert", "Convert", 28, 0),
    ("NonConvert", "NonConvert", 29, 0),
    ("PageUp", "PageUp", 33, 0),
    ("PageDown", "PageDown", 34, 0),
    ("End", "End", 35, 0),
    ("Home", "Home", 36, 0),
    ("ArrowLeft", "ArrowLeft", 37, 0),
    ("ArrowUp", "ArrowUp", 38, 0),
    ("ArrowRight", "ArrowRight", 39, 0),
    ("ArrowDown", "ArrowDown", 40, 0),
    ("Select", "Select", 41, 0),
    ("PrintScreen", "PrintScreen", 44, 0),
    ("Insert", "Insert", 45, 0),
    ("Delete", "Delete", 46, 0),
    ("MetaLeft", "Meta", 91, 1),
    ("MetaRight", "Meta", 92, 2),
    ("ContextMenu", "ContextMenu", 93, 0),
    ("NumLock", "NumLock", 144, 0),
    ("ScrollLock", "ScrollLock", 145, 0),
    ("AudioVolumeMute", "AudioVolumeMute", 173, 0),
    ("AudioVolumeDown", "AudioVolumeDown", 174, 0),
    ("AudioVolumeUp", "AudioVolumeUp", 175, 0),
    ("MediaTrackNext", "MediaTrackNext", 176, 0),
    ("MediaTrackPrevious", "MediaTrackPrevious", 177, 0),
    ("MediaStop", "MediaStop", 178, 0),
    ("MediaPlayPause", "MediaPlayPause", 179, 0),
    ("AltGraph", "AltGraph", 225, 0),
];

/// Autres noms admis.
const ALIASES: &[(&str, &str)] = &[
    ("Shift", "ShiftLeft"),
    ("Control", "ControlLeft"),
    ("Ctrl", "ControlLeft"),
    ("Alt", "AltLeft"),
    ("Meta", "MetaLeft"),
    ("Cmd", "MetaLeft"),
    ("Esc", "Escape"),
    ("\r", "Enter"),
    ("\n", "Enter"),
    (" ", "Space"),
];

/// Signes : touche, sans puis avec Maj, code.
const SIGNS: &[(&str, char, char, u32)] = &[
    ("Digit0", '0', ')', 48),
    ("Digit1", '1', '!', 49),
    ("Digit2", '2', '@', 50),
    ("Digit3", '3', '#', 51),
    ("Digit4", '4', '$', 52),
    ("Digit5", '5', '%', 53),
    ("Digit6", '6', '^', 54),
    ("Digit7", '7', '&', 55),
    ("Digit8", '8', '*', 56),
    ("Digit9", '9', '(', 57),
    ("Semicolon", ';', ':', 186),
    ("Equal", '=', '+', 187),
    ("Comma", ',', '<', 188),
    ("Minus", '-', '_', 189),
    ("Period", '.', '>', 190),
    ("Slash", '/', '?', 191),
    ("Backquote", '`', '~', 192),
    ("BracketLeft", '[', '{', 219),
    ("Backslash", '\\', '|', 220),
    ("BracketRight", ']', '}', 221),
    ("Quote", '\'', '"', 222),
];

/// Pavé numérique, verrouillage actif.
const PAD: &[(&str, &str, u32)] = &[
    ("NumpadMultiply", "*", 106),
    ("NumpadAdd", "+", 107),
    ("NumpadSubtract", "-", 109),
    ("NumpadDecimal", ".", 110),
    ("NumpadDivide", "/", 111),
    ("NumpadEqual", "=", 187),
];

impl Key {
    fn new(code: &str, key: impl Into<String>, number: u32) -> Self {
        Self { key: key.into(), shifted: None, code: code.into(), number, location: 0, text: None }
    }

    /// Touche désignée par son nom (`Enter`, `KeyA`…) ou par son caractère.
    pub fn named(name: &str) -> Option<Self> {
        let name = ALIASES.iter().find(|alias| alias.0 == name).map_or(name, |alias| alias.1);
        if let Some(&(code, key, number, location)) = NAMED.iter().find(|named| named.0 == name) {
            return Some(Self { location, ..Self::new(code, key, number) });
        }
        match name {
            "Enter" => return Some(Self { text: Some("\r"), ..Self::new("Enter", "Enter", 13) }),
            "NumpadEnter" => return Some(Self { text: Some("\r"), location: 3, ..Self::new("NumpadEnter", "Enter", 13) }),
            "Space" => return Some(Self::new("Space", " ", 32)),
            _ => {},
        }
        if let Some(&(code, key, number)) = PAD.iter().find(|pad| pad.0 == name) {
            return Some(Self { location: 3, ..Self::new(code, key, number) });
        }
        if let Some(digit) = name.strip_prefix("Numpad").and_then(|digit| digit.parse::<u32>().ok()).filter(|digit| *digit < 10) {
            return Some(Self { location: 3, ..Self::new(name, digit.to_string(), 96 + digit) });
        }
        if let Some(number) = name.strip_prefix('F').and_then(|number| number.parse::<u32>().ok()).filter(|number| (1..=24).contains(number)) {
            return Some(Self::new(name, name, 111 + number));
        }
        let mut letters = name.strip_prefix("Key").filter(|letter| letter.len() == 1).unwrap_or(name).chars();
        if let (Some(letter), None) = (letters.next(), letters.next())
            && letter.is_ascii_alphabetic()
        {
            let upper = letter.to_ascii_uppercase();
            let key = if name.len() > 1 { letter.to_ascii_lowercase() } else { letter };
            return Some(Self { shifted: Some(upper.into()), ..Self::new(&format!("Key{upper}"), key, upper.into()) });
        }
        SIGNS.iter().find_map(|&(code, plain, shifted, number)| {
            if name == code || name == plain.to_string() {
                Some(Self { shifted: Some(shifted.into()), ..Self::new(code, plain, number) })
            } else {
                (name == shifted.to_string()).then(|| Self::new(code, shifted, number))
            }
        })
    }

    /// Bit de la touche dans `modifiers`, si c'en est une.
    pub fn modifier(&self) -> u32 {
        match self.key.as_str() {
            "Alt" => 1,
            "Control" => 2,
            "Meta" => 4,
            "Shift" => 8,
            _ => 0,
        }
    }

    /// Paramètres de `Input.dispatchKeyEvent`.
    pub fn event(&self, down: bool, modifiers: u32) -> Value {
        let shift = modifiers & 8 != 0;
        let key = self.shifted.as_ref().filter(|_| shift).unwrap_or(&self.key);
        // Avec Control, Alt ou Meta, c'est un raccourci : rien n'est saisi.
        let text = match self.text {
            _ if modifiers & !8 != 0 => "",
            Some(text) => text,
            None if key.chars().count() == 1 => key,
            None => "",
        };
        let kind = match (down, text.is_empty()) {
            (false, _) => "keyUp",
            (true, true) => "rawKeyDown",
            (true, false) => "keyDown",
        };
        let mut event = json!({
            "type": kind,
            "modifiers": modifiers,
            "windowsVirtualKeyCode": self.number,
            "nativeVirtualKeyCode": self.number,
            "code": self.code,
            "key": key,
            "location": self.location,
            "isKeypad": self.location == 3,
        });
        if down && !text.is_empty() {
            event["text"] = json!(text);
            event["unmodifiedText"] = json!(text);
        }
        event
    }
}

/// Lit une combinaison : les touches dans l'ordre, la principale en dernier.
pub fn combination(input: &str) -> Result<Vec<Key>, String> {
    let mut names = vec![String::new()];
    for letter in input.chars() {
        match names.last_mut() {
            // « + » sépare deux touches, sauf quand c'est la touche (« Control++ »).
            Some(name) if letter == '+' && !name.is_empty() => names.push(String::new()),
            Some(name) => name.push(letter),
            None => {},
        }
    }
    names.retain(|name| !name.is_empty());
    let keys = names
        .iter()
        .map(|name| {
            Key::named(name)
                .ok_or_else(|| format!("{name} is invalid. Use a character or a key name such as Enter, Tab, Escape, ArrowDown, F5, Control"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if keys.is_empty() {
        return Err(format!("Key {input} could not be parsed."));
    }
    if keys.iter().enumerate().any(|(index, key)| keys[..index].contains(key)) {
        return Err(format!("Key {input} contains duplicate keys."));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(input: &str) -> Vec<String> {
        combination(input).unwrap().into_iter().map(|key| key.code).collect()
    }

    #[test]
    fn combinations_are_read() {
        assert_eq!(codes("Enter"), ["Enter"]);
        assert_eq!(codes("Control+Shift+R"), ["ControlLeft", "ShiftLeft", "KeyR"]);
        assert_eq!(codes("Control++"), ["ControlLeft", "Equal"]);
        assert_eq!(codes("+"), ["Equal"]);
        assert_eq!(codes("F12"), ["F12"]);
        assert!(combination("Entrée").is_err() && combination("").is_err() && combination("a+a").is_err());
    }

    #[test]
    fn shortcuts_type_nothing() {
        let a = Key::named("a").unwrap();
        assert_eq!(a.event(true, 0)["text"], "a");
        assert_eq!(a.event(true, 8)["text"], "A");
        let shortcut = a.event(true, 2);
        assert!(shortcut.get("text").is_none() && shortcut["type"] == "rawKeyDown");
        assert_eq!(Key::named("Enter").unwrap().event(true, 0)["text"], "\r");
    }
}
