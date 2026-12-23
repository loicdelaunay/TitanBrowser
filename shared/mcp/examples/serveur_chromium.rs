//! Serveur MCP devant un Chromium d'essai, pour l'essayer avec un vrai client :
//! `cargo run -p titanfox-mcp --features chromium --example serveur_chromium [port] [--sans-devtools]`

use std::sync::Arc;

use titanfox_mcp::chromium::Chromium;
use titanfox_mcp::protocol::Server;
use titanfox_mcp::{KeyStore, Sessions, http};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = args.iter().find_map(|arg| arg.parse().ok()).unwrap_or(47811);
    let sessions = Arc::<Sessions>::default();
    let backend = Chromium::launch(sessions.clone(), !args.iter().any(|arg| arg == "--sans-devtools")).expect("Chromium");
    let dir = std::env::temp_dir().join("titanfox-mcp-exemple");
    let keys = Arc::new(KeyStore::open(&dir).expect("clés"));
    let running = http::start(Arc::new(Server { backend, sessions }), keys.clone(), port, false).expect("serveur");
    println!("http://{}/mcp\nclé : {}", running.address, keys.local());
    loop {
        std::thread::park();
    }
}
