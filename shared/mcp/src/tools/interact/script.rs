//! Exécution de JavaScript dans la page.

use std::time::Duration;

use serde_json::{Value, json};

use super::element::GROUP;
use super::page::{Answers, Page, Stop, value_of};
use super::screenshot::save;
use crate::ctx::{Ctx, Output, flag};

/// Un script peut attendre une réponse du réseau, mais pas sans fin.
const SCRIPT: Duration = Duration::from_secs(120);

pub fn evaluate_script(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let field = |name: &str| args.get(name).and_then(Value::as_str);
    let source = match (field("function"), field("sourcePath")) {
        (Some(source), None) => source.to_owned(),
        (None, Some(path)) => std::fs::read_to_string(ctx.file(path)?).map_err(|error| format!("lecture de {path} impossible : {error}"))?,
        _ => return Err("Specify exactly one of function or sourcePath.".into()),
    };
    let uids: Vec<&str> = args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let script = match field("format") {
        None | Some("function") => false,
        Some("script") if uids.is_empty() => true,
        Some("script") => return Err("args cannot be used when format is \"script\".".into()),
        Some(other) => return Err(format!("format inconnu : {other} (function ou script)")),
    };
    let file = field("filePath").map(|path| ctx.file(path)).transpose()?;

    let mut page = Page::open(ctx, args)?;
    page.answers = Answers::All(field("dialogAction").unwrap_or("accept").to_owned());
    let stable = flag(args, "waitForStableDom") != Some(false);
    let (result, moved) = page.act(stable, || if script { run_script(&page, &source) } else { run_function(&page, &source, &uids) })?;
    let result = result.ok_or("un dialogue a interrompu le script")?;
    let line = match file {
        Some(path) => format!("Script ran on page. Output saved to {}.", save(path, "json", result.as_bytes())?),
        None => format!("Script ran on page and returned:\n```json\n{result}\n```"),
    };
    page.reply(line).moved(moved).done()
}

/// Résultat en JSON ; une valeur sans équivalent donne « undefined ».
fn written(value: Value) -> String {
    value.as_str().unwrap_or("undefined").to_owned()
}

fn run_script(page: &Page, source: &str) -> Result<String, Stop> {
    let params = json!({ "expression": source, "awaitPromise": true, "userGesture": true, "objectGroup": GROUP });
    let reply = page.cdp_for(None, "Runtime.evaluate", params, SCRIPT)?;
    if reply.get("exceptionDetails").is_some() {
        return value_of(reply).map(written);
    }
    let result = &reply["result"];
    let Some(object) = result["objectId"].as_str() else {
        return Ok(result.get("value").map_or("undefined".into(), Value::to_string));
    };
    let params = json!({ "objectId": object, "functionDeclaration": "function() { return JSON.stringify(this) }", "returnByValue": true });
    value_of(page.cdp(None, "Runtime.callFunctionOn", params)?).map(written)
}

fn run_function(page: &Page, source: &str, uids: &[&str]) -> Result<String, Stop> {
    let elements = uids.iter().map(|uid| page.element(uid)).collect::<Result<Vec<_>, _>>()?;
    // La fonction s'exécute dans le cadre des éléments reçus.
    let (session, object) = match elements.first() {
        Some(element) => (element.session.clone(), json!(element.object)),
        None => {
            let global = page.cdp(None, "Runtime.evaluate", json!({ "expression": "globalThis", "objectGroup": GROUP }))?;
            (None, global["result"]["objectId"].clone())
        },
    };
    if elements.iter().any(|element| element.session != session) {
        return Err("Elements from different frames can't be evaluated together.".into());
    }
    let source = source.trim_end().trim_end_matches(';');
    let declaration = format!(
        "async function(...__titanfox) {{
            const __call = (\n{source}\n);
            try {{
                return JSON.stringify(await __call(...__titanfox));
            }} catch (error) {{
                if (error instanceof Error || typeof error?.message === 'string') throw error;
                throw new Error(typeof error === 'object' && error !== null ? JSON.stringify(error) : String(error));
            }}
        }}"
    );
    let arguments: Vec<Value> = elements.iter().map(|element| json!({ "objectId": element.object })).collect();
    let params = json!({
        "objectId": object,
        "functionDeclaration": declaration,
        "arguments": arguments,
        "returnByValue": true,
        "awaitPromise": true,
        "userGesture": true,
    });
    let reply = page.cdp_for(session.as_deref(), "Runtime.callFunctionOn", params, SCRIPT).map_err(|stop| match stop {
        Stop::Failed(error) if error.contains("same JavaScript world") => "Elements from different frames can't be evaluated together.".into(),
        stop => stop,
    })?;
    value_of(reply).map(written)
}
