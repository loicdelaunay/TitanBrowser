//! Remplir des champs et envoyer des fichiers.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::element::Element;
use super::input::about;
use super::keyboard::Key;
use super::page::{Page, Stop};
use crate::ctx::{Ctx, Output, lock, text};

/// Au-delà, un texte est saisi d'un bloc et non touche par touche.
const TYPED: usize = 100;

/// Remplit ce qui se fait sans clavier, et dit sinon comment continuer :
/// « done », « click », « type », ou une erreur.
const FILL: &str = r##"function(value) {
  const announce = element => ["input", "change"].forEach(type => element.dispatchEvent(new Event(type, { bubbles: true, composed: true })));
  const role = this.getAttribute("role");
  const picked = ["date", "datetime-local", "month", "week", "time", "color", "range", "hidden"];
  if (this.localName === "select") {
    if (this.disabled) return { error: "Element is disabled." };
    const clean = text => text.replace(/\s+/g, " ").trim(), options = [...this.options];
    const option = options.find(option => clean(option.label || option.text) === clean(value))
      ?? options.find(option => clean(option.text) === clean(value)) ?? options.find(option => option.value === value);
    if (!option) return { error: `Could not find option with text "${value}". Options: ${options.map(option => clean(option.text)).slice(0, 30).join(", ")}.` };
    if (option.disabled) return { error: `Option "${value}" is disabled.` };
    this.focus();
    options.forEach(other => { if (this.multiple || other === option) other.selected = other === option; });
    announce(this);
    return { next: "done" };
  }
  const input = this.localName === "input";
  if (input && ["checkbox", "radio"].includes(this.type) || !input && ["checkbox", "radio", "switch"].includes(role)) {
    if (value !== "true" && value !== "false") return { error: `Checkboxes, radio boxes and toggles require "true" or "false" value, but ${value} was used.` };
    const aria = this.getAttribute("aria-checked");
    const state = this.indeterminate || aria === "mixed" ? "mixed" : String(this.checked || aria === "true");
    return { next: state === value ? "done" : "click" };
  }
  if (input && this.type === "file") return { error: "Element is a file input: use upload_file." };
  if (input || this.localName === "textarea") {
    if (this.disabled) return { error: "Element is disabled." };
    if (this.readOnly) return { error: "Element is read-only." };
    if (input && value !== "") {
      const test = document.createElement("input");
      test.type = this.type;
      test.value = value;
      if (test.value === "") return { error: `Element did not accept the value "${value}".` };
    }
    if (input && picked.includes(this.type)) {
      this.focus();
      // Par le prototype : certaines bibliothèques surveillent `value`.
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(this, value);
      announce(this);
      return { next: "done" };
    }
    this.focus();
    if (this.value === value) return { next: "done" };
    this.select();
    return { next: "type" };
  }
  if (this.isContentEditable) {
    this.focus();
    if (this.innerText === value) return { next: "done" };
    getSelection().selectAllChildren(this);
    return { next: "type" };
  }
  return { error: "Element cannot be filled out." };
}"##;

fn fill_element(page: &Page, uid: &str, value: &str) -> Result<(), Stop> {
    let element = page.element(uid)?;
    let step = element.call(FILL, &[json!(value)]).map_err(about(uid))?;
    match step["next"].as_str() {
        Some("done") => Ok(()),
        Some("click") => {
            let point = element.reach(true).map_err(about(uid))?;
            page.click_at(point, 1)
        },
        Some(_) if value.is_empty() => page.press(&Key::named("Delete").into_iter().collect::<Vec<_>>()),
        // Un saut de ligne tapé enverrait le formulaire.
        Some(_) if value.chars().count() >= TYPED || value.contains(['\n', '\r']) => page.insert(value),
        Some(_) => page.type_keys(value),
        None => Err(about(uid)(Stop::Failed(step["error"].as_str().unwrap_or("Element cannot be filled out.").to_owned()))),
    }
}

pub fn fill(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let (uid, value) = (text(args, "uid")?, value(args)?);
    let page = Page::open(ctx, args)?;
    let (result, moved) = page.act(true, || fill_element(&page, uid, &value))?;
    match result {
        Some(()) => page.reply("Successfully filled out the element").moved(moved).snapshot_if_asked(args).done(),
        None => page.reply("The element was filled out and it opened a dialog.").done(),
    }
}

/// Valeur voulue ; un nombre ou un booléen vaut son texte.
fn value(args: &Value) -> Result<String, String> {
    match args.get("value") {
        Some(Value::String(value)) => Ok(value.clone()),
        Some(value @ (Value::Bool(_) | Value::Number(_))) => Ok(value.to_string()),
        _ => Err("paramètre « value » manquant".into()),
    }
}

pub fn fill_form(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let elements = args["elements"]
        .as_array()
        .ok_or("« elements » doit être une liste")?
        .iter()
        .map(|element| Ok((text(element, "uid")?, value(element)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let page = Page::open(ctx, args)?;
    let mut current = "";
    let (result, moved) = page.act(true, || {
        for (uid, value) in &elements {
            current = uid;
            fill_element(&page, uid, value)?;
        }
        Ok(())
    })?;
    match result {
        Some(()) => page.reply("Successfully filled out the form").moved(moved).snapshot_if_asked(args).done(),
        None => {
            let rest = if elements.last().is_some_and(|last| last.0 != current) { " The remaining elements were not filled out." } else { "" };
            page.reply(format!("Filling out the element with uid {current} opened a dialog.{rest}")).done()
        },
    }
}

/// Choisit une option d'une liste native ; faux si ce n'en est pas une.
pub fn choose_native_option(option: &Element) -> Result<bool, Stop> {
    let chosen = option.call(
        r#"function() {
            const list = this.localName === "option" ? this.closest("select") : null;
            if (!list || list.multiple || list.matches(":disabled") || this.disabled || this.parentElement.disabled) return false;
            list.focus();
            if (!this.selected) {
                this.selected = true;
                ["input", "change"].forEach(type => list.dispatchEvent(new Event(type, { bubbles: true, composed: true })));
            }
            return true;
        }"#,
        &[],
    )?;
    Ok(chosen == true)
}

pub fn upload_file(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = text(args, "uid")?;
    let paths: Vec<&str> = args["filePaths"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if paths.is_empty() {
        return Err("« filePaths » doit donner au moins un fichier".into());
    }
    for path in &paths {
        if !ctx.file(path)?.is_file() {
            return Err(format!("fichier introuvable : {path}"));
        }
    }
    let page = Page::open(ctx, args)?;
    let element = page.element(uid).map_err(|stop| page.explain(stop))?;
    let (result, moved) = page.act(true, || {
        let field =
            element.call(r#"function() { return this.localName === "input" && this.type === "file" ? { multiple: this.multiple } : null }"#, &[])?;
        let (session, backend, multiple) = if field.is_null() {
            choose_by_click(&page, &element).map_err(about(uid))?
        } else {
            (element.session.clone(), element.backend()?, field["multiple"] == true)
        };
        if paths.len() > 1 && !multiple {
            return Err("Multiple file uploads only work with <input type=file multiple>".into());
        }
        page.cdp(session.as_deref(), "DOM.setFileInputFiles", json!({ "files": paths, "backendNodeId": backend })).map(|_| ())
    })?;
    match result {
        Some(()) => page.reply(format!("File uploaded from {}.", paths.join(", "))).moved(moved).snapshot_if_asked(args).done(),
        None => page.reply(format!("Uploading a file through the element with uid {uid} opened a dialog.")).done(),
    }
}

/// Clique sur un élément qui ouvre le sélecteur de fichiers, sans l'afficher,
/// et rend le champ de fichier concerné.
fn choose_by_click(page: &Page, element: &Element) -> Result<(Option<String>, i64, bool), Stop> {
    let sessions: Vec<_> = std::iter::once(None).chain(element.session.clone().map(Some)).collect();
    let intercept = |enabled: bool| {
        sessions
            .iter()
            .try_for_each(|session| page.cdp(session.as_deref(), "Page.setInterceptFileChooserDialog", json!({ "enabled": enabled })).map(|_| ()))
    };
    // Dans un cadre d'un autre site, l'événement vient de sa propre session.
    if let Some(session) = &element.session {
        page.cdp(Some(session), "Page.enable", json!({}))?;
    }
    intercept(true)?;
    lock(&page.state.interact).chooser = None;
    let clicked = element.reach(true).and_then(|point| page.click_at(point, 1));
    let chooser = clicked.and_then(|()| page.wait(Instant::now() + Duration::from_secs(3), |state| state.chooser.clone()));
    let _ = intercept(false);
    match chooser? {
        Some(chooser) => Ok((chooser.session, chooser.backend, chooser.multiple)),
        None => Err("The element could not accept the file directly, and clicking it did not trigger a file chooser.".into()),
    }
}
