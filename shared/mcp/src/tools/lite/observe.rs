//! Lecture de la page : instantané, texte, console, requêtes.

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::page::call;
use crate::ctx::{Ctx, Output, PageId, flag, number};

/// Numéro de l'instantané, commun à toutes les pages : un uid d'une page
/// quittée ne désigne jamais un élément de la suivante.
static SNAPSHOT: AtomicU64 = AtomicU64::new(1);

fn snapshot(ctx: &Ctx, page: PageId, verbose: bool) -> Result<String, String> {
    let number = SNAPSHOT.fetch_add(1, Ordering::Relaxed);
    let text = call(ctx, page, "snapshot", json!({ "number": number, "verbose": verbose }))?;
    Ok(text.as_str().unwrap_or_default().to_owned())
}

pub fn push_snapshot(ctx: &Ctx, page: PageId, verbose: bool, output: &mut Output) -> Result<(), String> {
    let text = snapshot(ctx, page, verbose)?;
    output.push("## Latest page snapshot");
    output.push(text);
    Ok(())
}

pub fn take_snapshot(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    let verbose = flag(args, "verbose").unwrap_or(false);
    let mut output = Output::default();
    match args.get("filePath").and_then(Value::as_str) {
        Some(path) => {
            let path = ctx.file(path)?;
            std::fs::write(&path, snapshot(ctx, page.id, verbose)?).map_err(|error| format!("{} : {error}", path.display()))?;
            output.push(format!("Saved snapshot to {}.", path.display()));
        },
        None => push_snapshot(ctx, page.id, verbose, &mut output)?,
    }
    Ok(output)
}

pub fn wait_for(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let texts: Vec<&str> = match args.get("text") {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(text)) => vec![text],
        _ => Vec::new(),
    };
    if texts.is_empty() {
        return Err("« text » doit être une liste d'au moins un texte".into());
    }
    let page = ctx.web_page(args)?;
    let timeout = args.get("timeout").and_then(number).filter(|ms| *ms > 0).unwrap_or(5_000);
    let limit = Instant::now() + Duration::from_millis(timeout);
    let wanted = json!({ "text": texts, "visible": flag(args, "visible").unwrap_or(false) });
    // Une erreur : la page change ; on réessaie jusqu'au bout.
    while !call(ctx, page.id, "hasText", wanted.clone()).is_ok_and(|found| found == true) {
        if Instant::now() > limit {
            return Err(format!(
                "Timed out after waiting {timeout}ms. Text matching is case-sensitive. DOM text must preserve spaces and newlines, \
                 whereas snapshot text may normalize whitespace. Try a shorter distinctive substring."
            ));
        }
        sleep(Duration::from_millis(100));
    }
    let mut output = Output::text(format!("Element matching one of {} found.", json!(texts)));
    push_snapshot(ctx, page.id, false, &mut output)?;
    Ok(output)
}

pub fn get_page_text(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    let text = call(ctx, page.id, "pageText", json!({ "uid": args.get("uid") }))?;
    Ok(Output::text(text.as_str().unwrap_or_default()))
}

/// Page demandée d'une liste, au format de Chrome.
fn push_list(args: &Value, lines: &[String], output: &mut Output) {
    let size = args.get("pageSize").and_then(number).filter(|size| *size > 0).map(|size| size as usize);
    let per_page = size.unwrap_or(lines.len()).max(1);
    let total = lines.len().div_ceil(per_page).max(1);
    let asked = args.get("pageIdx").and_then(number).filter(|_| size.is_some()).unwrap_or(0) as usize;
    let current = if asked < total { asked } else { 0 };
    if asked >= total {
        output.push("Invalid page number provided. Showing first page.");
    }
    let start = current * per_page;
    let end = (start + per_page).min(lines.len());
    output.push(format!("Showing {}-{end} of {} (Page {} of {total}).", start + 1, lines.len(), current + 1));
    if size.is_some() {
        if current + 1 < total {
            output.push(format!("Next page: {}", current + 1));
        }
        if current > 0 {
            output.push(format!("Previous page: {}", current - 1));
        }
    }
    lines[start..end].iter().for_each(|line| output.push(line));
}

fn wanted_types(args: &Value, name: &str) -> Vec<String> {
    args.get(name).and_then(Value::as_array).into_iter().flatten().filter_map(|kind| kind.as_str().map(str::to_owned)).collect()
}

const LATE: &str = "Note: ce moteur ne suit la page que depuis la première commande de l'assistant ; rechargez-la avec navigate_page \
                    (type \"reload\") pour tout voir.";

// --- Console -----------------------------------------------------------------

#[derive(Deserialize)]
struct Message {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
    text: String,
    args: Vec<String>,
    /// Arguments sans objet : seuls ces messages se regroupent.
    plain: bool,
    stack: Vec<String>,
}

#[derive(Deserialize)]
struct Console {
    late: bool,
    messages: Vec<Message>,
}

fn console(ctx: &Ctx, page: PageId) -> Result<Console, String> {
    serde_json::from_value(call(ctx, page, "messages", Value::Null)?).map_err(|error| error.to_string())
}

/// Une ligne par message ; les messages identiques qui se suivent n'en font qu'une.
fn message_lines<'a>(messages: impl Iterator<Item = &'a Message>, stacks: bool) -> Vec<String> {
    let mut groups: Vec<(&Message, usize)> = Vec::new();
    for message in messages {
        match groups.last_mut() {
            Some((last, count)) if last.plain && message.plain && last.kind == message.kind && last.args == message.args => *count += 1,
            _ => groups.push((message, 1)),
        }
    }
    let line = |(message, count): (&Message, usize)| {
        let times = if count > 1 { format!(" [{count} times]") } else { String::new() };
        let mut line = format!("msgid={} [{}] {} ({} args){times}", message.id, message.kind, message.text, message.args.len());
        if stacks {
            message.stack.iter().for_each(|frame| line.push_str(&format!("\n  {frame}")));
        }
        line
    };
    groups.into_iter().map(line).collect()
}

pub fn list_console_messages(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    let console = console(ctx, page.id)?;
    let types = wanted_types(args, "types");
    let stacks = flag(args, "includeStackTraces").unwrap_or(false);
    let lines = message_lines(console.messages.iter().filter(|message| types.is_empty() || types.contains(&message.kind)), stacks);
    let mut output = Output::text("## Console messages");
    if lines.is_empty() {
        output.push("<no console messages found>");
    } else {
        push_list(args, &lines, &mut output);
        if stacks {
            output.push("Note: stack trace line and column numbers use 1-based indexing");
        }
    }
    if console.late {
        output.push(LATE);
    }
    Ok(output)
}

pub fn get_console_message(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let id = args.get("msgid").and_then(number).ok_or("paramètre « msgid » manquant")?;
    let page = ctx.web_page(args)?;
    let console = console(ctx, page.id)?;
    let message = console.messages.iter().find(|message| message.id == id).ok_or("Console message not found for selected page")?;
    let mut output = Output::text(format!("ID: {id}\nMessage: {}> {}", message.kind, message.text));
    if !message.args.is_empty() {
        output.push("### Arguments");
        message.args.iter().enumerate().for_each(|(index, arg)| output.push(format!("Arg #{index}: {arg}")));
    }
    if !message.stack.is_empty() {
        output.push("### Stack trace");
        message.stack.iter().for_each(|frame| output.push(frame));
        output.push("Note: line and column numbers use 1-based indexing");
    }
    Ok(output)
}

/// Erreurs apparues pendant un outil, depuis le message `since`.
pub fn push_errors(ctx: &Ctx, page: PageId, since: u64, output: &mut Output) -> Result<(), String> {
    const MAX: usize = 10;
    let console = console(ctx, page)?;
    let lines = message_lines(console.messages.iter().filter(|message| message.id > since && message.kind == "error"), false);
    if !lines.is_empty() {
        output.push("## Console errors during this call");
        lines.iter().take(MAX).for_each(|line| output.push(line));
        if lines.len() > MAX {
            output.push(format!("{} more not shown. Call list_console_messages to list them.", lines.len() - MAX));
        }
    }
    Ok(())
}

// --- Réseau --------------------------------------------------------------------

#[derive(Deserialize)]
struct Request {
    id: u64,
    method: String,
    url: String,
    #[serde(rename = "type")]
    kind: String,
    status: String,
}

#[derive(Deserialize)]
struct Network {
    late: bool,
    requests: Vec<Request>,
}

pub fn list_network_requests(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    let network: Network = serde_json::from_value(call(ctx, page.id, "requests", Value::Null)?).map_err(|error| error.to_string())?;
    let types = wanted_types(args, "resourceTypes");
    let lines: Vec<String> = network
        .requests
        .iter()
        .filter(|request| types.is_empty() || types.contains(&request.kind))
        .map(|request| format!("reqid={} {} {} [{}]", request.id, request.method, request.url, request.status))
        .collect();
    let mut output = Output::text("## Network requests");
    if lines.is_empty() {
        output.push("No requests found.");
    } else {
        push_list(args, &lines, &mut output);
    }
    if network.late {
        output.push(LATE);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_paged_like_chrome() {
        let lines: Vec<String> = (1..=5).map(|n| format!("l{n}")).collect();
        let page = |args: Value| {
            let mut output = Output::default();
            push_list(&args, &lines, &mut output);
            output.text
        };
        assert_eq!(page(json!({})), "Showing 1-5 of 5 (Page 1 of 1).\nl1\nl2\nl3\nl4\nl5");
        assert_eq!(page(json!({ "pageSize": 2, "pageIdx": 1 })), "Showing 3-4 of 5 (Page 2 of 3).\nNext page: 2\nPrevious page: 0\nl3\nl4");
        assert!(page(json!({ "pageSize": 2, "pageIdx": 9 })).starts_with("Invalid page number provided. Showing first page.\nShowing 1-2"));
    }

    #[test]
    fn identical_messages_are_grouped() {
        let message = |id, text: &str| Message { id, kind: "log".into(), text: text.into(), args: vec![text.into()], plain: true, stack: Vec::new() };
        let messages = [message(1, "a"), message(2, "a"), message(3, "b")];
        assert_eq!(message_lines(messages.iter(), false), ["msgid=1 [log] a (1 args) [2 times]", "msgid=3 [log] b (1 args)"]);
    }
}
