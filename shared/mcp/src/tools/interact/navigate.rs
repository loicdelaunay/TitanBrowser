//! Les pages : liste, ouverture, navigation, taille et dialogues.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::page::{Answers, Page, Stop, list, unanswered};
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageInfo, flag, lock, number, text};
use crate::tools::collect;

/// Une page neuve met du temps à préparer son moteur.
const NEW_PAGE: Duration = Duration::from_secs(30);

pub fn list_pages(ctx: &Ctx, _args: &Value) -> Result<Output, String> {
    Ok(Output::text(list(&ctx.pages()?)))
}

pub fn select_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.page(args)?;
    ctx.browser("select_page", json!({ "id": page.id, "front": flag(args, "bringToFront") == Some(true) }))?;
    list_pages(ctx, args)
}

pub fn close_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.page(args)?;
    let mut output = Output::default();
    if ctx.pages()?.len() > 1 {
        ctx.browser("close_page", json!({ "id": page.id }))?;
        ctx.sessions.forget(page.id);
    } else {
        output.push("The last open page cannot be closed. It is fine to keep it open.");
    }
    output.push(list(&ctx.pages()?));
    Ok(output)
}

/// Adresse qu'une page peut charger : le web, et les fichiers de l'ordinateur
/// si la clé y a accès. Rend l'adresse telle que le navigateur la lira.
fn check_url(ctx: &Ctx, url: &str) -> Result<String, String> {
    // Le navigateur ignore ces caractères : « fi\nle:// » est « file:// ».
    let url: String = url.trim_matches(|letter: char| letter <= ' ').chars().filter(|letter| !matches!(letter, '\t' | '\n' | '\r')).collect();
    let mut rest = url.as_str();
    loop {
        let (scheme, after) = rest.split_once(':').ok_or_else(|| format!("adresse incomplète : « {url} » (donner https://…)"))?;
        rest = after;
        return match scheme.to_ascii_lowercase().as_str() {
            "view-source" => continue,
            "http" | "https" | "about" | "data" | "blob" | "javascript" => Ok(url),
            "file" if ctx.access.files => Ok(url),
            "file" => Err("cette clé n'a pas accès aux fichiers de l'ordinateur : adresse file:// refusée".into()),
            _ => Err(format!("adresse refusée : « {url} » (seules les adresses http, https, about, data et file sont ouvertes)")),
        };
    }
}

fn timeout(args: &Value) -> Option<Duration> {
    args.get("timeout").and_then(number).filter(|timeout| *timeout > 0).map(Duration::from_millis)
}

pub fn new_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let url = check_url(ctx, text(args, "url")?)?;
    let previous = ctx.pages()?.into_iter().find(|page| page.selected);
    // Page vide d'abord : elle est suivie avant de charger l'adresse, sinon
    // un dialogue ouvert dès le chargement passerait inaperçu.
    let request = json!({
        "url": "about:blank",
        "background": flag(args, "background") == Some(true),
        "private": args.get("isolatedContext").is_some_and(|context| !context.is_null()),
    });
    let opened = ctx.backend.browser("new_page", request, NEW_PAGE)?;
    let opened: PageInfo = serde_json::from_value(opened).map_err(|error| error.to_string())?;
    let id = opened.id;
    let (page, result) = if opened.web {
        let page = wait_page(ctx, id)?;
        // Ses requêtes et ses messages comptent dès le début.
        if let Err(error) = collect::follow(ctx, id) {
            log::debug!("MCP : page {id} non suivie : {error}");
        }
        let timeout = timeout(args).unwrap_or_else(|| page.navigation_timeout());
        let (result, _) = page.act(true, || if url == "about:blank" { Ok(None) } else { failure(go(&page, &url, timeout)) })?;
        (page, result)
    } else {
        load_from_internal_page(ctx, id, &url, timeout(args))?
    };
    match result.flatten() {
        // Comme Chrome : une page en échec ne reste pas ouverte.
        Some(error) if error.starts_with("net::") => {
            if let Some(previous) = previous {
                ctx.browser("select_page", json!({ "id": previous.id, "front": false }))?;
            }
            ctx.browser("close_page", json!({ "id": id }))?;
            ctx.sessions.forget(id);
            Err(error)
        },
        // Une page lente, si : elle se lit peut-être déjà.
        error => page.reply(error.map(|error| error + ".").unwrap_or_default()).pages().done(),
    }
}

/// Une navigation manquée est un résultat, pas une erreur de l'outil.
fn failure(result: Result<(), Stop>) -> Result<Option<String>, Stop> {
    match result {
        Err(Stop::Failed(error)) => Ok(Some(error)),
        result => result.map(|()| None),
    }
}

/// Attend qu'une page neuve, ou sortie d'une page interne, puisse être pilotée.
fn wait_page<'a>(ctx: &'a Ctx<'a>, id: u64) -> Result<Page<'a>, String> {
    let limit = Instant::now() + NEW_PAGE;
    loop {
        let result = ctx.web_page(&json!({ "pageId": id })).and_then(|_| Page::attach(ctx, id));
        if result.is_ok() || Instant::now() >= limit {
            return result;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Attend la fin du premier chargement, commencé avant que la page soit
/// suivie. Rend l'erreur de réseau s'il a échoué.
fn wait_first_load(page: &Page, url: &str, limit: Instant) -> Result<Option<String>, Stop> {
    let blank = json!(url.starts_with("about:blank"));
    let state = format!(
        "document.readyState === 'complete' && ({blank} || location.href !== 'about:blank') ? document.querySelector('.error-code')?.textContent ?? '' : null"
    );
    loop {
        // Le document peut être remplacé pendant la question.
        let answer = match page.evaluate(&state, CDP_TIMEOUT) {
            Ok(answer) => answer,
            Err(Stop::Dialog) => return Err(Stop::Dialog),
            Err(Stop::Failed(_)) => Value::Null,
        };
        if let Some(code) = answer.as_str() {
            let tree = page.cdp(None, "Page.getFrameTree", json!({}))?;
            let failed = tree["frameTree"]["frame"]["unreachableUrl"].as_str().is_some_and(|url| !url.is_empty());
            return Ok(failed.then(|| format!("net::{} at {url}", if code.is_empty() { "ERR_FAILED" } else { code })));
        }
        if Instant::now() >= limit {
            return Ok(None);
        }
        page.sleep(Duration::from_millis(100))?;
    }
}

pub fn navigate_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let url = args.get("url").and_then(Value::as_str);
    let kind = match args.get("type").and_then(Value::as_str) {
        Some(kind) => kind,
        None if url.is_some() => "url",
        None => return Err("donner une adresse (url) ou un type de navigation".into()),
    };
    let url = match kind {
        "url" => check_url(ctx, url.ok_or("paramètre « url » manquant")?)?,
        "back" | "forward" | "reload" => String::new(),
        _ => return Err(format!("type de navigation inconnu : {kind}")),
    };
    let info = ctx.page(args)?;
    if !info.web && kind == "url" {
        let (page, result) = load_from_internal_page(ctx, info.id, &url, timeout(args))?;
        let line = match result.flatten() {
            Some(error) => format!("Unable to navigate in the selected page: {error}."),
            None => format!("Successfully navigated to {url}."),
        };
        return page.reply(line).pages().done();
    }
    let accept = args.get("handleBeforeUnload").and_then(Value::as_str) != Some("dismiss");
    let mut page = Page::open(ctx, args)?;
    page.answers = Answers::Leave(accept);
    let timeout = timeout(args).unwrap_or_else(|| page.navigation_timeout());

    let script = match args.get("initScript").and_then(Value::as_str) {
        Some(source) => Some(ctx.cdp(page.id, "Page.addScriptToEvaluateOnNewDocument", json!({ "source": source }))?["identifier"].clone()),
        None => None,
    };
    let result = page.act(true, || {
        failure(match kind {
            "url" => go(&page, &url, timeout),
            "reload" => reload(&page, flag(args, "ignoreCache") == Some(true), timeout),
            "back" => travel(&page, -1, timeout),
            _ => travel(&page, 1, timeout),
        })
    });
    if let Some(identifier) = script {
        let _ = ctx.cdp(page.id, "Page.removeScriptToEvaluateOnNewDocument", json!({ "identifier": identifier }));
    }
    let (result, _) = result?;
    let now = lock(&page.state.interact).url.clone();
    let line = match (result.flatten(), kind) {
        (Some(error), "url") => format!("Unable to navigate in the selected page: {error}."),
        (Some(error), "reload") => format!("Unable to reload the selected page: {error}."),
        (Some(error), way) => format!("Unable to navigate {way} in the selected page: {error}."),
        (None, "url") => format!("Successfully navigated to {url}."),
        (None, "reload") => "Successfully reloaded the page.".into(),
        (None, way) => format!("Successfully navigated {way} to {now}."),
    };
    let mut reply = page.reply(line).pages();
    if page.answered.get() {
        reply.output.push(if accept { "Accepted a beforeunload dialog." } else { "Dismissed a beforeunload dialog." });
    }
    reply.done()
}

/// Depuis une page interne (nouvel onglet, réglages…), c'est TitanFox qui
/// charge l'adresse. Rend la page et l'erreur de réseau éventuelle.
fn load_from_internal_page<'a>(
    ctx: &'a Ctx<'a>,
    id: u64,
    url: &str,
    timeout: Option<Duration>,
) -> Result<(Page<'a>, Option<Option<String>>), String> {
    ctx.browser("navigate", json!({ "id": id, "url": url }))?;
    let page = wait_page(ctx, id)?;
    let limit = Instant::now() + timeout.unwrap_or_else(|| page.navigation_timeout());
    let (result, _) = page.act(true, || wait_first_load(&page, url, limit))?;
    Ok((page, result))
}

fn loaded(page: &Page, before: super::page::Moves, within: bool, timeout: Duration) -> Result<(), Stop> {
    match page.wait_loaded(before, within, timeout) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Stop::Failed(format!("Navigation timeout of {} ms exceeded", timeout.as_millis()))),
        // Le nouveau document attend une réponse : la navigation a eu lieu.
        Err(stop) => Err(stop),
    }
}

fn go(page: &Page, url: &str, timeout: Duration) -> Result<(), Stop> {
    let before = page.moves();
    let start = Instant::now();
    let reply = page.cdp_for(None, "Page.navigate", json!({ "url": url }), timeout).map_err(|stop| match stop {
        Stop::Failed(error) if unanswered(&error) => Stop::Failed(format!("Navigation timeout of {} ms exceeded", timeout.as_millis())),
        stop => stop,
    })?;
    if let Some(error) = reply["errorText"].as_str().filter(|error| !error.is_empty()) {
        return Err(Stop::Failed(format!("{error} at {url}")));
    }
    // Sans nouveau document, seule l'ancre a changé.
    if reply["loaderId"].is_null() {
        return Ok(());
    }
    loaded(page, before, false, timeout.saturating_sub(start.elapsed()))
}

fn reload(page: &Page, ignore_cache: bool, timeout: Duration) -> Result<(), Stop> {
    let before = page.moves();
    page.cdp_for(None, "Page.reload", json!({ "ignoreCache": ignore_cache }), timeout)?;
    loaded(page, before, false, timeout)
}

fn travel(page: &Page, step: i64, timeout: Duration) -> Result<(), Stop> {
    let history = page.cdp(None, "Page.getNavigationHistory", json!({}))?;
    let index = history["currentIndex"].as_i64().unwrap_or_default() + step;
    let entry = usize::try_from(index).ok().and_then(|index| history["entries"].get(index)).ok_or("History entry to navigate to not found")?;
    let before = page.moves();
    page.cdp_for(None, "Page.navigateToHistoryEntry", json!({ "entryId": entry["id"] }), timeout)?;
    loaded(page, before, true, timeout)
}

/// Recharge la page et attend la fin du chargement.
pub fn reload_and_wait(page: &Page) -> Result<(), Stop> {
    reload(page, false, page.navigation_timeout())
}

pub fn resize_page(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let size =
        |name: &str| args.get(name).and_then(number).filter(|size| *size > 0).ok_or_else(|| format!("« {name} » doit être un nombre de pixels"));
    let (width, height) = (size("width")?, size("height")?);
    let page = Page::open(ctx, args)?;
    ctx.browser("resize_page", json!({ "id": page.id, "width": width, "height": height }))?;
    page.reply("").pages().done()
}

pub fn open_devtools(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let page = ctx.web_page(args)?;
    ctx.browser("open_devtools", json!({ "id": page.id }))?;
    Ok(Output::text("DevTools window opened successfully."))
}

pub fn handle_dialog(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let accept = match text(args, "action")? {
        "accept" => true,
        "dismiss" => false,
        other => return Err(format!("action inconnue : {other} (accept ou dismiss)")),
    };
    let id = ctx.page(args)?.id;
    let state = ctx.sessions.page(id);
    let dialog = lock(&state.interact).dialog.take();
    let mut params = json!({ "accept": accept });
    if let Some(text) = args.get("promptText").and_then(Value::as_str) {
        params["promptText"] = json!(text);
    }
    let session = dialog.as_ref().and_then(|dialog| dialog.session.as_deref());
    let handled = ctx.cdp_in(id, session, "Page.handleJavaScriptDialog", params, CDP_TIMEOUT);
    // Un dialogue connu mais introuvable vient d'être fermé par l'utilisateur.
    if dialog.is_none() && handled.is_err() {
        return Err("No open dialog found".into());
    }
    let mut output = Output::text(if accept { "Successfully accepted the dialog" } else { "Successfully dismissed the dialog" });
    // La page peut enchaîner sur un autre dialogue.
    std::thread::sleep(Duration::from_millis(100));
    if let Some(next) = &lock(&state.interact).dialog {
        output.push(next.describe());
    }
    output.push(list(&ctx.pages()?));
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Access;

    #[test]
    fn local_files_need_the_right() {
        struct Nothing;
        impl crate::Backend for Nothing {
            fn browser(&self, _: &str, _: Value, _: Duration) -> Result<Value, String> {
                Err(String::new())
            }
            fn cdp(&self, _: u64, _: Option<&str>, _: &str, _: Value, _: Duration) -> Result<Value, String> {
                Err(String::new())
            }
            fn watch(&self, _: u64, _: &[&str]) -> Result<(), String> {
                Ok(())
            }
            fn has_cdp(&self) -> bool {
                true
            }
        }
        let backend: std::sync::Arc<dyn crate::Backend> = std::sync::Arc::new(Nothing);
        let sessions = crate::Sessions::default();
        let check = |files: bool, url: &str| {
            let access = Access { control: true, files, lan: false };
            check_url(&Ctx { backend: &backend, sessions: &sessions, access }, url)
        };
        for url in
            ["file:///essai.txt", " FILE:///essai.txt", "fi\nle:///essai.txt", "view-source:file:///essai.txt", "view-source:view-source:File:/x"]
        {
            assert!(check(false, url).is_err(), "{url}");
            assert!(check(true, url).is_ok(), "{url}");
        }
        for url in ["devtools://devtools/x", "edge://settings", "C:\\essai.html", "exemple.fr"] {
            assert!(check(true, url).is_err(), "{url}");
        }
        assert_eq!(check(false, " https://exemple.fr/a:b ").unwrap(), "https://exemple.fr/a:b");
    }
}
