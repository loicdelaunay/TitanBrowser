//! Souris et clavier : de vrais événements, comme si l'utilisateur agissait.

use std::time::Duration;

use serde_json::{Value, json};

use super::element::{Element, Point};
use super::fill;
use super::keyboard::{Key, combination};
use super::page::{Page, Stop};
use crate::ctx::{Ctx, Output, flag, text};

impl Page<'_> {
    fn mouse(&self, kind: &str, at: Point, pressed: bool, clicks: u32) -> Result<(), Stop> {
        let button = if kind == "mouseMoved" && !pressed { "none" } else { "left" };
        let params = json!({
            "type": kind, "x": at.x, "y": at.y, "button": button, "buttons": u32::from(pressed), "clickCount": clicks,
        });
        self.cdp(None, "Input.dispatchMouseEvent", params).map(|_| ())
    }

    pub fn click_at(&self, at: Point, clicks: u32) -> Result<(), Stop> {
        self.mouse("mouseMoved", at, false, 0)?;
        for click in 1..=clicks {
            self.mouse("mousePressed", at, true, click)?;
            self.mouse("mouseReleased", at, false, click)?;
        }
        Ok(())
    }

    fn key(&self, key: &Key, down: bool, modifiers: u32) -> Result<(), Stop> {
        self.cdp(None, "Input.dispatchKeyEvent", key.event(down, modifiers)).map(|_| ())
    }

    /// Presse des touches ensemble ; la dernière est la principale.
    pub fn press(&self, keys: &[Key]) -> Result<(), Stop> {
        let mut modifiers = 0;
        let mut held = 0;
        let mut result = Ok(());
        for key in keys {
            modifiers |= key.modifier();
            result = self.key(key, true, modifiers);
            if result.is_err() {
                break;
            }
            held += 1;
        }
        // Rien ne reste enfoncé, même après une erreur.
        for key in keys[..held].iter().rev() {
            modifiers &= !key.modifier();
            result = result.and(self.key(key, false, modifiers));
        }
        result
    }

    /// Tape un texte touche par touche ; les caractères absents du clavier
    /// sont saisis directement.
    pub fn type_keys(&self, text: &str) -> Result<(), Stop> {
        for letter in text.chars() {
            match Key::named(letter.encode_utf8(&mut [0; 4])) {
                Some(key) => self.press(&[key])?,
                None => self.insert(&letter.to_string())?,
            }
        }
        Ok(())
    }

    /// Saisit un texte d'un bloc, comme un collage.
    pub fn insert(&self, text: &str) -> Result<(), Stop> {
        self.cdp(None, "Input.insertText", json!({ "text": text })).map(|_| ())
    }

    /// Exécute une action de la souris ou du clavier sur la page, puis rend
    /// `done`, ou `interrupted` si elle a ouvert un dialogue.
    fn perform(&self, args: &Value, done: &str, interrupted: &str, action: impl FnOnce() -> Result<(), Stop>) -> Result<Output, String> {
        let (result, moved) = self.act(true, action)?;
        match result {
            Some(()) => self.reply(done).moved(moved).snapshot_if_asked(args).done(),
            None => self.reply(interrupted).done(),
        }
    }
}

/// Ajoute à une erreur l'élément qu'elle concerne.
pub fn about(uid: &str) -> impl Fn(Stop) -> Stop + '_ {
    move |stop| match stop {
        Stop::Failed(error) => Stop::Failed(format!("Failed to interact with the element with uid {uid}. {error}")),
        stop => stop,
    }
}

pub fn click(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = text(args, "uid")?;
    let double = flag(args, "dblClick") == Some(true);
    let page = Page::open(ctx, args)?;
    let element = page.element(uid).map_err(|stop| page.explain(stop))?;
    let (done, interrupted) = if double {
        ("Successfully double clicked on the element", "The element was double clicked and it opened a dialog.")
    } else {
        ("Successfully clicked on the element", "The element was clicked and it opened a dialog.")
    };
    page.perform(args, done, interrupted, || {
        // La liste ouverte d'un <select> n'est pas dans la page : l'option
        // est choisie directement.
        if !double && element.role == "option" && fill::choose_native_option(&element)? {
            return Ok(());
        }
        let point = element.reach(true).map_err(about(uid))?;
        page.click_at(point, if double { 2 } else { 1 })
    })
}

pub fn hover(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = text(args, "uid")?;
    let page = Page::open(ctx, args)?;
    let element = page.element(uid).map_err(|stop| page.explain(stop))?;
    page.perform(args, "Successfully hovered over the element", "The element was hovered and it opened a dialog.", || {
        let point = element.reach(false).map_err(about(uid))?;
        page.mouse("mouseMoved", point, false, 0)
    })
}

pub fn drag(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let (from_uid, to_uid) = (text(args, "from_uid")?, text(args, "to_uid")?);
    let page = Page::open(ctx, args)?;
    let element = |uid: &str| page.element(uid).map_err(|stop| page.explain(stop));
    let (from, to): (Element, Element) = (element(from_uid)?, element(to_uid)?);
    page.perform(args, "Successfully dragged an element", "The element was dragged and it opened a dialog.", || {
        let start = from.reach(false).map_err(about(from_uid))?;
        page.mouse("mouseMoved", start, false, 0)?;
        page.mouse("mousePressed", start, true, 1)?;
        // Un premier petit pas : le glisser commence avant que la page défile.
        page.mouse("mouseMoved", Point { x: start.x + 6., y: start.y + 6. }, true, 0)?;
        let end = to.reach(false).map_err(about(to_uid));
        let moved = end.and_then(|end| {
            for step in 1..=5 {
                let part = f64::from(step) / 5.;
                let between = Point { x: start.x + (end.x - start.x) * part, y: start.y + (end.y - start.y) * part };
                page.mouse("mouseMoved", between, true, 0)?;
            }
            // Immobile un instant, comme une main : la zone d'arrivée dit alors
            // si elle accepte ce qu'on lui apporte.
            page.sleep(Duration::from_millis(50))?;
            page.mouse("mouseMoved", end, true, 0)?;
            page.sleep(Duration::from_millis(50))?;
            Ok(end)
        });
        // Le bouton est relâché quoi qu'il arrive.
        let released = page.mouse("mouseReleased", *moved.as_ref().unwrap_or(&start), false, 1);
        moved.and(released)
    })
}

pub fn press_key(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let name = text(args, "key")?;
    let keys = combination(name)?;
    let page = Page::open(ctx, args)?;
    page.perform(args, &format!("Successfully pressed key: {name}"), &format!("Pressing the key {name} opened a dialog."), || page.press(&keys))
}

pub fn type_text(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let typed = text(args, "text")?;
    let submit = args.get("submitKey").and_then(Value::as_str).filter(|key| !key.is_empty());
    let keys = submit.map(combination).transpose()?;
    let page = Page::open(ctx, args)?;
    let shown = format!("\"{typed}{}\"", submit.map(|key| format!(" + {key}")).unwrap_or_default());
    page.perform(args, &format!("Typed text {shown}"), &format!("Typing text {shown} opened a dialog."), || {
        page.type_keys(typed)?;
        keys.as_ref().map_or(Ok(()), |keys| page.press(keys))
    })
}
