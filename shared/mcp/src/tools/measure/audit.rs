//! Audit de la page. Le vrai Lighthouse a besoin de Node : celui-ci est propre
//! à TitanFox. `assets/audit.js`, exécuté dans un monde isolé de la page avec
//! axe-core, vérifie et note ; ce module prépare la page et rend compte.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{create, evaluate, reload, temporary_dir, wait};
use crate::ctx::{Ctx, Output, PageId, lock};
use crate::tools::{Tool, page_id};

/// axe-core 4.14.1 et sa traduction (npm, Deque Systems, MPL-2.0).
const AXE: &str = include_str!("../../../assets/axe.min.js");
const AXE_FRENCH: &str = include_str!("../../../assets/axe-fr.json");
const AUDIT: &str = include_str!("../../../assets/audit.js");

const EVENTS: &[&str] =
    &["Network.responseReceived", "Log.entryAdded", "Runtime.exceptionThrown", "Runtime.consoleAPICalled", "Audits.issueAdded", "Page.loadEventFired"];

const MOBILE_AGENT: &str = "Mozilla/5.0 (Linux; Android 11; moto g power (2022)) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Mobile Safari/537.36";

/// Ce que la page a signalé pendant son rechargement.
#[derive(Default)]
pub struct State(Option<Gathered>);

#[derive(Default)]
struct Gathered {
    /// Cadre principal : seule sa réponse compte.
    frame: String,
    response: Value,
    errors: Vec<String>,
    issues: Vec<Value>,
    /// Dernière réponse du réseau, pour attendre que la page se calme.
    active: Option<Instant>,
}

impl State {
    pub fn on_event(&mut self, method: &str, params: &Value) {
        let Some(gathered) = &mut self.0 else { return };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        match method {
            "Network.responseReceived" => {
                gathered.active = Some(Instant::now());
                if params["type"] == "Document" && params["frameId"] == gathered.frame.as_str() {
                    let response = &params["response"];
                    gathered.response = json!({ "status": response["status"], "headers": response["headers"] });
                }
            },
            "Log.entryAdded" if params["entry"]["level"] == "error" => {
                let entry = &params["entry"];
                gathered.errors.push(format!("{} {}", text(&entry["text"]), text(&entry["url"])).trim().to_owned());
            },
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let message = details["exception"]["description"].as_str().or(details["text"].as_str()).unwrap_or_default();
                gathered.errors.push(message.lines().next().unwrap_or_default().to_owned());
            },
            "Runtime.consoleAPICalled" if params["type"] == "error" => {
                let words = params["args"].as_array().into_iter().flatten();
                let words: Vec<String> = words.map(|word| word["value"].as_str().or(word["description"].as_str()).map_or_else(|| word["value"].to_string(), str::to_owned)).collect();
                gathered.errors.push(words.join(" "));
            },
            "Audits.issueAdded" => gathered.issues.push(params["issue"].clone()),
            _ => {},
        }
    }
}

pub const TOOL: Tool = Tool {
    name: "lighthouse_audit",
    description: "Note la page sur 100 et liste les défauts, avec les éléments en cause : accessibilité (axe-core), référencement, bonnes pratiques et navigation par agents. Audit propre à TitanFox, avec les règles et les poids de Lighthouse quand ils existent, mais ce n'est pas Lighthouse. Rapports complets enregistrés en JSON et en HTML. Pour la rapidité : performance_start_trace.",
    read_only: false,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            (
                "mode",
                json!({ "type": "string", "enum": ["navigation", "snapshot"], "default": "navigation", "description": "« navigation » recharge la page puis l'audite ; « snapshot » l'audite telle qu'elle est." }),
            ),
            ("device", json!({ "type": "string", "enum": ["desktop", "mobile"], "default": "desktop", "description": "Appareil imité pendant l'audit." })),
            ("outputDirPath", json!({ "type": "string", "description": "Dossier des rapports (chemin absolu). Sans lui, un dossier temporaire." })),
        ]
    },
    run,
};

/// Valeur d'un paramètre à choix ; la première est celle par défaut.
fn choice<'a>(args: &Value, name: &str, allowed: [&'a str; 2]) -> Result<&'a str, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(allowed[0]),
        Some(value) => allowed.into_iter().find(|other| value == other).ok_or_else(|| format!("« {name} » : {} ou {}", allowed[0], allowed[1])),
    }
}

fn run(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let start = Instant::now();
    let mode = choice(args, "mode", ["navigation", "snapshot"])?;
    let device = choice(args, "device", ["desktop", "mobile"])?;
    let dir = args["outputDirPath"].as_str().map(|path| ctx.file(path)).transpose()?;
    let info = ctx.web_page(args)?;
    let page = info.id;
    if mode == "navigation" && !info.url.starts_with("http") {
        return Err(format!("le mode « navigation » n'audite que les pages http et https, pas {} : essayez « snapshot »", info.url));
    }

    let before = Screen::read(ctx, page)?;
    emulate(ctx, page, device == "mobile")?;
    let audited = audit(ctx, page, mode == "navigation");
    lock(&ctx.sessions.page(page).measure).audit.0 = None;
    restore(ctx, page, &before);
    let mut report = audited?;

    report["tool"] = json!("TitanFox (audit propre, ce n'est pas Lighthouse)");
    report["mode"] = json!(mode);
    report["device"] = json!(device);
    report["duration"] = json!(start.elapsed().as_millis() as u64);

    let dir = match dir {
        Some(dir) => {
            std::fs::create_dir_all(&dir).map_err(|error| format!("{} : {error}", dir.display()))?;
            dir
        },
        None => temporary_dir()?,
    };
    let mut text = summary(&report);
    text += "### Reports\n";
    for (name, content) in [("report.json", serde_json::to_string_pretty(&report).unwrap_or_default()), ("report.html", html(&report))] {
        use std::io::Write;
        let path = dir.join(name);
        create(&path)?.write_all(content.as_bytes()).map_err(|error| format!("{} : {error}", path.display()))?;
        text += &format!("- {}\n", path.display());
    }
    Ok(Output::text(text))
}

fn audit(ctx: &Ctx, page: PageId, navigation: bool) -> Result<Value, String> {
    let state = ctx.sessions.page(page);
    let tree = ctx.cdp(page, "Page.getFrameTree", json!({}))?;
    let mut context = json!({ "navigation": navigation });
    if navigation {
        ctx.backend.watch(page, EVENTS)?;
        for domain in ["Network", "Log", "Runtime", "Audits"] {
            ctx.cdp(page, &format!("{domain}.enable"), json!({}))?;
        }
        // Posé après l'activation, qui répète les anciens messages.
        let frame = tree["frameTree"]["frame"]["id"].as_str().unwrap_or_default().to_owned();
        lock(&state.measure).audit.0 = Some(Gathered { frame, ..Default::default() });
        reload(ctx, page, false)?;
        // La page est calme quand le réseau se tait une seconde.
        let quiet = |state: &mut super::State| state.audit.0.as_ref()?.active.is_none_or(|last| last.elapsed() > Duration::from_secs(1)).then_some(());
        wait(&state, Duration::from_secs(10), quiet);
        let gathered = lock(&state.measure).audit.0.take().unwrap_or_default();
        context["response"] = gathered.response;
        context["errors"] = json!(gathered.errors);
        context["issues"] = json!(gathered.issues);
    }

    // Monde isolé : axe-core ne se voit pas de la page, qui ne peut pas le gêner.
    // L'arbre est relu, le rechargement a pu changer de cadre.
    let tree = ctx.cdp(page, "Page.getFrameTree", json!({}))?;
    let world = ctx.cdp(page, "Page.createIsolatedWorld", json!({ "frameId": tree["frameTree"]["frame"]["id"], "worldName": "titanfox-audit" }))?;
    let world = &world["executionContextId"];
    let evaluate = |expression: String| {
        let params = json!({ "expression": expression, "contextId": world, "returnByValue": true, "awaitPromise": true });
        let reply = ctx.cdp_in(page, None, "Runtime.evaluate", params, Duration::from_secs(90))?;
        match reply.get("exceptionDetails") {
            Some(details) => Err(format!("l'audit a échoué : {}", details["exception"]["description"].as_str().unwrap_or("erreur dans la page"))),
            None => Ok(reply["result"]["value"].clone()),
        }
    };
    evaluate(format!("{AXE}\n;axe.configure({{ locale: {AXE_FRENCH} }}); true"))?;
    evaluate(format!("{}\n({context})", AUDIT.trim_end()))
}

/// Écran que voit la page.
#[derive(PartialEq)]
struct Screen {
    width: u64,
    height: u64,
    density: f64,
    mobile: bool,
    agent: String,
}

impl Screen {
    fn read(ctx: &Ctx, page: PageId) -> Result<Self, String> {
        // Sur un mobile imité, la page peut se donner une autre largeur que
        // celle de l'écran.
        let script = "(() => { const m = navigator.maxTouchPoints > 0 && matchMedia('(pointer: coarse)').matches && !matchMedia('(any-pointer: fine)').matches; \
                      return [m ? screen.width : innerWidth, m ? screen.height : innerHeight, devicePixelRatio, m, navigator.userAgent] })()";
        let value = evaluate(ctx, page, script)?;
        Ok(Self {
            width: value[0].as_u64().unwrap_or_default(),
            height: value[1].as_u64().unwrap_or_default(),
            density: value[2].as_f64().unwrap_or(1.),
            mobile: value[3] == true,
            agent: value[4].as_str().unwrap_or_default().to_owned(),
        })
    }
}

/// Écrans et navigateur mobile de Lighthouse.
fn emulate(ctx: &Ctx, page: PageId, mobile: bool) -> Result<(), String> {
    let (width, height, density) = if mobile { (412, 823, 1.75) } else { (1350, 940, 1.) };
    set_screen(ctx, page, width, height, density, mobile)?;
    if mobile {
        ctx.cdp(page, "Emulation.setUserAgentOverride", json!({ "userAgent": MOBILE_AGENT }))?;
    }
    Ok(())
}

fn set_screen(ctx: &Ctx, page: PageId, width: u64, height: u64, density: f64, mobile: bool) -> Result<(), String> {
    ctx.cdp(page, "Emulation.setDeviceMetricsOverride", json!({ "width": width, "height": height, "deviceScaleFactor": density, "mobile": mobile }))?;
    ctx.cdp(page, "Emulation.setTouchEmulationEnabled", json!({ "enabled": mobile })).map(drop)
}

/// Remet la page comme avant l'audit. Tout effacer suffit d'ordinaire ; si la
/// page diffère encore, c'est que `emulate` imitait déjà un appareil : ses
/// réglages sont reposés.
fn restore(ctx: &Ctx, page: PageId, before: &Screen) {
    for (method, params) in [
        ("Emulation.clearDeviceMetricsOverride", json!({})),
        ("Emulation.setTouchEmulationEnabled", json!({ "enabled": false })),
        ("Emulation.setUserAgentOverride", json!({ "userAgent": "" })),
    ] {
        let _ = ctx.cdp(page, method, params);
    }
    // La page reprend sa taille en quelques images.
    let mut after = Screen::read(ctx, page);
    for _ in 0..10 {
        if after.as_ref().is_ok_and(|after| after == before) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
        after = Screen::read(ctx, page);
    }
    let Ok(after) = after else { return };
    if (after.width, after.height, after.mobile) != (before.width, before.height, before.mobile) || after.density != before.density {
        let _ = set_screen(ctx, page, before.width, before.height, before.density, before.mobile);
    }
    if after.agent != before.agent {
        let _ = ctx.cdp(page, "Emulation.setUserAgentOverride", json!({ "userAgent": before.agent }));
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn str_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Note sur 100, ou « n/a ».
fn percent(score: &Value) -> String {
    score.as_f64().map_or("n/a".into(), |score| format!("{:.0}", score * 100.))
}

fn failed(audit: &Value) -> bool {
    audit["score"].as_f64().is_some_and(|score| score < 1.)
}

fn passed(report: &Value) -> usize {
    list(&report["audits"]).filter(|audit| audit["score"].as_f64() == Some(1.)).count()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Nom d'une catégorie dans la réponse, celui de Lighthouse.
fn category_name(category: &Value) -> &str {
    match str_of(&category["id"]) {
        "accessibility" => "Accessibility",
        "best-practices" => "Best Practices",
        "seo" => "SEO",
        _ => str_of(&category["title"]),
    }
}

/// Réponse de l'outil, présentée comme celle de Chrome ; elle dit qu'elle
/// vient d'un autre audit.
fn summary(report: &Value) -> String {
    let mut text = format!(
        "## Lighthouse audit results\nNote: audit made by TitanFox (axe-core and its own checks), scored like Lighthouse but not Lighthouse itself.\nMode: {}\nDevice: {}\nURL: {}\n### Category scores\n",
        str_of(&report["mode"]),
        str_of(&report["device"]),
        str_of(&report["url"])
    );
    for category in list(&report["categories"]) {
        text += &format!("- {}: {} ({})\n", category_name(category), percent(&category["score"]), str_of(&category["id"]));
    }
    let failures: Vec<&Value> = list(&report["audits"]).filter(|audit| failed(audit)).collect();
    text += &format!("### Audit summary\nPassed: {}\nFailed: {}\nTotal timing: {}ms\n", passed(report), failures.len(), report["duration"]);
    if !failures.is_empty() {
        text += "### Failed audits\n";
    }
    for audit in failures {
        let categories: Vec<&str> = list(&audit["categories"]).map(str_of).collect();
        text += &format!("- {} [{}]: {} (score: {})\n  {}\n", str_of(&audit["id"]), categories.join(", "), str_of(&audit["title"]), audit["score"], str_of(&audit["description"]));
        if let Some(detail) = audit["detail"].as_str() {
            text += &format!("  Found: {}\n", one_line(detail));
        }
        let (shown, total) = (list(&audit["nodes"]).count() as u64, audit["totalNodes"].as_u64().unwrap_or_default());
        if total > 0 {
            text += &format!("  Nodes ({total}{}):\n", if total > shown { format!(", showing {shown}") } else { String::new() });
        }
        for node in list(&audit["nodes"]) {
            // Écrits en JSON : guillemets et espaces ne prêtent pas à confusion.
            let parts = [("selector", "selector"), ("label", "label"), ("snippet", "snippet")];
            let parts: Vec<String> = parts.iter().filter_map(|(name, key)| Some(format!("{name}={}", json!(one_line(node[key].as_str()?))))).collect();
            text += &format!("  - {}\n", parts.join(" "));
            if let Some(explanation) = node["explanation"].as_str() {
                text += &format!("    {}\n", one_line(explanation));
            }
        }
    }
    text
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem;color:#1c1b22;background:#fff}\
.notes{display:flex;flex-wrap:wrap;gap:1rem;padding:0;list-style:none}.notes li{border:1px solid #cfcfd8;border-radius:12px;padding:1rem 1.25rem}\
.notes strong{display:block;font-size:2rem}details{border-top:1px solid #cfcfd8;padding:.6rem 0}summary{cursor:pointer}\
code{font-size:.85rem;overflow-wrap:anywhere}@media(prefers-color-scheme:dark){body{color:#fbfbfe;background:#1c1b22}.notes li,details{border-color:#52525e}a{color:#8ac4ff}}";

/// Rapport lisible, sans script : les textes viennent de la page auditée.
fn html(report: &Value) -> String {
    let url = escape(str_of(&report["url"]));
    let mut body = format!(
        "<h1>Audit de la page</h1><p><code>{url}</code></p><p>Mode {}, appareil {}. Audit propre à TitanFox, ce n'est pas un rapport Lighthouse.</p><ul class=\"notes\">",
        escape(str_of(&report["mode"])),
        escape(str_of(&report["device"]))
    );
    for category in list(&report["categories"]) {
        body += &format!("<li><strong>{}</strong>{}</li>", percent(&category["score"]), escape(str_of(&category["title"])));
    }
    body += "</ul>";
    let group = |audit: &Value| audit["score"].as_f64().map_or("Sans objet", |score| if score < 1. { "Échecs" } else { "Réussites" });
    for title in ["Échecs", "Réussites", "Sans objet"] {
        let audits: Vec<&Value> = list(&report["audits"]).filter(|audit| group(audit) == title).collect();
        body += &format!("<h2>{title} ({})</h2>", audits.len());
        for audit in audits {
            body += &format!("<details><summary>{} <code>{}</code></summary><p>{}</p>", escape(str_of(&audit["title"])), escape(str_of(&audit["id"])), escape(str_of(&audit["description"])));
            if let Some(detail) = audit["detail"].as_str() {
                body += &format!("<p>Constat : {}</p>", escape(detail));
            }
            for node in list(&audit["nodes"]) {
                body += &format!("<p><code>{}</code><br><code>{}</code><br>{}</p>", escape(str_of(&node["selector"])), escape(str_of(&node["snippet"])), escape(str_of(&node["explanation"])));
            }
            body += "</details>";
        }
    }
    format!("<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Audit de {url}</title><style>{STYLE}</style></head><body>{body}</body></html>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_escape_the_page_and_count_failures() {
        let report = json!({
            "url": "https://exemple.test/", "mode": "snapshot", "device": "mobile", "duration": 12,
            "categories": [{ "id": "seo", "title": "Référencement", "score": 0.5 }, { "id": "vide", "title": "Vide", "score": null }],
            "audits": [
                { "id": "bon", "title": "Bon", "description": "", "score": 1, "categories": ["seo"], "nodes": [], "totalNodes": 0 },
                { "id": "mauvais", "title": "Mauvais", "description": "", "score": 0, "categories": ["seo"], "totalNodes": 12,
                  "nodes": [{ "selector": "a", "snippet": "<script>alert(1)</script>", "explanation": "deux\nlignes" }] },
            ],
        });
        let text = summary(&report);
        for part in ["SEO: 50 (seo)", "Vide: n/a", "Passed: 1", "Failed: 1", "(12, showing 1)", "deux lignes"] {
            assert!(text.contains(part), "« {part} » absent de :\n{text}");
        }
        assert!(!html(&report).contains("<script>"));
    }

    #[test]
    fn axe_keeps_its_licence() {
        assert!(AXE.starts_with("/*! axe v4.14.1") && AXE[..600].contains("Mozilla Public"));
    }
}
