//! Outils sans protocole DevTools (WebKit, Servo), essayés dans un Chromium qui n'en offre pas.

use serde_json::{Value, json};
use titanfox_mcp::chromium::Bench;
use titanfox_mcp::ctx::{Ctx, Output};
use titanfox_mcp::keys::Access;
use titanfox_mcp::tools::{self, lite};

const PAGES: &[(&str, &str, &str)] = &[
    (
        "/",
        "text/html",
        r##"<!doctype html><html lang="fr"><title>Essai</title>
<style>body{margin:0;font:16px sans-serif} .barre{position:fixed;top:0;height:20px;width:100%;background:#0a0} .long{height:2500px;background:linear-gradient(red 50%,blue 50%)} #carre{width:60px;height:40px;background:#00f;margin-top:30px}</style>
<div class="barre"></div>
<main><h1>Bonjour <em>toi</em></h1><p>Un paragraphe.</p><a href="/suite">Suite</a> <a href="#bas">En bas</a>
<form id="f" onsubmit="event.preventDefault(); etat.textContent='envoyé '+new URLSearchParams(new FormData(this))">
<label>Nom <input name="nom" required></label><label for="note">Note</label><textarea id="note" name="note"></textarea>
<label><input type="checkbox" name="ok"> D'accord</label>
<label>Code <input type="password" name="code" value="abc"></label>
<label>Couleur <select name="couleur"><option value="r">Rouge</option><option value="v">Vert</option></select></label>
<button type="submit">Envoyer</button><button type="button" disabled>Éteint</button></form>
<button id="double" ondblclick="etat.textContent='double'">Double</button>
<button onclick="setTimeout(()=>{throw new Error('raté')})">Casse</button>
<button onclick="window.open('/suite')">Fenêtre</button>
<div id="riche" contenteditable role="textbox" aria-label="Riche">avant</div>
<div id="carre" role="img" aria-label="Carré bleu"></div>
<p hidden>Texte caché</p><p id="etat" role="status">rien</p>
<iframe title="Cadre" src="/cadre"></iframe></main>
<div class="long"></div><p id="bas">Fin</p>
<script>riche.addEventListener('mouseenter', () => { etat.textContent = 'survol'; });
note.addEventListener('keydown', (e) => { if (e.ctrlKey) etat.textContent = 'ctrl ' + e.key; });</script>"##,
    ),
    ("/suite", "text/html", "<!doctype html><title>Suite</title><h1>Page suivante</h1>"),
    ("/cadre", "text/html", "<!doctype html><title>Dans le cadre</title><button onclick=\"this.textContent='touché'\">Bouton du cadre</button>"),
    ("/stricte", "text/html", "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; require-trusted-types-for 'script'\"><title>Stricte</title><h1>Stricte</h1>"),
    ("/donnees.json", "application/json", "{\"un\":1}"),
];

fn run(bench: &Bench, name: &str, args: Value) -> Result<Output, String> {
    let access = Access { control: true, files: true, lan: false };
    lite::run(&Ctx { backend: &*bench.server.backend, sessions: &bench.server.sessions, access }, name, &args)
}

fn call(bench: &Bench, name: &str, args: Value) -> String {
    run(bench, name, args.clone()).unwrap_or_else(|error| panic!("{name} {args} : {error}")).text
}

fn open(path: &str) -> Bench {
    let bench = Bench::new(false, PAGES);
    let url = bench.url(path);
    call(&bench, "navigate_page", json!({ "url": url }));
    bench
}

/// uid de la première ligne de l'instantané qui contient ce texte.
fn uid(snapshot: &str, text: &str) -> String {
    let line = snapshot.lines().find(|line| line.contains(text)).unwrap_or_else(|| panic!("« {text} » absent de\n{snapshot}"));
    line.trim().split([' ', '=']).nth(1).unwrap().to_owned()
}

fn status(bench: &Bench) -> String {
    call(bench, "evaluate_script", json!({ "function": "() => document.getElementById('etat').textContent" })).split('\n').nth(2).unwrap().to_owned()
}

#[test]
fn every_declared_tool_exists() {
    let bench = Bench::new(false, PAGES);
    // Les autres familles d'outils donnent la description de chacun.
    let access = Access { control: true, files: true, lan: false };
    let listed: Vec<Value> = tools::list(&*bench.server.backend, access);
    assert!(listed.iter().all(|tool| lite::supports(tool["name"].as_str().unwrap())));
    assert!(!lite::supports("performance_start_trace"));
}

#[test]
fn a_page_is_read_and_its_form_filled() {
    let bench = open("/");
    let snapshot = call(&bench, "take_snapshot", json!({}));
    assert!(snapshot.starts_with("## Latest page snapshot\nuid="), "{snapshot}");
    for line in [
        "RootWebArea \"Essai\" url=\"http://",
        "main",
        "heading \"Bonjour toi\" level=\"1\"",
        " \"Un paragraphe.\"",
        "link \"Suite\" url=\"http://",
        "textbox \"Nom\" required",
        "textbox \"Note\" multiline",
        "checkbox \"D'accord\"",
        "textbox \"Code\" value=\"•••\"",
        "combobox \"Couleur\" expandable haspopup=\"menu\" value=\"Rouge\"",
        "option \"Rouge\" selected",
        "button \"Éteint\" disableable disabled",
        "image \"Carré bleu\"",
        "Iframe \"Cadre\"",
        "button \"Bouton du cadre\"",
    ] {
        assert!(snapshot.contains(line), "« {line} » absent de\n{snapshot}");
    }
    assert!(!snapshot.contains("caché"));
    // Les uid d'un élément ne changent pas d'un instantané à l'autre.
    let again = call(&bench, "take_snapshot", json!({ "verbose": true }));
    assert_eq!(uid(&snapshot, "button \"Envoyer\""), uid(&again, "button \"Envoyer\""));
    assert!(again.contains("paragraph"));

    let filled = call(
        &bench,
        "fill_form",
        json!({ "elements": [
            { "uid": uid(&snapshot, "textbox \"Nom\""), "value": "Ève" },
            { "uid": uid(&snapshot, "checkbox"), "value": "true" },
            { "uid": uid(&snapshot, "combobox"), "value": "Vert" },
        ], "includeSnapshot": true }),
    );
    assert!(filled.starts_with("Successfully filled out the form\n## Latest page snapshot"), "{filled}");
    assert!(filled.contains("checkbox \"D'accord\" checked") && filled.contains("value=\"Ève\"") && filled.contains("option \"Vert\" selected"), "{filled}");

    assert_eq!(call(&bench, "click", json!({ "uid": uid(&snapshot, "textbox \"Note\"") })), "Successfully clicked on the element");
    assert_eq!(call(&bench, "type_text", json!({ "text": "un\ndeux" })), "Typed text \"un\ndeux\"");
    call(&bench, "press_key", json!({ "key": "Backspace" }));
    call(&bench, "press_key", json!({ "key": "Control+b" }));
    assert_eq!(status(&bench), "\"ctrl b\"");

    // Entrée dans un champ envoie le formulaire ; Tab passe au champ suivant.
    call(&bench, "click", json!({ "uid": uid(&snapshot, "textbox \"Nom\"") }));
    assert_eq!(call(&bench, "press_key", json!({ "key": "Enter" })), "Successfully pressed key: Enter");
    assert_eq!(status(&bench), "\"envoyé nom=%C3%88ve&note=un%0Adeu&ok=on&code=abc&couleur=v\"");
    call(&bench, "press_key", json!({ "key": "Tab" }));
    let focused = call(&bench, "take_snapshot", json!({}));
    assert!(focused.contains("textbox \"Note\" focusable focused multiline"), "{focused}");

    call(&bench, "fill", json!({ "uid": uid(&snapshot, "textbox \"Riche\""), "value": "après" }));
    assert!(call(&bench, "get_page_text", json!({})).contains("après"));
    call(&bench, "click", json!({ "uid": uid(&snapshot, "button \"Double\""), "dblClick": true }));
    assert_eq!(status(&bench), "\"double\"");
    call(&bench, "hover", json!({ "uid": uid(&snapshot, "textbox \"Riche\"") }));
    assert_eq!(status(&bench), "\"survol\"");
    call(&bench, "click", json!({ "uid": uid(&snapshot, "Bouton du cadre") }));
    assert!(call(&bench, "take_snapshot", json!({})).contains("button \"touché\""));

    let refused = |name, args| run(&bench, name, args).unwrap_err();
    assert!(refused("click", json!({ "uid": uid(&snapshot, "button \"Éteint\"") })).contains("disabled"));
    assert!(refused("fill", json!({ "uid": uid(&snapshot, "combobox"), "value": "Bleu" })).contains("Could not find option with text \"Bleu\""));
    assert!(refused("fill", json!({ "uid": uid(&snapshot, "checkbox"), "value": "oui" })).contains("require \"true\" or \"false\""));
    assert!(refused("click", json!({ "uid": "9_99" })).contains("\"9_99\" not found"));
}

#[test]
fn pages_open_navigate_and_close() {
    let bench = open("/");
    let list = call(&bench, "list_pages", json!({}));
    assert_eq!(list, format!("## Pages\n1: Essai ({}) [selected]", bench.url("/")));
    let snapshot = call(&bench, "take_snapshot", json!({}));

    let anchor = call(&bench, "click", json!({ "uid": uid(&snapshot, "link \"En bas\"") }));
    assert!(anchor.contains(&format!("Page navigated to {} within the same document.", bench.url("/#bas"))), "{anchor}");
    let next = call(&bench, "click", json!({ "uid": uid(&snapshot, "link \"Suite\""), "includeSnapshot": true }));
    assert!(next.contains(&format!("Page navigated to {}.", bench.url("/suite"))) && next.contains("heading \"Page suivante\""), "{next}");
    // Un uid de la page quittée ne désigne rien dans la nouvelle.
    assert!(run(&bench, "click", json!({ "uid": uid(&snapshot, "link \"Suite\"") })).unwrap_err().contains("not found"));

    let back = call(&bench, "navigate_page", json!({ "type": "back" }));
    assert!(back.starts_with(&format!("Successfully navigated back to {}", bench.url("/"))), "{back}");
    assert!(call(&bench, "navigate_page", json!({ "type": "reload" })).starts_with("Successfully reloaded the page."));
    let nowhere = call(&bench, "navigate_page", json!({ "type": "url", "url": "http://127.0.0.1:1/" }));
    assert!(nowhere.starts_with("Unable to navigate in the selected page: "), "{nowhere}");
    assert!(run(&bench, "navigate_page", json!({ "url": bench.url("/"), "initScript": "1" })).unwrap_err().contains("initScript"));

    let opened = call(&bench, "new_page", json!({ "url": bench.url("/suite") }));
    assert!(opened.contains(&format!("2: Suite ({}) [selected]", bench.url("/suite"))), "{opened}");
    assert!(call(&bench, "select_page", json!({ "pageId": 1 })).contains("[selected]\n2: Suite"));
    let resized = call(&bench, "resize_page", json!({ "pageId": 2, "width": 500, "height": 400 }));
    assert!(resized.starts_with("## Pages"));
    let size = call(&bench, "evaluate_script", json!({ "pageId": 2, "function": "() => [innerWidth, innerHeight]" }));
    assert_eq!(size, "Script ran on page and returned:\n```json\n[500,400]\n```");
    assert!(!call(&bench, "close_page", json!({ "pageId": 2 })).contains("Suite"));
    assert!(call(&bench, "close_page", json!({ "pageId": 1 })).starts_with("The last open page cannot be closed."));
    assert_eq!(call(&bench, "open_devtools", json!({})), "DevTools window opened successfully.");
}

#[test]
fn scripts_console_and_requests() {
    let bench = open("/");
    let value = |args: Value| call(&bench, "evaluate_script", args).split('\n').nth(2).unwrap().to_owned();
    assert_eq!(value(json!({ "function": "async () => { await new Promise(r => setTimeout(r, 80)); return {a: [1, null]}; };" })), "{\"a\":[1,null]}");
    assert_eq!(value(json!({ "function": "() => {}" })), "undefined");
    assert_eq!(value(json!({ "function": "() => [confirm('?'), prompt('?', 'x')]", "dialogAction": "dismiss" })), "[false,null]");
    assert_eq!(value(json!({ "function": "() => [confirm('?'), prompt('?', 'x')]", "dialogAction": "Ève" })), "[true,\"Ève\"]");
    assert_eq!(value(json!({ "function": "const a = 2; a * 21", "format": "script" })), "42");
    let snapshot = call(&bench, "take_snapshot", json!({}));
    assert_eq!(value(json!({ "function": "(el) => el.tagName", "args": [uid(&snapshot, "heading")] })), "\"H1\"");
    let refused = |args| run(&bench, "evaluate_script", args).unwrap_err();
    assert_eq!(refused(json!({ "function": "() => { throw new TypeError('non') }" })), "TypeError: non");
    assert!(refused(json!({ "function": "() => {{" })).contains("SyntaxError") || refused(json!({ "function": "() => {{" })).contains("Unexpected"));
    assert!(refused(json!({})).starts_with("Specify exactly one"));

    assert_eq!(call(&bench, "wait_for", json!({ "text": ["absent", "Un paragraphe"] })).lines().next().unwrap(), "Element matching one of [\"absent\",\"Un paragraphe\"] found.");
    call(&bench, "wait_for", json!({ "text": ["Texte caché"] }));
    let hidden = run(&bench, "wait_for", json!({ "text": ["Texte caché"], "visible": true, "timeout": 300 })).unwrap_err();
    assert!(hidden.starts_with("Timed out after waiting 300ms."), "{hidden}");

    call(&bench, "evaluate_script", json!({ "function": "() => { console.log('même'); console.log('même'); console.warn('objet', {a: 1}); }" }));
    let broken = call(&bench, "click", json!({ "uid": uid(&snapshot, "button \"Casse\"") }));
    assert!(broken.contains("## Console errors during this call\nmsgid=4 [error] Uncaught Error: raté (0 args)"), "{broken}");
    let messages = call(&bench, "list_console_messages", json!({}));
    assert!(messages.starts_with("## Console messages\nShowing 1-3 of 3 (Page 1 of 1).\nmsgid=1 [log] même (1 args) [2 times]\nmsgid=3 [warn] objet {\"a\":1} (2 args)"), "{messages}");
    assert!(call(&bench, "list_console_messages", json!({ "types": ["info"] })).contains("<no console messages found>"));
    let one = call(&bench, "get_console_message", json!({ "msgid": 3 }));
    assert!(one.starts_with("ID: 3\nMessage: warn> objet {\"a\":1}\n### Arguments\nArg #0: objet\nArg #1: {\"a\":1}\n### Stack trace\nat "), "{one}");

    let fetched = json!({ "function": "async () => { await fetch('/donnees.json', {method: 'POST', body: 'x'}); await fetch('/rien.json'); await fetch('http://127.0.0.1:1/').catch(() => 0); }" });
    call(&bench, "evaluate_script", fetched);
    let requests = call(&bench, "list_network_requests", json!({}));
    for line in [
        format!("reqid=1 GET {} [200]", bench.url("/")),
        format!("POST {} [200]", bench.url("/donnees.json")),
        format!("GET {} [404]", bench.url("/rien.json")),
        "GET http://127.0.0.1:1/ [net::ERR_FAILED]".to_owned(),
    ] {
        assert!(requests.contains(&line), "« {line} » absent de\n{requests}");
    }
    assert!(call(&bench, "list_network_requests", json!({ "resourceTypes": ["fetch"], "pageSize": 1 })).contains("Showing 1-1 of 3 (Page 1 of 3).\nNext page: 1"));

    // Une page qui interdit `eval`.
    call(&bench, "navigate_page", json!({ "url": bench.url("/stricte") }));
    assert_eq!(value(json!({ "function": "() => document.title" })), "\"Stricte\"");
    assert_eq!(value(json!({ "function": "1 + 1", "format": "script" })), "2");
}

#[test]
fn screenshots_are_cut_and_assembled() {
    let bench = open("/");
    let shot = |args: Value| {
        let output = run(&bench, "take_screenshot", args).unwrap();
        let (mime, data) = output.images[0].clone();
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
        (output.text, mime, image::load_from_memory(&bytes).unwrap().into_rgb8())
    };
    let (text, mime, view) = shot(json!({}));
    assert_eq!((text.as_str(), mime.as_str()), ("Took a screenshot of the current page's viewport.", "image/png"));
    let (text, _, full) = shot(json!({ "fullPage": true }));
    assert_eq!(text, "Took a screenshot of the full current page.");
    assert_eq!(full.width(), view.width());
    assert!(full.height() > 2 * view.height() && full.height() > 2500, "{}", full.height());
    // La barre fixe n'est qu'en haut, et la page finit en bleu.
    assert_eq!(full.get_pixel(5, 5).0, [0, 170, 0]);
    assert!((view.height()..full.height()).all(|y| full.get_pixel(5, y).0 != [0, 170, 0]));
    assert!(full.get_pixel(5, full.height() - 80).0[2] > 240);

    let snapshot = call(&bench, "take_snapshot", json!({}));
    let square = uid(&snapshot, "Carré bleu");
    let (text, mime, cut) = shot(json!({ "uid": square, "format": "jpeg", "quality": 90 }));
    assert_eq!((text, mime.as_str()), (format!("Took a screenshot of node with uid \"{square}\"."), "image/jpeg"));
    assert!(cut.width().abs_diff(60) <= 1 && cut.height().abs_diff(40) <= 1, "{:?}", cut.dimensions());
    let [red, _, blue] = cut.get_pixel(30, 20).0;
    assert!(red < 20 && blue > 235);

    let path = std::env::temp_dir().join(format!("titanfox-repli-{}.webp", std::process::id()));
    let saved = call(&bench, "take_screenshot", json!({ "format": "webp", "filePath": path }));
    assert!(saved.ends_with(&format!("Saved screenshot to {}.", path.display())), "{saved}");
    assert!(std::fs::read(&path).unwrap().starts_with(b"RIFF"));
    let _ = std::fs::remove_file(path);
}
