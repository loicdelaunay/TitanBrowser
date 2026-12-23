//! Outils d'interaction, essayés dans un vrai Chromium.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use titanfox_mcp::Backend;
use titanfox_mcp::chromium::Bench;
use titanfox_mcp::keys::Access;

type Routes = &'static [(&'static str, &'static str, &'static str)];

/// Ouvre la première page du site d'essai.
fn open(routes: Routes) -> Bench {
    let bench = Bench::new(true, routes);
    ok(&bench, "new_page", json!({ "url": bench.url(routes[0].0) }));
    bench
}

fn ok(bench: &Bench, name: &str, args: Value) -> String {
    bench.call(name, args.clone()).unwrap_or_else(|error| panic!("{name} {args} : {error}"))
}

fn err(bench: &Bench, name: &str, args: Value) -> String {
    match bench.call(name, args.clone()) {
        Ok(text) => panic!("{name} {args} aurait dû échouer : {text}"),
        Err(error) => error,
    }
}

/// uid de l'élément dont la ligne contient `what`, d'après un nouvel instantané.
fn uid(bench: &Bench, what: &str) -> String {
    let snapshot = ok(bench, "take_snapshot", json!({}));
    let line = snapshot.lines().find(|line| line.contains(what)).unwrap_or_else(|| panic!("« {what} » absent :\n{snapshot}"));
    line.trim().strip_prefix("uid=").and_then(|line| line.split(' ').next()).expect("uid").to_owned()
}

fn click(bench: &Bench, what: &str) -> String {
    ok(bench, "click", json!({ "uid": uid(bench, what) }))
}

/// Valeur d'une expression JavaScript de la page.
fn js(bench: &Bench, expression: &str) -> Value {
    let text = ok(bench, "evaluate_script", json!({ "function": format!("() => ({expression})"), "waitForStableDom": false }));
    let json = text.split("```json\n").nth(1).and_then(|text| text.split("\n```").next()).unwrap_or_else(|| panic!("{text}"));
    serde_json::from_str(json).unwrap_or(Value::Null)
}

#[test]
fn a_frame_of_another_site_is_seen_and_driven() {
    let bench = open(&[
        (
            "/",
            "text/html",
            "<title>Page</title><h1>Accueil</h1><div style='height:1500px'></div>
             <script>document.write('<iframe style=\"border:7px solid;padding:9px;width:500px;height:400px\" src=\"http://localhost:' + location.port + '/cadre\"></iframe>')</script>",
        ),
        (
            "/cadre",
            "text/html",
            "<title>Cadre</title><p>Bonjour du cadre<p><button onclick='this.textContent = `reçu`'>Envoyer</button><input aria-label=Ville>
             <script>document.write('<iframe height=200 src=\"http://127.0.0.1:' + location.port + '/fond\"></iframe>')</script>",
        ),
        ("/fond", "text/html", "<title>Fond</title><button onclick='this.textContent = `touché`'>Au fond</button>"),
    ]);
    let first = ok(&bench, "take_snapshot", json!({}));
    for part in
        ["## Latest page snapshot\nuid=", "RootWebArea \"Page\"", "heading \"Accueil\" level=\"1\"", "RootWebArea \"Cadre\"", "button \"Au fond\""]
    {
        assert!(first.contains(part), "{part} absent :\n{first}");
    }
    // Les uid ne changent pas d'un instantané à l'autre.
    assert_eq!(first, ok(&bench, "take_snapshot", json!({})));

    click(&bench, "button \"Envoyer\"");
    click(&bench, "button \"Au fond\"");
    // Le clavier suit le focus jusque dans le cadre.
    click(&bench, "textbox \"Ville\"");
    ok(&bench, "type_text", json!({ "text": "Lyon" }));
    let after = ok(&bench, "take_snapshot", json!({}));
    for part in ["button \"reçu\"", "button \"touché\"", "textbox \"Ville\" focusable focused value=\"Lyon\""] {
        assert!(after.contains(part), "{part} absent :\n{after}");
    }
    let read = ok(&bench, "evaluate_script", json!({ "function": "el => el.ownerDocument.title", "args": [uid(&bench, "reçu")] }));
    assert!(read.contains("\"Cadre\""), "{read}");
    let mixed = json!({ "function": "(a, b) => 1", "args": [uid(&bench, "reçu"), uid(&bench, "Accueil")] });
    assert!(err(&bench, "evaluate_script", mixed).contains("different frames"));
    ok(&bench, "wait_for", json!({ "text": ["Bonjour du cadre"], "visible": true }));
}

#[test]
fn a_click_reaches_what_can_be_reached() {
    let bench = open(&[(
        "/",
        "text/html",
        "<style>.voile{position:fixed;left:0;top:0;width:200px;height:60px;background:red} button{position:absolute;left:10px;width:150px;height:30px}
          .case input{position:absolute;opacity:0;width:0;height:0;display:none}</style>
         <button style='top:10px' onclick='log.textContent += `dessous `'>Dessous</button>
         <button style='top:10px;width:900px' onclick='log.textContent += `large `'>Large</button>
         <button style='top:90px' disabled>Gris</button>
         <button style='top:130px' ondblclick='log.textContent += `double `'>Double</button>
         <label class=case style='position:absolute;top:170px'><input type=checkbox id=c>Dessinée</label>
         <button style='top:3000px' onclick='log.textContent += `loin `'>Loin</button>
         <p id=log style='margin-top:250px'></p><div id=voile class=voile></div>",
    )]);
    let target = uid(&bench, "\"Dessous\"");
    let start = Instant::now();
    let error = err(&bench, "click", json!({ "uid": target }));
    assert!(error.contains("is covered by <div#voile.voile>") || error.contains("is covered by <button>"), "{error}");
    assert!(start.elapsed().as_secs() < 8);
    // Recouvert en partie : le clic vise ce qui dépasse.
    click(&bench, "\"Large\"");
    click(&bench, "\"Loin\"");
    ok(&bench, "click", json!({ "uid": uid(&bench, "\"Double\""), "dblClick": true }));
    assert_eq!(js(&bench, "log.textContent"), "large loin double ");
    assert!(err(&bench, "click", json!({ "uid": uid(&bench, "\"Gris\"") })).contains("is disabled"));
    // Une case cachée derrière son libellé reste cochable.
    let label = uid(&bench, "\"Dessinée\"");
    ok(&bench, "click", json!({ "uid": label }));
    assert_eq!(js(&bench, "c.checked"), true);
    assert!(err(&bench, "click", json!({ "uid": "999_1" })).contains("take_snapshot"));
}

#[test]
fn a_dialog_never_blocks_the_assistant() {
    let bench = open(&[(
        "/",
        "text/html",
        "<title>T</title><button onclick='r.textContent = String(confirm(`Sûr ?`))'>Confirmer</button>
         <button onclick='r.textContent = prompt(`Nom ?`, `Zoé`)'>Nommer</button><p id=r>rien</p>",
    )]);
    let button = uid(&bench, "Confirmer");
    let start = Instant::now();
    let reply = ok(&bench, "click", json!({ "uid": button }));
    assert!(start.elapsed().as_secs() < 5);
    assert!(reply.starts_with("The element was clicked and it opened a dialog.\n# Open dialog\nconfirm: Sûr ?.\nCall handle_dialog"), "{reply}");
    assert!(err(&bench, "take_snapshot", json!({})).contains("confirm: Sûr ?"));
    assert!(ok(&bench, "handle_dialog", json!({ "action": "accept" })).starts_with("Successfully accepted the dialog\n## Pages"));
    assert_eq!(js(&bench, "r.textContent"), "true");
    assert!(err(&bench, "handle_dialog", json!({ "action": "accept" })).contains("No open dialog found"));

    assert!(click(&bench, "Nommer").contains("prompt: Nom ? (default value: \"Zoé\")."));
    ok(&bench, "handle_dialog", json!({ "action": "accept", "promptText": "Ana" }));
    assert_eq!(js(&bench, "r.textContent"), "Ana");

    // Un dialogue ouvert dès le chargement d'une page neuve.
    let early = "data:text/html,<title>Vif</title><script>alert('vite')</script>";
    assert!(ok(&bench, "new_page", json!({ "url": early })).starts_with("# Open dialog\nalert: vite."));
    ok(&bench, "handle_dialog", json!({ "action": "dismiss" }));

    // Un script répond lui-même aux dialogues qu'il ouvre.
    let asked = |answer: &str| ok(&bench, "evaluate_script", json!({ "function": "() => [confirm('?'), prompt('?')]", "dialogAction": answer }));
    assert!(asked("dismiss").contains("[false,null]"));
    assert!(asked("Léa").contains("[true,\"Léa\"]"));
}

#[test]
fn leaving_a_page_that_objects() {
    let bench = open(&[
        ("/", "text/html", "<title>Un</title><button>Toucher</button><script>onbeforeunload = event => event.preventDefault()</script>"),
        ("/deux", "text/html", "<title>Deux</title><script>document.title += window.injecté ?? ''</script>"),
    ]);
    // Sans geste de l'utilisateur, la page n'a pas le droit de retenir.
    click(&bench, "Toucher");
    let reply = ok(&bench, "navigate_page", json!({ "url": bench.url("/deux"), "handleBeforeUnload": "dismiss" }));
    assert!(reply.contains("Unable to navigate") && reply.contains("Dismissed a beforeunload dialog."), "{reply}");
    assert_eq!(js(&bench, "document.title"), "Un");
    click(&bench, "Toucher");
    let reply = ok(&bench, "navigate_page", json!({ "url": bench.url("/deux"), "initScript": "window.injecté = ' bis'" }));
    assert!(reply.contains("Successfully navigated to") && reply.contains("Accepted a beforeunload dialog."), "{reply}");
    assert!(reply.contains("Deux bis"), "{reply}");

    let back = ok(&bench, "navigate_page", json!({ "type": "back" }));
    assert!(back.contains(&format!("Successfully navigated back to {}", bench.url("/"))), "{back}");
    assert!(ok(&bench, "navigate_page", json!({ "type": "forward" })).contains("Successfully navigated forward to"));
    assert!(ok(&bench, "navigate_page", json!({ "type": "forward" })).contains("not found"));
    let reloaded = ok(&bench, "navigate_page", json!({ "type": "reload", "ignoreCache": true }));
    assert!(reloaded.contains("Successfully reloaded the page.") && !reloaded.contains("bis"), "{reloaded}");
    let failed = ok(&bench, "navigate_page", json!({ "url": "http://127.0.0.1:9/" }));
    assert!(failed.contains("Unable to navigate in the selected page: net::ERR_"), "{failed}");
}

#[test]
fn forms_are_filled() {
    let bench = open(&[(
        "/",
        "text/html",
        "<label>Nom <input id=nom value=ancien></label><label>Mémo <textarea id=memo></textarea></label>
         <label>Pays <select id=pays><option value=fr>France<option value=be>Belgique</select></label>
         <label><input type=checkbox id=ok> Accord</label>
         <label><input type=radio name=t id=petit checked> Petit</label><label><input type=radio name=t id=grand> Grand</label>
         <label>Jour <input type=date id=jour></label><label>Son <input type=range id=son max=10></label>
         <label>Âge <input type=number id=age></label>
         <div id=note contenteditable role=textbox aria-label=Note>vieux</div><p>Bas</p>
         <script>
           // Champ surveillé, à la manière de React : une valeur posée sans vraie saisie passe inaperçue.
           const field = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
           let known = nom.value, events = [];
           Object.defineProperty(nom, 'value', { get() { return field.get.call(this) }, set(v) { known = v; field.set.call(this, v) } });
           nom.oninput = () => { if (nom.value !== known) { known = nom.value; events.push(known) } };
           pays.onchange = () => events.push(pays.value);
         </script>",
    )]);
    let snapshot = ok(&bench, "take_snapshot", json!({}));
    let of = |what: &str| {
        let line = snapshot.lines().find(|line| line.contains(what)).unwrap_or_else(|| panic!("{what} :\n{snapshot}"));
        line.trim().trim_start_matches("uid=").split(' ').next().unwrap().to_owned()
    };
    let long = "Une phrase assez longue. ".repeat(10);
    let reply = ok(
        &bench,
        "fill_form",
        json!({ "elements": [
            { "uid": of("textbox \"Nom\""), "value": "Zoé" },
            { "uid": of("textbox \"Mémo\""), "value": "un\ndeux" },
            { "uid": of("combobox \"Pays\""), "value": "Belgique" },
            { "uid": of("checkbox \"Accord\""), "value": "true" },
            { "uid": of("radio \"Grand\""), "value": "true" },
            { "uid": of("Date \"Jour\""), "value": "2026-02-03" },
            { "uid": of("slider \"Son\""), "value": "7" },
            { "uid": of("spinbutton \"Âge\""), "value": 42 },
            { "uid": of("textbox \"Note\""), "value": "neuf" },
        ], "includeSnapshot": true }),
    );
    assert!(reply.starts_with("Successfully filled out the form\n## Latest page snapshot"), "{reply}");
    assert_eq!(
        js(&bench, "[nom.value, memo.value, pays.value, ok.checked, grand.checked, jour.value, son.value, age.value, note.innerText, events.at(-1)]"),
        json!(["Zoé", "un\ndeux", "be", true, true, "2026-02-03", "7", "42", "neuf", "be"])
    );
    let fill = |what: &str, value: &str| bench.call("fill", json!({ "uid": of(what), "value": value }));
    fill("textbox \"Nom\"", &long).unwrap();
    assert_eq!(js(&bench, "[nom.value, events.at(-1)]"), json!([long, long]));
    fill("textbox \"Nom\"", "").unwrap();
    assert_eq!(js(&bench, "nom.value"), "");
    // Déjà cochée : rien ne change.
    fill("checkbox \"Accord\"", "true").unwrap();
    assert_eq!(js(&bench, "ok.checked"), true);
    ok(&bench, "click", json!({ "uid": of("option \"France\"") }));
    assert_eq!(js(&bench, "pays.value"), "fr");
    assert!(fill("combobox \"Pays\"", "Suisse").unwrap_err().contains("France, Belgique"));
    assert!(fill("checkbox \"Accord\"", "oui").unwrap_err().contains("true"));
    assert!(fill("Date \"Jour\"", "demain").unwrap_err().contains("demain"));
    assert!(fill("\"Bas\"", "x").is_err());
}

#[test]
fn keys_are_pressed() {
    let bench = open(&[(
        "/",
        "text/html",
        "<input id=a value=abc><input id=b><p id=log></p>
         <script>addEventListener('keydown', e => { log.textContent += `${e.ctrlKey ? 'C' : ''}${e.shiftKey ? 'S' : ''}${e.key} ` }); a.focus()</script>",
    )]);
    ok(&bench, "press_key", json!({ "key": "Control+A" }));
    assert_eq!(ok(&bench, "type_text", json!({ "text": "Été 1", "submitKey": "Tab" })), "Typed text \"Été 1 + Tab\"");
    assert_eq!(js(&bench, "[a.value, document.activeElement.id]"), json!(["Été 1", "b"]));
    ok(&bench, "press_key", json!({ "key": "Shift+Tab" }));
    assert_eq!(js(&bench, "document.activeElement.id"), "a");
    assert_eq!(ok(&bench, "press_key", json!({ "key": "Control+Shift+K" })), "Successfully pressed key: Control+Shift+K");
    assert!(js(&bench, "log.textContent").as_str().unwrap().ends_with("CSShift CSK "));
    assert!(err(&bench, "press_key", json!({ "key": "Entrée" })).contains("is invalid"));
}

#[test]
fn files_are_sent_only_with_the_right() {
    let bench = open(&[(
        "/",
        "text/html",
        "<label>Pièce <input type=file id=un></label><input type=file id=lot multiple hidden><button onclick='lot.click()'>Joindre</button><p>Rien</p>",
    )]);
    let dir = std::env::temp_dir().join(format!("titanfox-mcp-envoi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let [a, b] = ["a.txt", "b.txt"].map(|name| {
        std::fs::write(dir.join(name), "essai").unwrap();
        dir.join(name).display().to_string()
    });
    let send = |what: &str, files: Value| bench.call("upload_file", json!({ "uid": uid(&bench, what), "filePaths": files }));
    assert_eq!(send("\"Pièce\"", json!([a])).unwrap(), format!("File uploaded from {a}."));
    assert!(send("\"Pièce\"", json!([a, b])).unwrap_err().contains("Multiple file uploads"));
    send("\"Joindre\"", json!([a, b])).unwrap();
    assert_eq!(js(&bench, "[...un.files, ...lot.files].map(f => f.name)"), json!(["a.txt", "a.txt", "b.txt"]));
    assert!(send("\"Rien\"", json!([a])).unwrap_err().contains("file chooser"));
    assert!(send("\"Pièce\"", json!(["/nulle/part"])).unwrap_err().contains("introuvable"));

    // Sans le droit sur les fichiers, ni envoi, ni enregistrement, ni file://.
    let access = Access { control: true, files: false, lan: false };
    let refused = |name: &str, args: Value| {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let reply = bench.server.handle(&message, access).unwrap();
        assert_eq!(reply["result"]["isError"], true, "{name} : {reply}");
        assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("fichiers"), "{reply}");
    };
    refused("upload_file", json!({ "uid": uid(&bench, "\"Pièce\""), "filePaths": [a] }));
    refused("take_screenshot", json!({ "filePath": a }));
    refused("evaluate_script", json!({ "sourcePath": a }));
    refused("navigate_page", json!({ "url": format!("file://{a}") }));
    refused("new_page", json!({ "url": format!("view-source:file://{a}") }));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Largeur et hauteur d'une image PNG.
fn png_size(data: &[u8]) -> (u32, u32) {
    let side = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
    (side(16), side(20))
}

#[test]
fn screenshots_of_all_kinds() {
    let bench = open(&[(
        "/",
        "text/html",
        "<style>body{margin:0;height:2500px}</style><button style='position:absolute;left:20px;top:2000px;width:120px;height:40px;border:0'>Cible</button>",
    )]);
    let shot = |args: Value| {
        let reply = bench.raw("take_screenshot", args);
        assert_eq!(reply["isError"], false, "{reply}");
        let image = &reply["content"][1];
        let text = reply["content"][0]["text"].as_str().unwrap().to_owned();
        (text, image["mimeType"].as_str().unwrap_or_default().to_owned(), STANDARD.decode(image["data"].as_str().unwrap_or_default()).unwrap())
    };
    let view: Vec<u32> = serde_json::from_value(js(&bench, "[innerWidth, innerHeight]")).unwrap();
    let (text, mime, data) = shot(json!({}));
    assert_eq!(
        (text.as_str(), mime.as_str(), png_size(&data)),
        ("Took a screenshot of the current page's viewport.", "image/png", (view[0], view[1]))
    );
    let (text, _, data) = shot(json!({ "fullPage": true, "omitBackground": true }));
    assert_eq!((text.as_str(), png_size(&data).1), ("Took a screenshot of the full current page.", 2500));
    // Type de couleur 6 : l'image garde sa transparence.
    assert_eq!(data[25], 6);
    let target = uid(&bench, "Cible");
    let (text, _, data) = shot(json!({ "uid": target }));
    assert_eq!((text, png_size(&data)), (format!("Took a screenshot of node with uid \"{target}\"."), (120, 40)));
    let (_, mime, data) = shot(json!({ "format": "jpeg", "quality": 30 }));
    assert_eq!((mime.as_str(), &data[..2]), ("image/jpeg", &[0xFF, 0xD8][..]));
    assert_eq!(shot(json!({ "format": "webp" })).1, "image/webp");
    assert!(err(&bench, "take_screenshot", json!({ "uid": target, "fullPage": true })).contains("not allowed"));

    let path = std::env::temp_dir().join(format!("titanfox-mcp-capture-{}", std::process::id())).join("page.txt");
    let (text, _, _) = shot(json!({ "filePath": path }));
    let saved = path.with_extension("png");
    assert!(text.contains(&format!("Saved screenshot to {}.", saved.display())), "{text}");
    assert_eq!(png_size(&std::fs::read(&saved).unwrap()).0, view[0]);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_phone_is_emulated() {
    let bench = open(&[
        (
            "/",
            "text/html",
            "<meta name=viewport content='width=device-width'><title>T</title>
             <script>document.write('<iframe src=\"http://localhost:' + location.port + '/cadre\"></iframe>')</script>",
        ),
        ("/cadre", "text/html", "<p>Agent</p>"),
    ]);
    let reply = ok(
        &bench,
        "emulate",
        json!({
            "viewport": "400x700x2,mobile,touch", "userAgent": "Essai/1", "colorScheme": "dark", "prefersReducedMotion": "reduce",
            "cpuThrottlingRate": 2, "networkConditions": "Fast 4G", "geolocation": "48.8,2.3",
        }),
    );
    assert_eq!(
        reply,
        "Emulation configured successfully\nEmulating network conditions: Fast 4G\nDefault navigation timeout set to 20000 ms\n\
         Emulating geolocation: latitude=48.8, longitude=2.3\n\
         Emulating viewport: {\"deviceScaleFactor\":2,\"isMobile\":true,\"hasTouch\":true,\"isLandscape\":false,\"width\":400,\"height\":700}\n\
         Emulating user agent: Essai/1\nEmulating CPU throttling: 2x slowdown\nEmulating color scheme: dark\nEmulating prefers-reduced-motion: reduce"
    );
    let seen = "[innerWidth, devicePixelRatio, 'ontouchstart' in window, matchMedia('(prefers-color-scheme: dark)').matches,
        matchMedia('(prefers-reduced-motion: reduce)').matches, navigator.userAgent]";
    assert_eq!(js(&bench, seen), json!([400, 2, true, true, true, "Essai/1"]));
    // Le cadre d'un autre site aussi, bien que né du rechargement.
    let agent = json!({ "function": "el => navigator.userAgent", "args": [uid(&bench, "Agent")] });
    assert!(ok(&bench, "evaluate_script", agent).contains("Essai/1"));

    ok(&bench, "emulate", json!({ "networkConditions": "Offline" }));
    let online = "fetch('/').then(() => 'oui', () => 'non')";
    assert_eq!(js(&bench, online), "non");
    assert_eq!(ok(&bench, "emulate", json!({})), "Emulation configured successfully");
    assert_eq!(js(&bench, online), "oui");
    let after = js(&bench, seen);
    assert!(after[0] != 400 && after[3] == false && after[5] != "Essai/1", "{after}");
    assert!(err(&bench, "emulate", json!({ "viewport": "grand" })).contains("illisible"));
}

#[test]
fn a_text_is_awaited() {
    let bench = open(&[(
        "/",
        "text/html",
        "<title>T</title><p hidden>Secrètement là</p><button aria-label='Fermer la fenêtre'>x</button><p id=p></p>
         <script>const later = 'Pas encore'; setTimeout(() => { p.innerHTML = 'Enfin <b>arrivé</b>' }, 700)</script>",
    )]);
    let reply = ok(&bench, "wait_for", json!({ "text": ["Jamais", "Enfin arrivé"] }));
    assert!(reply.starts_with("Element matching one of [\"Jamais\",\"Enfin arrivé\"] found.\n## Latest page snapshot\nuid="), "{reply}");
    ok(&bench, "wait_for", json!({ "text": ["Fermer la fenêtre"], "timeout": 1000 }));
    ok(&bench, "wait_for", json!({ "text": ["Secrètement"], "timeout": 1000 }));
    assert!(err(&bench, "wait_for", json!({ "text": ["Secrètement"], "timeout": 300, "visible": true })).contains("300ms"));
    // Le code de la page n'est pas son texte.
    err(&bench, "wait_for", json!({ "text": ["Pas encore"], "timeout": 300 }));
}

#[test]
fn scripts_run_in_the_page() {
    let bench = open(&[("/", "text/html", "<title>T</title><h1>Titre</h1><script>var compte = 3</script>")]);
    let run = |args: Value| bench.call("evaluate_script", args);
    assert_eq!(run(json!({ "function": "async () => ({ a: compte, b: [1, null] }); // fin" })).unwrap_err(), "SyntaxError: Unexpected token ';'");
    assert_eq!(
        run(json!({ "function": "async () => ({ a: compte, b: [1, null] });" })).unwrap(),
        "Script ran on page and returned:\n```json\n{\"a\":3,\"b\":[1,null]}\n```"
    );
    assert!(run(json!({ "function": "() => undefined" })).unwrap().contains("\nundefined\n"));
    assert!(run(json!({ "function": "() => { throw new Error('boum') }" })).unwrap_err().contains("Error: boum"));
    assert!(run(json!({ "function": "() => Promise.reject({ code: 4 })" })).unwrap_err().contains("{\"code\":4}"));
    assert!(run(json!({ "function": "compte = 5; [compte, 'x']", "format": "script" })).unwrap().contains("[5,\"x\"]"));
    assert!(run(json!({ "function": "'é' + 1", "format": "script" })).unwrap().contains("\"é1\""));
    assert!(run(json!({ "function": "el => el.outerHTML", "args": [uid(&bench, "Titre")] })).unwrap().contains("<h1>Titre</h1>"));
    let moved = run(json!({ "function": "() => { location.hash = 'bas' }" })).unwrap();
    assert!(moved.ends_with(&format!("Page navigated to {} within the same document.", bench.url("/#bas"))), "{moved}");
}

#[test]
fn elements_are_dragged() {
    let bench = open(&[(
        "/",
        "text/html",
        "<div id=d draggable=true role=button aria-label=Carte style='width:80px;height:40px;background:red'>c</div>
         <div id=z role=button aria-label=Zone style='margin-top:200px;width:200px;height:100px;background:blue'>z</div><p id=log></p>
         <script>
           d.ondragstart = e => e.dataTransfer.setData('text/plain', 'carte');
           z.ondragover = e => e.preventDefault();
           z.ondrop = e => { e.preventDefault(); log.textContent = 'reçu ' + e.dataTransfer.getData('text/plain') };
         </script>",
    )]);
    let args = json!({ "from_uid": uid(&bench, "\"Carte\""), "to_uid": uid(&bench, "\"Zone\"") });
    assert_eq!(ok(&bench, "drag", args), "Successfully dragged an element");
    assert_eq!(js(&bench, "log.textContent"), "reçu carte");
}

#[test]
fn pages_open_change_and_close() {
    let bench = open(&[
        (
            "/",
            "text/html",
            "<title>Accueil</title><a href=/suite>Suite</a> <a href=#bas>Bas</a> <a href=/suite target=_blank>Ailleurs</a> <p onmouseover='this.textContent = `vu`'>Survol</p>",
        ),
        ("/suite", "text/html", "<title>La suite</title><h1>Suite</h1>"),
    ]);
    let old = uid(&bench, "Survol");
    assert_eq!(ok(&bench, "hover", json!({ "uid": old })), "Successfully hovered over the element");
    uid(&bench, "vu");
    assert!(click(&bench, "\"Bas\"").ends_with("within the same document."));
    let opened = click(&bench, "\"Ailleurs\"");
    assert!(opened.contains("## Opened pages\n3: "), "{opened}");
    let moved = click(&bench, "\"Suite\"");
    assert_eq!(moved, format!("Successfully clicked on the element\nPage navigated to {}.", bench.url("/suite")));
    assert!(err(&bench, "click", json!({ "uid": old })).contains("take_snapshot"));

    assert!(ok(&bench, "select_page", json!({ "pageId": 1 })).contains("1: about:blank [selected]"));
    let start = Instant::now();
    assert!(err(&bench, "new_page", json!({ "url": "http://127.0.0.1:9/" })).starts_with("net::ERR_"));
    assert!(start.elapsed().as_secs() < 5);
    let pages = ok(&bench, "list_pages", json!({}));
    assert!(pages.starts_with("## Pages\n1: about:blank [selected]\n2: ") && !pages.contains("127.0.0.1:9"), "{pages}");
    ok(&bench, "resize_page", json!({ "pageId": 2, "width": 640, "height": 480 }));
    ok(&bench, "select_page", json!({ "pageId": 2 }));
    assert_eq!(js(&bench, "[innerWidth, innerHeight]"), json!([640, 480]));
    ok(&bench, "close_page", json!({ "pageId": 3 }));
    ok(&bench, "close_page", json!({ "pageId": 2 }));
    assert!(ok(&bench, "close_page", json!({ "pageId": 1 })).starts_with("The last open page cannot be closed."));
}

#[test]
fn the_tool_families_work_together() {
    let bench = Bench::new(
        true,
        &[(
            "/",
            "text/html",
            "<style>h1{color:rgb(1,2,3)}</style><title>T</title><h1>Titre</h1><button onclick='console.error(`raté`)'>Rater</button>
             <script>fetch('/absent')</script>",
        )],
    );
    // Les requêtes et les erreurs du premier chargement sont connues.
    let opened = ok(&bench, "new_page", json!({ "url": bench.url("/") }));
    assert!(opened.contains("## Console errors during this call\nmsgid="), "{opened}");
    assert!(ok(&bench, "list_network_requests", json!({})).contains("/absent"));
    let clicked = click(&bench, "Rater");
    assert!(clicked.contains("## Console errors during this call") && clicked.contains("[error] raté"), "{clicked}");
    assert!(!ok(&bench, "take_snapshot", json!({})).contains("Console errors"));
    // Les uid de l'instantané servent aux autres outils.
    let styles = ok(&bench, "get_css_styles", json!({ "uid": uid(&bench, "Titre") }));
    assert!(styles.contains("rgb(1, 2, 3)"), "{styles}");
}

/// Navigateur dont le nouvel onglet est une page interne, comme dans TitanFox.
struct NewTabInside(Arc<dyn Backend>);

impl Backend for NewTabInside {
    fn browser(&self, command: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        let mut reply = self.0.browser(command, args, timeout)?;
        let page = |page: &mut Value| page["web"] = json!(page["url"] != "about:blank");
        match &mut reply {
            Value::Array(pages) => pages.iter_mut().for_each(page),
            reply if command == "new_page" => page(reply),
            _ => {},
        }
        Ok(reply)
    }
    fn cdp(&self, page: u64, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.0.cdp(page, session, method, params, timeout)
    }
    fn watch(&self, page: u64, events: &[&str]) -> Result<(), String> {
        self.0.watch(page, events)
    }
    fn has_cdp(&self) -> bool {
        true
    }
}

#[test]
fn an_internal_page_leads_to_the_web() {
    let mut bench = Bench::new(true, &[("/", "text/html", "<title>Web</title>")]);
    bench.server.backend = Arc::new(NewTabInside(bench.server.backend.clone()));
    assert!(err(&bench, "take_snapshot", json!({})).contains("page interne"));
    let reply = ok(&bench, "navigate_page", json!({ "url": bench.url("/") }));
    assert!(reply.starts_with("Successfully navigated to") && reply.contains("1: Web"), "{reply}");
    assert!(ok(&bench, "new_page", json!({ "url": bench.url("/") })).contains("2: Web"));
    let failed = err(&bench, "new_page", json!({ "url": "http://127.0.0.1:9/" }));
    assert!(failed.starts_with("net::ERR_"), "{failed}");
}

#[test]
fn the_text_of_a_page_is_read() {
    let bench = open(&[(
        "/",
        "text/html",
        "<title>Journal</title><nav>Menu Accueil Contact</nav><article><h1>La nouvelle</h1><p id=p></p></article><footer>Mentions</footer>
         <script>p.textContent = 'Il était une fois. '.repeat(20)</script>",
    )]);
    let text = ok(&bench, "get_page_text", json!({}));
    assert!(text.starts_with(&format!("Title: Journal\nURL: {}\nSource element: <article>\n---\nLa nouvelle\n\nIl était", bench.url("/"))), "{text}");
    assert!(!text.contains("Mentions"));
    assert!(ok(&bench, "get_page_text", json!({ "maxChars": 20 })).contains("20 caractères sur"));
}

#[test]
fn a_read_only_key_only_looks() {
    let bench = open(&[("/", "text/html", "<title>T</title><button>B</button>")]);
    let access = Access { control: false, files: false, lan: false };
    let call = |name: &str, args: Value| {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        bench.server.handle(&message, access).unwrap()["result"]["isError"] == false
    };
    for name in ["list_pages", "take_snapshot", "take_screenshot", "get_page_text"] {
        assert!(call(name, json!({})), "{name}");
    }
    assert!(call("wait_for", json!({ "text": ["B"] })));
    for name in ["evaluate_script", "navigate_page", "click", "emulate", "press_key", "handle_dialog", "new_page", "close_page", "select_page"] {
        assert!(!call(name, json!({})), "{name}");
    }
}
