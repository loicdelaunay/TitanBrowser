//! Traces, audits, mémoire et vidéo, essayés dans un vrai Chromium.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use titanfox_mcp::chromium::Bench;
use titanfox_mcp::{Backend, PageId};

const PAGE: &str = r#"<!doctype html><html lang="fr"><head><title>Essai de mesure</title>
<link rel="stylesheet" href="/style.css"></head>
<body><h1>Titre</h1><p>Un paragraphe assez long pour être le plus grand élément affiché de cette page.</p>
<img src="/point.svg"><div id="place"></div><footer>Pied de page</footer>
<button style="position:fixed;left:0;top:300px;width:200px;height:100px">Lent</button>
<script>
const attendre = (ms) => { const debut = performance.now(); while (performance.now() - debut < ms); };
document.querySelector('button').onclick = function traiter() { attendre(120); };
performance.mark('debut');
setTimeout(() => { document.querySelector('#place').style.height = '200px'; }, 600);
setTimeout(function longue() { attendre(90); }, 900);
setTimeout(() => performance.measure('chargement', { start: 'debut', detail: { devtools: { dataType: 'track-entry', track: 'Ma piste', trackGroup: 'Mon groupe' } } }), 400);
console.error('raté');
</script></body></html>"#;

const ROUTES: &[(&str, &str, &str)] = &[
    ("/", "text/html", PAGE),
    ("/style.css", "text/css", "h1 { color: #aaa }"),
    ("/point.svg", "image/svg+xml", "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><rect width='9' height='9'/></svg>"),
    ("/mobile", "text/html", "<!doctype html><html><meta name=viewport content='width=device-width'><body><p>Bonjour"),
    ("/anime", "text/html", "<!doctype html><body style='margin:0'><canvas width=400 height=300></canvas><script>const c=document.querySelector('canvas').getContext('2d');let n=0;setInterval(()=>{c.fillStyle='hsl('+(n+=9)+' 80% 50%)';c.fillRect(0,0,400,300)},50)</script>"),
];

/// Ouvre une page et attend un peu qu'elle se charge.
fn open(bench: &Bench, path: &str) -> u64 {
    let page = bench.server.backend.browser("new_page", json!({ "url": bench.url(path) }), Duration::from_secs(5)).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    page["id"].as_u64().unwrap()
}

/// Dossier neuf pour les fichiers d'un essai.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("titanfox-mesure-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[track_caller]
fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "« {part} » absent de :\n{text}");
    }
}

fn value(bench: &Bench, page: u64, expression: &str) -> Value {
    bench.server.backend.cdp(page, None, "Runtime.evaluate", json!({ "expression": expression, "returnByValue": true }), Duration::from_secs(5)).unwrap()["result"]["value"].clone()
}

#[test]
fn a_reload_is_traced_and_explained() {
    let bench = Bench::new(true, ROUTES);
    let page = open(&bench, "/");
    let dir = folder("trace");
    let history = value(&bench, page, "history.length");
    let file = dir.join("trace.json.gz");
    let insight = |set: &str, name: &str| bench.call("performance_analyze_insight", json!({ "pageId": page, "insightSetId": set, "insightName": name }));
    assert!(insight("NAVIGATION_0", "LCPBreakdown").is_err(), "aucune trace encore");
    assert!(bench.call("performance_stop_trace", json!({ "pageId": page })).is_err());

    let summary = bench.call("performance_start_trace", json!({ "pageId": page, "ignoreCache": true, "filePath": file })).unwrap();
    has(&summary, &["trace.json.gz", "insight set id: NAVIGATION_0", "TTFB : ", "FCP : ", "LCP : ", "(P)", "CLS : 0.", "Tâches longues : ", "insight name: RenderBlocking", "Ma piste (groupe « Mon groupe ») : 1 entrée"]);
    assert_eq!(value(&bench, page, "history.length"), history, "l'historique ne bouge pas");

    // La trace brute est celle de Chrome, entière.
    let mut raw = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&file).unwrap()).read_to_string(&mut raw).unwrap();
    let raw: Value = serde_json::from_str(&raw).unwrap();
    assert!(raw["traceEvents"].as_array().unwrap().len() > 500);

    has(&insight("NAVIGATION_0", "LCPBreakdown").unwrap(), &["est du texte", "Premier octet (TTFB)", "Attente avant l'affichage"]);
    has(&insight("NAVIGATION_0", "CLSCulprits").unwrap(), &["Décalage 1", "FOOTER"]);
    has(&insight("NAVIGATION_0", "RenderBlocking").unwrap(), &["/style.css", "bloque l'affichage", "État 200"]);
    has(&insight("NAVIGATION_0", "DocumentLatency").unwrap(), &["sans redirection : OUI"]);
    has(&insight("NAVIGATION_0", "NetworkDependencyTree").unwrap(), &["  - http", "/style.css"]);
    has(&insight("NAVIGATION_0", "LongTasks").unwrap(), &["longue ("]);
    has(&insight("NAVIGATION_0", "Rien").unwrap_err(), &["LCPBreakdown"]);
    has(&insight("NAVIGATION_7", "LCPBreakdown").unwrap_err(), &["NAVIGATION_0"]);

    let track = |args: Value| bench.call("performance_analyze_custom_track", args);
    has(&track(json!({ "pageId": page, "trackName": "Ma piste" })).unwrap(), &["# Groupe : Mon groupe", "chargement : nombre 1", "ts : "]);
    has(&track(json!({ "pageId": page, "trackName": "Autre" })).unwrap_err(), &["Ma piste"]);

    // Sans rechargement : une interaction lente.
    bench.call("performance_start_trace", json!({ "pageId": page, "reload": false, "autoStop": false })).unwrap();
    has(&bench.call("performance_start_trace", json!({ "pageId": page })).unwrap_err(), &["déjà en cours"]);
    for kind in ["mousePressed", "mouseReleased"] {
        let click = json!({ "type": kind, "x": 50, "y": 350, "button": "left", "clickCount": 1 });
        bench.server.backend.cdp(page, None, "Input.dispatchMouseEvent", click, Duration::from_secs(5)).unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    let plain = dir.join("clic.json");
    has(&bench.call("performance_stop_trace", json!({ "pageId": page, "filePath": plain })).unwrap(), &["insight set id: NO_NAVIGATION", "INP : ", "insight name: INPBreakdown"]);
    assert!(serde_json::from_slice::<Value>(&std::fs::read(&plain).unwrap()).unwrap()["traceEvents"].is_array());
    let inp = insight("NO_NAVIGATION", "INPBreakdown").unwrap();
    let processing = inp.lines().find_map(|line| line.strip_prefix("2. Traitement par la page : ")?.strip_suffix(" ms")?.parse::<f64>().ok()).unwrap();
    assert!(processing >= 115., "{inp}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_page_is_audited_and_its_screen_restored() {
    let bench = Bench::new(true, ROUTES);
    let page = open(&bench, "/");
    let dir = folder("audit");
    let screen = "[innerWidth, innerHeight, devicePixelRatio, navigator.maxTouchPoints, navigator.userAgent].join()";
    let before = value(&bench, page, screen);

    let text = bench.call("lighthouse_audit", json!({ "pageId": page, "outputDirPath": dir })).unwrap();
    has(&text, &["ce n'est pas Lighthouse", "(accessibility)", "(seo)", "(best-practices)", "(agentic-browsing)"]);
    has(&text, &["- color-contrast [accessibility]", "selector=\"h1\"", "- image-alt [accessibility, seo]", "- meta-description [seo]", "- errors-in-console [best-practices]", "raté"]);
    assert_eq!(value(&bench, page, screen), before);
    assert_eq!(value(&bench, page, "typeof axe"), "undefined", "la page ne voit pas axe-core");
    let report: Value = serde_json::from_slice(&std::fs::read(dir.join("report.json")).unwrap()).unwrap();
    let score = |id: &str| report["categories"].as_array().unwrap().iter().find(|category| category["id"] == id).unwrap()["score"].as_f64().unwrap();
    assert!((0.5..0.95).contains(&score("accessibility")) && (0.5..1.).contains(&score("seo")), "{}", report["categories"]);
    has(&std::fs::read_to_string(dir.join("report.html")).unwrap(), &["<!doctype html>", "color-contrast"]);

    // Un écran déjà imité est remis, et l'état de la page gardé.
    let page = open(&bench, "/mobile");
    let metrics = json!({ "width": 500, "height": 900, "deviceScaleFactor": 2, "mobile": true });
    bench.server.backend.cdp(page, None, "Emulation.setDeviceMetricsOverride", metrics, Duration::from_secs(5)).unwrap();
    bench.server.backend.cdp(page, None, "Emulation.setUserAgentOverride", json!({ "userAgent": "Essai/1" }), Duration::from_secs(5)).unwrap();
    value(&bench, page, "document.title = 'gardée'");
    let before = value(&bench, page, screen);
    let text = bench.call("lighthouse_audit", json!({ "pageId": page, "mode": "snapshot", "device": "mobile" })).unwrap();
    has(&text, &["Mode : snapshot", "Appareil : mobile", "- html-has-lang"]);
    assert!(!text.contains("http-status-code") && !text.contains("- document-title"), "{text}");
    assert_eq!(value(&bench, page, screen), before);
    assert_eq!(value(&bench, page, "document.title"), "gardée");
    assert!(bench.call("lighthouse_audit", json!({ "pageId": page, "device": "montre" })).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn memory_is_photographed() {
    let bench = Bench::new(true, ROUTES);
    let page = open(&bench, "/mobile");
    value(&bench, page, "class Fiche { constructor(n) { this.n = n } }; window.fiches = Array.from({ length: 5000 }, (_, n) => new Fiche(n)); 1");
    let dir = folder("memoire");
    let text = bench.call("take_heapsnapshot", json!({ "pageId": page, "filePath": dir.join("page") })).unwrap();
    has(&text, &["page.heapsnapshot", "Taille totale : ", "- Fiche : "]);
    let snapshot: Value = serde_json::from_slice(&std::fs::read(dir.join("page.heapsnapshot")).unwrap()).unwrap();
    assert!(snapshot["snapshot"]["node_count"].as_u64().unwrap() > 5000);
    assert!(bench.call("take_heapsnapshot", json!({ "pageId": page, "filePath": "relatif" })).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Moteur qui ne sait pas filmer lui-même.
struct Old(Arc<dyn Backend>);

impl Backend for Old {
    fn browser(&self, command: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        match command {
            "ffmpeg" => Ok(json!(std::env::var("FFMPEG").unwrap_or("ffmpeg-absent".into()))),
            _ => self.0.browser(command, args, timeout),
        }
    }
    fn cdp(&self, page: PageId, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        if method == "Page.startScreenRecording" { Err("'Page.startScreenRecording' wasn't found".into()) } else { self.0.cdp(page, session, method, params, timeout) }
    }
    fn watch(&self, page: PageId, events: &[&str]) -> Result<(), String> {
        self.0.watch(page, events)
    }
    fn has_cdp(&self) -> bool {
        true
    }
}

/// Filme la page animée un moment ; rend la dernière réponse.
fn film(bench: &Bench, path: &Path) -> String {
    let page = open(bench, "/anime");
    let args = json!({ "pageId": page, "filePath": path });
    assert!(bench.call("screencast_stop", json!({ "pageId": page })).is_err());
    has(&bench.call("screencast_start", json!({ "pageId": page, "browserWindow": true })).unwrap_err(), &["que la page"]);
    has(&bench.call("screencast_start", args.clone()).unwrap(), &["video.mp4"]);
    has(&bench.call("screencast_start", args).unwrap_err(), &["déjà en cours"]);
    std::thread::sleep(Duration::from_millis(1500));
    bench.call("screencast_stop", json!({ "pageId": page })).unwrap()
}

#[test]
fn a_page_is_filmed_by_the_engine_or_frame_by_frame() {
    let dir = folder("video");
    let mut bench = Bench::new(true, ROUTES);
    let path = dir.join("video.mp4");
    has(&film(&bench, &path), &["video.mp4"]);
    assert_eq!(&std::fs::read(&path).unwrap()[4..8], b"ftyp");

    bench.server.backend = Arc::new(Old(bench.server.backend.clone()));
    let text = film(&bench, &path);
    if path.exists() {
        // FFMPEG est donné : la vidéo a été convertie.
        assert_eq!(&std::fs::read(&path).unwrap()[4..8], b"ftyp");
    } else {
        has(&text, &["Sans ffmpeg", "video.avi"]);
        let video = std::fs::read(dir.join("video.avi")).unwrap();
        assert!(video.starts_with(b"RIFF") && &video[8..12] == b"AVI ");
        let frames = u32::from_le_bytes(video[48..52].try_into().unwrap());
        assert!((25..100).contains(&frames), "{frames} images pour une seconde et demie");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
