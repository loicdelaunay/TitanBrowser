//! Outils d'interaction, essayés dans un vrai Chromium.

use serde_json::json;
use titanfox_mcp::chromium::Bench;

#[test]
fn the_test_browser_answers() {
    let bench = Bench::new(true, &[("/", "text/html", "<title>Essai</title><h1>Bonjour</h1>")]);
    let wait = std::time::Duration::from_secs(5);
    let page = bench.server.backend.browser("new_page", json!({ "url": bench.url("/") }), wait).unwrap();
    let id = page["id"].as_u64().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let title = bench.server.backend.cdp(id, None, "Runtime.evaluate", json!({ "expression": "document.title" }), wait).unwrap();
    assert_eq!(title["result"]["value"], "Essai");
}
