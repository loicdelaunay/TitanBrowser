//! Le texte de la page : l'attendre, ou le lire.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::page::{Page, Stop, value_of};
use crate::ctx::{Ctx, Output, flag, number};

/// Cherche un des textes dans un document, contenus d'éléments compris.
const FIND: &str = r#"(texts, visible) => {
  const shown = element => !visible || element.checkVisibility({ visibilityProperty: true }) && element.getClientRects().length > 0;
  const skipped = element => /^(script|style|noscript|template)$/i.test(element.localName);
  // Le plus petit élément qui contient le texte décide de sa visibilité.
  const dig = (element, text) => {
    const holders = [...element.children].filter(child => child.textContent.includes(text));
    if (holders.length) return holders.some(child => !skipped(child) && dig(child, text));
    return element.textContent.includes(text) && shown(element.host ?? element);
  };
  const search = root => {
    if (texts.some(text => dig(root, text))) return true;
    for (const field of root.querySelectorAll("textarea, input")) {
      if (/^(textarea|text|search|email|url|tel|number|submit|button|reset)$/.test(field.type) && texts.some(text => field.value.includes(text)) && shown(field)) return true;
    }
    return [...root.querySelectorAll("*")].some(element => element.shadowRoot && search(element.shadowRoot));
  };
  return document.documentElement !== null && search(document.documentElement);
}"#;

pub fn wait_for(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let texts: Vec<&str> = args["text"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if texts.is_empty() {
        return Err("« text » doit être une liste d'au moins un texte".into());
    }
    let visible = flag(args, "visible") == Some(true);
    let page = Page::open(ctx, args)?;
    let timeout = match args.get("timeout").and_then(number) {
        None | Some(0) => page.patience(),
        Some(timeout) => Duration::from_millis(timeout),
    };
    if !wait(&page, &texts, visible, timeout).map_err(|stop| page.explain(stop))? {
        return Err(format!(
            "Timed out after waiting {}ms. Text matching is case-sensitive. DOM text must preserve spaces and newlines, whereas snapshot text may normalize whitespace. Try a shorter distinctive substring.",
            timeout.as_millis()
        ));
    }
    page.reply(format!("Element matching one of {} found.", json!(texts))).snapshot().done()
}

fn wait(page: &Page, texts: &[&str], visible: bool, timeout: Duration) -> Result<bool, Stop> {
    let limit = Instant::now() + timeout;
    let find = format!("({FIND})({}, {visible})", json!(texts));
    for round in 0.. {
        for frame in page.frames()? {
            // Les noms accessibles coûtent plus cher : une fois sur cinq.
            match found_in(page, &frame, &find, texts, visible, round % 5 == 0) {
                Ok(true) => return Ok(true),
                Ok(false) => {},
                // Cadre parti, ou document remplacé pendant la recherche.
                Err(Stop::Failed(_)) => {},
                Err(stop) => return Err(stop),
            }
        }
        if Instant::now() >= limit {
            break;
        }
        page.sleep(Duration::from_millis(100).min(limit.saturating_duration_since(Instant::now())))?;
    }
    Ok(false)
}

fn found_in(page: &Page, frame: &super::page::Frame, find: &str, texts: &[&str], visible: bool, names: bool) -> Result<bool, Stop> {
    let session = frame.session.as_deref();
    // Un monde à part donne accès à tout cadre, sans rien toucher à la page.
    let world =
        page.cdp(session, "Page.createIsolatedWorld", json!({ "frameId": frame.id, "worldName": "titanfox-mcp" }))?["executionContextId"].clone();
    let evaluate = |expression: &str, by_value: bool| {
        page.cdp(session, "Runtime.evaluate", json!({ "expression": expression, "contextId": world, "returnByValue": by_value }))
    };
    if value_of(evaluate(find, true)?)? == true {
        return Ok(true);
    }
    if !names {
        return Ok(false);
    }
    let document = evaluate("document", false)?["result"]["objectId"].clone();
    for text in texts {
        let nodes = page.cdp(session, "Accessibility.queryAXTree", json!({ "objectId": document, "accessibleName": text }))?;
        for node in nodes["nodes"].as_array().into_iter().flatten() {
            if node["ignored"] == true || matches!(node["role"]["value"].as_str(), None | Some("StaticText" | "InlineTextBox")) {
                continue;
            }
            if !visible {
                return Ok(true);
            }
            let object = page.cdp(session, "DOM.resolveNode", json!({ "backendNodeId": node["backendDOMNodeId"] }))?["object"]["objectId"].clone();
            let shown = json!({
                "objectId": object,
                "functionDeclaration": "function() { return this.checkVisibility?.({ visibilityProperty: true }) ?? false }",
                "returnByValue": true,
            });
            if value_of(page.cdp(session, "Runtime.callFunctionOn", shown)?)? == true {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Contenu principal de la page, s'il se distingue ; sinon tout son texte.
const READ: &str = r##"(() => {
  const read = element => (element?.innerText ?? "").replace(/[ \t\u00a0]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
  const whole = read(document.body);
  let text = whole, source = "body";
  for (const selector of ["article", "main article", "main", "[role=main]", "#content", ".content"]) {
    const best = [...document.querySelectorAll(selector)].map(read).sort((a, b) => b.length - a.length)[0] ?? "";
    // Trop court, ce n'est qu'un extrait : une liste d'articles, par exemple.
    if (best.length >= 200 && best.length >= whole.length * 0.4) { text = best; source = selector; break; }
  }
  return { title: document.title, url: location.href, source, text };
})()"##;

pub fn get_page_text(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = Page::open(ctx, args)?;
    let read = page.evaluate(READ, crate::ctx::CDP_TIMEOUT).map_err(|stop| page.explain(stop))?;
    let field = |name: &str| read[name].as_str().unwrap_or_default();
    let most = args.get("maxChars").and_then(number).unwrap_or(50_000) as usize;
    let text = field("text");
    let mut output = page.reply(format!("Title: {}\nURL: {}\nSource element: <{}>\n---", field("title"), field("url"), field("source"))).done()?;
    let total = text.chars().count();
    if total > most {
        output.push(text.chars().take(most).collect::<String>());
        output.push(format!("[texte coupé : {most} caractères sur {total} ; augmente maxChars pour la suite]"));
    } else {
        output.push(if text.is_empty() { "(aucun texte)" } else { text });
    }
    Ok(output)
}
