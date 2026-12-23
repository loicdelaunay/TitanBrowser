//! Souris, clavier, formulaires et scripts, simulés dans la page.

use std::time::Duration;

use serde_json::{Value, json};

use super::page::{Watch, act, eval, finish};
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, flag, text};

/// Temps laissé à un script de l'assistant.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(60);

/// Lance un geste, puis dit ce qu'il a changé dans la page.
fn gesture(ctx: &Ctx, args: &Value, name: &str, params: Value, done: String) -> Result<Output, String> {
    let watch = Watch::start(ctx, args)?;
    act(ctx, watch.page.id, name, params)?;
    watch.finish(ctx, args, true, Output::text(done))
}

pub fn click(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let double = flag(args, "dblClick").unwrap_or(false);
    let done = format!("Successfully {}clicked on the element", if double { "double " } else { "" });
    gesture(ctx, args, "click", json!({ "uid": text(args, "uid")?, "double": double }), done)
}

pub fn hover(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let done = "Successfully hovered over the element\n\
                Note: survol simulé avec ce moteur, les styles CSS :hover ne s'appliquent pas.";
    gesture(ctx, args, "hover", json!({ "uid": text(args, "uid")? }), done.into())
}

pub fn fill(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let element = json!({ "uid": text(args, "uid")?, "value": text(args, "value")? });
    gesture(ctx, args, "fill", json!({ "elements": [element] }), "Successfully filled out the element".into())
}

pub fn fill_form(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let elements = args.get("elements").and_then(Value::as_array).filter(|list| !list.is_empty()).ok_or("paramètre « elements » manquant")?;
    for element in elements {
        text(element, "uid")?;
        text(element, "value")?;
    }
    gesture(ctx, args, "fill", json!({ "elements": elements }), "Successfully filled out the form".into())
}

pub fn type_text(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let typed = text(args, "text")?;
    let submit = args.get("submitKey").and_then(Value::as_str).filter(|key| !key.is_empty());
    if let Some(key) = submit
        && !is_key(key)
    {
        return Err(invalid_key(key));
    }
    let done = format!("Typed text \"{typed}{}\"", submit.map(|key| format!(" + {key}")).unwrap_or_default());
    gesture(ctx, args, "type", json!({ "text": typed, "submit": submit }), done)
}

pub fn press_key(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let (key, held) = parse_key(text(args, "key")?)?;
    let keys: Vec<&str> = held.iter().map(String::as_str).chain([key.as_str()]).collect();
    let mut done = format!("Successfully pressed key: {}", keys.join("+"));
    if held.iter().any(|modifier| modifier != "Shift") {
        done.push_str("\nNote: touche simulée avec ce moteur, reçue par la page seule (pas de raccourci du navigateur).");
    }
    gesture(ctx, args, "press", json!({ "key": key, "held": held }), done)
}

fn invalid_key(key: &str) -> String {
    format!("{key} is invalid. Exemples : Enter, Tab, Escape, Backspace, Delete, ArrowDown, PageDown, Home, End, F5, a, Control+A, Control+Shift+R")
}

fn is_key(key: &str) -> bool {
    const NAMES: [&str; 22] = [
        "Enter", "Tab", "Escape", "Backspace", "Delete", "Insert", "Space", "ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown", "Home", "End",
        "PageUp", "PageDown", "CapsLock", "ContextMenu", "Pause", "Shift", "Control", "Alt", "Meta",
    ];
    let one = |rest: &str, kind: fn(&char) -> bool| rest.len() == 1 && rest.chars().all(|char| kind(&char));
    key.chars().count() == 1
        || NAMES.contains(&key)
        || key.strip_prefix("Key").is_some_and(|rest| one(rest, char::is_ascii_uppercase))
        || key.strip_prefix("Digit").is_some_and(|rest| one(rest, char::is_ascii_digit))
        || key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
}

/// Sépare la touche de celles tenues : « Control+Shift+R », « Control++ ».
fn parse_key(input: &str) -> Result<(String, Vec<String>), String> {
    let mut keys = vec![String::new()];
    for char in input.chars() {
        match keys.last_mut() {
            Some(last) if char == '+' && !last.is_empty() => keys.push(String::new()),
            Some(last) => last.push(char),
            None => {},
        }
    }
    let sided = |key: String| ["Shift", "Control", "Alt", "Meta"].into_iter().find(|name| key.strip_prefix(name).is_some_and(|side| side == "Left" || side == "Right")).map_or(key, str::to_owned);
    let mut keys: Vec<String> = keys.into_iter().filter(|key| !key.is_empty()).map(sided).collect();
    if let Some(key) = keys.iter().find(|key| !is_key(key)) {
        return Err(invalid_key(key));
    }
    let key = keys.pop().ok_or_else(|| format!("Key {input} could not be parsed."))?;
    if keys.contains(&key) || (1..keys.len()).any(|index| keys[..index].contains(&keys[index])) {
        return Err(format!("Key {input} contains duplicate keys."));
    }
    Ok((key, keys))
}

pub fn evaluate_script(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let given = |name: &str| args.get(name).and_then(Value::as_str);
    let source = match (given("function"), given("sourcePath")) {
        (Some(source), None) => source.to_owned(),
        (None, Some(path)) => {
            let path = ctx.file(path)?;
            std::fs::read_to_string(&path).map_err(|error| format!("Unable to read script source from {}: {error}", path.display()))?
        },
        _ => return Err("Specify exactly one of function or sourcePath.".into()),
    };
    let uids = args.get("args").filter(|list| list.as_array().is_some_and(|list| !list.is_empty()));
    let output_path = given("filePath").map(|path| ctx.file(path)).transpose()?;
    let script = match given("format").unwrap_or("function") {
        "function" => false,
        "script" if uids.is_some() => return Err("args cannot be used when format is \"script\".".into()),
        "script" => true,
        other => return Err(format!("format inconnu : {other}")),
    };

    let watch = Watch::start(ctx, args)?;
    let page = watch.page.id;
    let result = if script {
        run_script(ctx, page, &source)?
    } else {
        let action = given("dialogAction").unwrap_or("accept");
        run_function(ctx, page, &source, uids.unwrap_or(&json!([])), action)?
    };
    let result = result.unwrap_or_else(|| "undefined".into());
    let output = match output_path {
        Some(path) => {
            std::fs::write(&path, &result).map_err(|error| format!("{} : {error}", path.display()))?;
            Output::text(format!("Script ran on page. Output saved to {}.", path.display()))
        },
        None => Output::text(format!("Script ran on page and returned:\n```json\n{result}\n```")),
    };
    watch.finish(ctx, args, flag(args, "waitForStableDom").unwrap_or(true), output)
}

fn as_text(value: Option<Value>) -> Option<String> {
    value.and_then(|value| value.as_str().map(str::to_owned))
}

/// La fonction est écrite dans le script lui-même, et non passée à `eval` : la
/// politique de sécurité de la page ne s'y oppose pas.
fn run_function(ctx: &Ctx, page: u64, source: &str, uids: &Value, action: &str) -> Result<Option<String>, String> {
    let source = source.trim_end();
    let source = source.strip_suffix(';').unwrap_or(source);
    let started = eval(ctx, page, &format!("__tfMcp.run(() => (\n{source}\n), {uids}, {})", json!(action)), CDP_TIMEOUT);
    match started.as_ref().ok().and_then(Value::as_str).and_then(|text| serde_json::from_str(text).ok()) {
        Some(started) => finish(ctx, page, started, SCRIPT_TIMEOUT).map(as_text),
        // Le moteur n'a rien rendu : la source ne se lit pas. La page sait dire pourquoi.
        None => Err(match act(ctx, page, "script", json!({ "source": format!("(\n{source}\n)") })) {
            Err(error) if error.contains("SyntaxError") || !is_refusal(&error) => error,
            _ => "la source n'est pas une fonction JavaScript valide".into(),
        }),
    }
}

/// Script classique : sa valeur est celle de sa dernière expression.
fn run_script(ctx: &Ctx, page: u64, source: &str) -> Result<Option<String>, String> {
    match act(ctx, page, "script", json!({ "source": source })) {
        // `eval` interdit par la page : le moteur s'en passe, sans attendre de promesse.
        Err(error) if is_refusal(&error) => eval(ctx, page, source, SCRIPT_TIMEOUT).map(|value| Some(value.to_string())),
        result => result.map(as_text),
    }
}

fn is_refusal(error: &str) -> bool {
    ["unsafe-eval", "Content Security Policy", "TrustedScript"].iter().any(|text| error.contains(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_split_from_their_modifiers() {
        let parse = |input| parse_key(input).map(|(key, held)| format!("{key}|{}", held.join(",")));
        assert_eq!(parse("Enter").unwrap(), "Enter|");
        assert_eq!(parse("Control+Shift+R").unwrap(), "R|Control,Shift");
        assert_eq!(parse("ControlLeft+a").unwrap(), "a|Control");
        assert_eq!(parse("Control++").unwrap(), "+|Control");
        assert_eq!(parse("+").unwrap(), "+|");
        assert!(parse("Entrer").unwrap_err().starts_with("Entrer is invalid"));
        assert!(parse("Control+Control").unwrap_err().contains("duplicate"));
        assert!(parse("").is_err());
    }
}
