//! Outils d'observation (console, réseau, styles), essayés dans un vrai Chromium.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titanfox_mcp::chromium::Bench;
use titanfox_mcp::keys::Access;

const WAIT: Duration = Duration::from_secs(5);

const ROUTES: &[(&str, &str, &str)] = &[
    (
        "/",
        "text/html\nSet-Cookie: jeton=abc123\nSet-Cookie: autre=2",
        "<!DOCTYPE html><title>Essai</title><link rel=stylesheet href=/style.css><script src=/js/app.js></script>\
         <form><input></form><h1 id=titre class=grand style='margin-left: 3px'>Bonjour</h1>",
    ),
    ("/autre", "text/html", "<!DOCTYPE html><title>Autre</title><script>console.log('autre page')</script>"),
    ("/vide", "text/html", "<!DOCTYPE html><title>Vide</title>"),
    ("/cadre", "text/html", "<!DOCTYPE html><script>console.log('dans le cadre'); setInterval(() => fetch('/donnees.json?cadre'), 200)</script>"),
    (
        "/avec-cadre",
        "text/html",
        "<!DOCTYPE html><script>addEventListener('load', () => { const f = document.createElement('iframe'); \
         f.src = `http://localhost:${location.port}/cadre`; document.body.append(f) })</script><body>",
    ),
    (
        "/riche",
        "text/html",
        "<!DOCTYPE html><title>Riche</title><style>\n\
         @property --taille { syntax: '<length>'; inherits: false; initial-value: 2px; }\n\
         @keyframes tourne { from { opacity: 0.5; } to { opacity: 1; } }\n\
         .boite { container: boite / inline-size; --taille: 5px; font: italic 20px serif; }\n\
         @container boite (min-width: 10px) { p { color: teal; border: var(--taille) solid; } }\n\
         .boite { p { padding: 1px; couleur: red; animation: tourne 90s infinite; } }\n\
         ::selection { background: yellow; }\n\
         </style><div class=boite><p align=right>Texte</p></div>",
    ),
    ("/depart", "text/html\nLocation: /etape", ""),
    ("/etape", "text/html\nLocation: /vide", ""),
    ("/donnees.json", "application/json", "{\"prix\": 42}"),
    ("/csp", "text/html\nContent-Security-Policy: script-src 'self'", "<!DOCTYPE html><title>CSP</title><script>1</script><script src=/js/app.js></script>"),
    (
        "/js/app.js",
        "text/javascript",
        "// Script d'essai\n\
         function total(panier) {\n\
         \x20 const somme = panier.reduce((a, b) => a + b, 0)\n\
         \x20 return somme\n\
         }\n\
         function casse() {\n\
         \x20 throw new Error('boum', { cause: new TypeError('origine') })\n\
         }\n\
         console.log('chargé')\n",
    ),
    (
        "/style.css",
        "text/css",
        ":root { --marque: rgb(1, 2, 3); }\n\
         body { color: green; margin: 0; }\n\
         h1 { color: blue; margin: 4px; }\n\
         @media (min-width: 10px) {\n\
         \x20 @layer base { .grand { color: red; } }\n\
         \x20 #titre { color: var(--marque); z-index: 7; }\n\
         }\n\
         h1::before { content: '>'; color: var(--marque); }\n",
    ),
];

struct Page {
    bench: Bench,
}

impl Page {
    /// Ouvre `path` dans une page suivie depuis le début.
    fn open(path: &str) -> Self {
        let page = Self { bench: Bench::new(true, ROUTES) };
        page.call("list_console_messages", json!({}));
        page.go(path);
        page
    }

    /// Change de page et attend la fin du chargement.
    fn go(&self, path: &str) {
        self.bench.server.backend.browser("navigate", json!({ "id": 1, "url": self.bench.url(path) }), WAIT).unwrap();
        let path = if path == "/depart" { "/vide" } else { path };
        self.until(|| self.eval(&format!("document.readyState === 'complete' && location.pathname === '{path}'")) == true);
    }

    fn eval(&self, script: &str) -> Value {
        self.bench.server.backend.browser("eval", json!({ "id": 1, "script": script }), WAIT).unwrap_or(Value::Null)
    }

    fn call(&self, tool: &str, args: Value) -> String {
        self.bench.call(tool, args).unwrap_or_else(|error| panic!("{tool} : {error}"))
    }

    fn until(&self, ready: impl Fn() -> bool) {
        let limit = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < limit, "toujours rien");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Appelle l'outil jusqu'à ce que sa réponse contienne `text`.
    fn call_until(&self, tool: &str, args: Value, text: &str) -> String {
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            let reply = self.call(tool, args.clone());
            if reply.contains(text) {
                return reply;
            }
            assert!(Instant::now() < limit, "« {text} » absent de : {reply}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Numéro (`msgid`, `reqid`) de la ligne qui contient `text`.
    fn id(list: &str, text: &str) -> u64 {
        let line = list.lines().find(|line| line.contains(text)).unwrap_or_else(|| panic!("« {text} » absent de : {list}"));
        line.split_once("id=").unwrap().1.split(' ').next().unwrap().parse().unwrap()
    }
}

#[test]
fn console_messages() {
    let page = Page::open("/");
    page.eval("console.warn('attention', { a: 1, b: { c: 'x' } }); for (let i = 0; i < 3; i++) console.log('encore'); setTimeout(casse)");
    let list = page.call_until("list_console_messages", json!({}), "Uncaught");
    assert!(!list.contains("Note :"), "{list}");
    assert!(list.starts_with("## Console messages\nShowing 1-"), "{list}");
    assert!(list.contains("[log] chargé (1 args)"), "{list}");
    assert!(list.contains("[warn] attention {a: 1, b: {…}} (2 args)"), "{list}");
    assert!(list.contains("[log] encore (1 args) [3 times]"), "{list}");
    assert!(list.contains("[error] Uncaught Error: boum (0 args)"), "{list}");
    // Problème relevé par le moteur : champ sans nom ni étiquette.
    let list = page.call_until("list_console_messages", json!({ "types": ["issue"] }), "[issue]");
    assert!(!list.contains("[log]"), "{list}");
    let issue = page.call("get_console_message", json!({ "msgid": Page::id(&list, "[issue]") }));
    assert!(issue.contains("Message: issue> ") && issue.contains("### Affected resources\ndata={"), "{issue}");

    let list = page.call("list_console_messages", json!({ "types": ["error", "warn"], "includeStackTraces": true }));
    assert!(list.contains("\n  at casse (http://") && list.contains("/js/app.js:7:9)"), "{list}");
    let warning = page.call("get_console_message", json!({ "msgid": Page::id(&list, "attention") }));
    assert!(warning.contains("Message: warn> attention"), "{warning}");
    assert!(warning.contains("### Arguments\nArg #0: attention\nArg #1: {\"a\":1,\"b\":{\"c\":\"x\"}}"), "{warning}");
    let error = page.call("get_console_message", json!({ "msgid": Page::id(&list, "boum") }));
    assert!(error.contains("### Stack trace\nat casse (") && error.contains("Caused by: TypeError: origine"), "{error}");

    let first = page.call("list_console_messages", json!({ "pageSize": 1, "pageIdx": 1 }));
    assert!(first.contains("Showing 2-2 of ") && first.contains("Previous page: 0"), "{first}");
    assert!(page.bench.call("list_console_messages", json!({ "types": ["truc"] })).unwrap_err().contains("truc"));
    assert!(page.bench.call("get_console_message", json!({ "msgid": 999 })).unwrap_err().contains("introuvable"));

    // Une navigation commence une nouvelle liste ; trois sont gardées.
    page.go("/autre");
    let list = page.call_until("list_console_messages", json!({}), "autre page");
    assert!(!list.contains("chargé"), "{list}");
    let kept = page.call("list_console_messages", json!({ "includePreservedMessages": true }));
    assert!(kept.contains("chargé") && kept.contains("autre page"), "{kept}");
    page.go("/vide");
    page.go("/autre");
    let kept = page.call("list_console_messages", json!({ "includePreservedMessages": true }));
    assert!(!kept.contains("chargé") && kept.contains("autre page"), "{kept}");
}

#[test]
fn a_page_already_loaded_is_said_to_be_partly_known() {
    let page = Page { bench: Bench::new(true, ROUTES) };
    page.go("/");
    let list = page.call("list_network_requests", json!({}));
    assert!(list.starts_with("Note : cette page était déjà chargée") && list.ends_with("No requests found."), "{list}");
    // La console, elle, est rejouée par le moteur.
    assert!(page.call("list_console_messages", json!({})).contains("chargé"));

    page.eval("location.reload()");
    let list = page.call_until("list_network_requests", json!({}), "/style.css [200]");
    assert!(!list.contains("Note :"), "{list}");

    // Moteur relancé : l'état est neuf, le suivi repart.
    page.bench.server.sessions.forget(1);
    assert!(page.call("list_network_requests", json!({})).starts_with("Note :"));
    page.eval("fetch('/donnees.json')");
    page.call_until("list_network_requests", json!({}), "/donnees.json [200]");
}

#[test]
fn network_requests() {
    let page = Page::open("/");
    let list = page.call_until("list_network_requests", json!({}), "/style.css [200]");
    assert!(list.contains("## Network requests\nShowing 1-"), "{list}");
    let documents = page.call("list_network_requests", json!({ "resourceTypes": ["document"] }));
    assert!(documents.contains("Showing 1-1 of 1"), "{documents}");
    let document = Page::id(&documents, " GET ");
    let detail = page.call("get_network_request", json!({ "reqid": document }));
    assert!(detail.contains("Status: 200\n### Request Headers\n- "), "{detail}");
    assert!(detail.contains("- set-cookie:jeton=abc123\n- set-cookie:autre=2"), "{detail}");
    assert!(detail.contains("### Response Body\n<!DOCTYPE html><title>Essai</title>"), "{detail}");

    // Corps envoyé, cookies, requête sans réponse.
    page.eval(
        "fetch('/donnees.json', { method: 'POST', body: 'nom=été', headers: { Authorization: 'Bearer zzz' } }).then(r => r.text());\
         fetch('/absent'); fetch('http://127.0.0.1:1/').catch(() => 0); fetch('/' + 'x'.repeat(300))",
    );
    page.call_until("list_network_requests", json!({ "resourceTypes": ["fetch"] }), "127.0.0.1:1/ [net::ERR_");
    let list = page.call_until("list_network_requests", json!({ "resourceTypes": ["fetch"] }), "/donnees.json [200]");
    assert!(list.contains("/absent [404]") && list.contains("xxx... <truncated> ["), "{list}");
    let id = Page::id(&list, "/donnees.json");
    let detail = page.call("get_network_request", json!({ "reqid": id }));
    assert!(detail.contains("- cookie:jeton=abc123; autre=2"), "{detail}");
    assert!(detail.contains("- authorization:Bearer zzz"), "{detail}");
    assert!(detail.contains("### Request Body\nnom=été\n") && detail.contains("### Response Body\n{\"prix\": 42}"), "{detail}");
    let failed = page.call("get_network_request", json!({ "reqid": Page::id(&list, "127.0.0.1:1/") }));
    assert!(failed.contains("### Request failed with\nnet::ERR_") && !failed.contains("### Response"), "{failed}");

    // Une clé en lecture seule ne voit pas ce qui ouvre une session, ni les fichiers.
    let read_only = |args: Value| {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "get_network_request", "arguments": args } });
        page.bench.server.handle(&message, Access { control: false, files: false, lan: false }).unwrap()["result"].clone()
    };
    let hidden = read_only(json!({ "reqid": id }));
    let text = hidden["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("- cookie:<masqué") && text.contains("- authorization:<masqué") && !text.contains("abc123") && !text.contains("zzz"), "{text}");
    assert_eq!(read_only(json!({ "reqid": id, "responseFilePath": "/tmp/x" }))["isError"], true);

    // Corps dans des fichiers.
    let dir = std::env::temp_dir().join(format!("titanfox-mcp-collecte-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files = json!({ "reqid": id, "requestFilePath": dir.join("envoi.txt"), "responseFilePath": dir.join("retour") });
    let detail = page.call("get_network_request", files);
    assert!(detail.contains("### Response Body\nSaved to "), "{detail}");
    assert_eq!(std::fs::read_to_string(dir.join("envoi.network-request")).unwrap(), "nom=été");
    assert_eq!(std::fs::read_to_string(dir.join("retour.network-response")).unwrap(), "{\"prix\": 42}");
    std::fs::remove_dir_all(dir).unwrap();

    // Redirections : une ligne par étape.
    page.go("/depart");
    let list = page.call_until("list_network_requests", json!({}), "/vide [200]");
    assert!(list.contains("/depart [302]") && list.contains("/etape [302]"), "{list}");
    let detail = page.call("get_network_request", json!({ "reqid": Page::id(&list, "/vide") }));
    let chain = detail.split_once("### Redirect chain\n").expect("redirections").1;
    assert!(chain.contains("/etape [302]\n  reqid="), "{chain}");
    let hop = page.call("get_network_request", json!({ "reqid": Page::id(&list, "/depart") }));
    assert!(hop.contains("- location:/etape") && hop.contains("<not available anymore>"), "{hop}");
    let kept = page.call("list_network_requests", json!({ "includePreservedRequests": true, "resourceTypes": ["stylesheet"] }));
    assert!(kept.contains("/style.css [200]"), "{kept}");

    // Bloqué par la page elle-même.
    page.go("/csp");
    page.call_until("list_console_messages", json!({ "types": ["issue"] }), "CSP");
}

#[test]
fn frames_of_other_sites_are_followed() {
    let page = Page::open("/avec-cadre");
    page.call_until("list_console_messages", json!({}), "dans le cadre");
    let list = page.call_until("list_network_requests", json!({}), "/donnees.json?cadre [200]");
    let detail = page.call("get_network_request", json!({ "reqid": Page::id(&list, "?cadre [200]") }));
    assert!(detail.contains("### Response Body\n{\"prix\": 42}"), "{detail}");
}

#[test]
fn workers_are_followed() {
    let page = Page::open("/vide");
    page.eval("const code = `console.log('ouvrier'); setTimeout(() => { throw new Error('raté') })`; new Worker(URL.createObjectURL(new Blob([code]))); 0");
    let list = page.call_until("list_console_messages", json!({}), "raté");
    assert_eq!(list.matches("raté").count(), 1, "{list}");
    assert_eq!(list.matches("[log] ouvrier (1 args)").count(), 1, "{list}");
}

#[test]
fn css_styles() {
    let page = Page::open("/");
    let uid = |selector: &str| {
        let cdp = |method: &str, params: Value| page.bench.server.backend.cdp(1, None, method, params, WAIT).unwrap();
        let object = cdp("Runtime.evaluate", json!({ "expression": format!("document.querySelector('{selector}')") }));
        let node = cdp("DOM.describeNode", json!({ "objectId": object["result"]["objectId"] }));
        format!("node:{}", node["node"]["backendNodeId"])
    };
    page.go("/riche");
    let rich = page.call("get_css_styles", json!({ "uid": uid("p"), "pageSize": 50 }));
    println!("{rich}");
    for part in [
        "  /* container: .boite */\n  @container boite (min-width: 10px) {\n    p (riche:5) {\n",
        "      border: var(--taille) solid; /* 2px solid */\n",
        "  .boite {\n    p (riche:6) {\n      padding: 1px;\n      [invalid] couleur: red;\n",
        "  p[attributes style] {\n    text-align: -webkit-right;\n  }",
        "  Inherited from .boite:\n    .boite (riche:4) {\n      font: italic 20px serif;\n    }",
        "  @keyframes tourne (riche:3) {\n    0% {\n      opacity: 0.5;\n    }\n",
        "  @property --taille (riche:2) {\n",
    ] {
        assert!(rich.contains(part), "« {part} » absent de : {rich}");
    }

    page.go("/");
    let title = uid("#titre");
    let styles = page.call("get_css_styles", json!({ "uid": title, "pageSize": 50, "computedProperties": ["overflow", "--marque"] }));
    println!("{styles}");
    let parts = [
        &format!("Styles for h1#titre (uid: \"{title}\"):\n\n  Computed styles:\n    color: rgb(1, 2, 3);\n    display: block;\n"),
        "    overflow-x: visible;\n",
        "    --marque: rgb(1, 2, 3);\n",
        "\n\n  element.style {\n    margin-left: 3px;\n  }",
        "\n\n  @media (min-width: 10px) {\n    #titre (style.css:6) {\n      color: var(--marque); /* rgb(1, 2, 3) */\n      z-index: 7;\n    }\n  }",
        "  h1 (style.css:3) {\n    [overloaded] color: blue;\n    margin: 4px;\n  }",
        "    @layer base {\n      .grand (style.css:5) {\n        [overloaded] color: red;\n      }\n    }\n",
        "  h1 (user agent stylesheet) {\n    display: block;\n",
        "    font-weight: bold;\n    unicode-bidi: isolate;\n  }",
        "  Inherited from body:\n    body (style.css:2) {\n      [overloaded] color: green;\n    }",
        "  Inherited from html:\n    :root (style.css:1) {\n",
        "  /* Pseudo ::before element */\n  h1::before (style.css:8) {\n    content: '>';\n    color: var(--marque); /* rgb(1, 2, 3) */\n  }",
    ];
    for part in parts {
        assert!(styles.contains(part), "« {part} » absent de : {styles}");
    }
    let short = page.call("get_css_styles", json!({ "uid": title, "pageSize": 2, "pageIdx": 1 }));
    assert!(short.starts_with("Showing 3-4 of ") && !short.contains("Computed styles"), "{short}");
    assert!(page.bench.call("get_css_styles", json!({ "uid": "1_99" })).unwrap_err().contains("take_snapshot"));
}

#[test]
fn logpoints() {
    let page = Page::open("/");
    let set = |points: Value| page.bench.call("set_logpoints", json!({ "logpoints": points }));
    let done = set(json!(["js/app.js:4 'somme', somme, panier", "js/app.js:7 absente"])).unwrap();
    assert!(done.contains("2 logpoint(s) set on the page:") && done.contains("/js/app.js:4 logging `'somme', somme, panier` [bound]"), "{done}");
    // La page ne s'arrête ni sur le point, ni sur un « debugger ».
    assert_eq!(page.eval("total([1, 2, 4])"), 7);
    assert_eq!(page.eval("debugger; 5"), 5);
    page.eval("setTimeout(casse)");
    let list = page.call_until("list_console_messages", json!({}), "Uncaught Error: boum");
    assert!(list.contains("[log] somme 7 (3) [1, 2, 4] (3 args)"), "{list}");
    assert!(list.contains("[error] Point de journalisation") && list.contains("ReferenceError: absente is not defined"), "{list}");

    // Ils survivent à une navigation.
    page.go("/autre");
    page.go("/");
    page.eval("total([5])");
    page.call_until("list_console_messages", json!({}), "somme 5");

    for (points, error) in [
        (json!(["js/app.js:4 1) || (true"]), "ne se compile pas"),
        (json!(["js/autre.js:4 1"]), "aucun script"),
        (json!(["js/app.js:900 1"]), "Pas de code"),
        (json!(["n'importe quoi"]), "mal écrit"),
    ] {
        let reply = set(points).unwrap_err();
        assert!(reply.contains(error), "{reply}");
    }
    assert_eq!(set(json!([])).unwrap(), "No logpoints are set on the page.");
    page.eval("total([8])");
    assert!(!page.call("list_console_messages", json!({})).contains("somme 8"));
}
