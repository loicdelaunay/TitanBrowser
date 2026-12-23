//! Pages : liste, ouverture, navigation, taille.

use std::time::Duration;

use serde_json::{Value, json};

use super::page::{State, describe, state, wait_until};
use crate::ctx::{Ctx, Output, PageId, flag, number, text};

const NAVIGATION_TIMEOUT: u64 = 10_000;

fn timeout(args: &Value) -> Duration {
    Duration::from_millis(args.get("timeout").and_then(number).filter(|ms| *ms > 0).unwrap_or(NAVIGATION_TIMEOUT))
}

fn push_pages(ctx: &Ctx, output: &mut Output) -> Result<(), String> {
    output.push("## Pages");
    for page in ctx.pages()? {
        output.push(format!("{}{}", describe(&page), if page.selected { " [selected]" } else { "" }));
    }
    Ok(())
}

pub fn list_pages(ctx: &Ctx, _: &Value) -> Result<Output, String> {
    let mut output = Output::default();
    push_pages(ctx, &mut output)?;
    Ok(output)
}

/// Page d'erreur du moteur, à la place de l'adresse demandée.
fn failed(state: &State) -> bool {
    state.url.starts_with("chrome-error:")
}

fn is_blank(url: &str) -> bool {
    url.is_empty() || url == "about:blank"
}

pub fn new_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let url = text(args, "url")?;
    let previous = ctx.pages()?.into_iter().find(|page| page.selected);
    let background = flag(args, "background").unwrap_or(false);
    let private = args.get("isolatedContext").is_some_and(|name| !name.is_null());
    let created = ctx.browser("new_page", json!({ "url": url, "background": background, "private": private }))?;
    let id: PageId = created.get("id").and_then(number).ok_or("la page n'a pas été créée")?;
    let limit = timeout(args);
    let loaded = wait_until(ctx, id, limit, |state| state.ready == "complete" && (is_blank(url) || !is_blank(&state.url)));
    let error = match loaded {
        Ok(state) if failed(&state) => format!("{url} : adresse injoignable"),
        Ok(_) => return list_pages(ctx, args),
        Err(_) => format!("Navigation timeout of {} ms exceeded", limit.as_millis()),
    };
    // Comme Chrome : une page qui n'a pas pu s'ouvrir est refermée.
    let _ = ctx.browser("close_page", json!({ "id": id }));
    if let Some(previous) = previous {
        let _ = ctx.browser("select_page", json!({ "id": previous.id, "front": false }));
    }
    Err(error)
}

pub fn close_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.page(args)?;
    let mut output = Output::default();
    if ctx.pages()?.len() == 1 {
        output.push("The last open page cannot be closed. It is fine to keep it open.");
    } else {
        ctx.browser("close_page", json!({ "id": page.id }))?;
    }
    push_pages(ctx, &mut output)?;
    Ok(output)
}

pub fn select_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.page(args)?;
    let front = flag(args, "bringToFront").unwrap_or(false);
    ctx.browser("select_page", json!({ "id": page.id, "front": front }))?;
    list_pages(ctx, args)
}

pub fn navigate_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let url = args.get("url").and_then(Value::as_str);
    let kind = args.get("type").and_then(Value::as_str).unwrap_or("url");
    if args.get("initScript").is_some_and(|script| !script.is_null()) {
        return Err("« initScript » demande le protocole DevTools : ce moteur ne l'a pas. Utilisez evaluate_script après la navigation.".into());
    }
    let (command, params) = match (kind, url) {
        ("url", Some(url)) => ("navigate", json!({ "url": url })),
        ("url", None) if args.get("type").is_none() => return Err("Either URL or a type is required.".into()),
        ("url", None) => return Err("A URL is required for navigation of type=url.".into()),
        ("back" | "forward" | "reload", _) => (kind, json!({})),
        _ => return Err(format!("type de navigation inconnu : {kind}")),
    };
    let page = ctx.web_page(args)?;
    let before = state(ctx, page.id).unwrap_or_default();
    let mut params = params;
    params["id"] = json!(page.id);
    ctx.browser(command, params)?;

    let limit = timeout(args);
    // Une adresse qui ne change que d'ancre garde le même document.
    let anchor = url.is_some_and(|url| url.contains('#'));
    let arrived = wait_until(ctx, page.id, limit, |state| {
        let changed = state.token != before.token || state.url != before.url || (anchor && url == Some(state.url.as_str()));
        changed && state.ready == "complete"
    });
    let result = match arrived {
        Ok(state) if failed(&state) => Err("adresse injoignable".to_owned()),
        Ok(state) => Ok(state.url),
        Err(_) if kind == "back" || kind == "forward" => Err("aucune page de ce côté de l'historique, ou elle ne répond pas".to_owned()),
        Err(_) => Err(format!("Navigation timeout of {} ms exceeded", limit.as_millis())),
    };
    let mut output = Output::text(match (kind, result) {
        ("url", Ok(_)) => format!("Successfully navigated to {}.", url.unwrap_or_default()),
        ("url", Err(error)) => format!("Unable to navigate in the selected page: {error}."),
        ("reload", Ok(_)) => "Successfully reloaded the page.".to_owned(),
        ("reload", Err(error)) => format!("Unable to reload the selected page: {error}."),
        (_, Ok(url)) => format!("Successfully navigated {kind} to {url}."),
        (_, Err(error)) => format!("Unable to navigate {kind} in the selected page: {error}."),
    });
    push_pages(ctx, &mut output)?;
    Ok(output)
}

pub fn resize_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let size = |name: &str| args.get(name).and_then(number).filter(|n| *n > 0).ok_or_else(|| format!("« {name} » doit être un entier positif"));
    let (width, height) = (size("width")?, size("height")?);
    let page = ctx.web_page(args)?;
    ctx.browser("resize_page", json!({ "id": page.id, "width": width, "height": height }))?;
    list_pages(ctx, args)
}

pub fn open_devtools(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    ctx.browser("open_devtools", json!({ "id": page.id }))?;
    Ok(Output::text("DevTools window opened successfully."))
}
