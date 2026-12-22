//! Serveur MCP (Model Context Protocol) pour piloter le navigateur depuis un
//! assistant ou un script : transport HTTP, un message JSON-RPC par requête
//! `POST /mcp`.
//!
//! Le serveur n'écoute que sur la boucle locale, est désactivé par défaut et
//! exige un jeton (`Authorization: Bearer …`) : sans cela, n'importe quelle
//! page web ou programme local pourrait conduire le navigateur.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::{Value, json};

const MAX_BODY_BYTES: usize = 1024 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
const SUPPORTED_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Appel d'outil à exécuter sur le thread de l'interface.
pub struct McpCall {
    pub tool: String,
    pub args: Value,
    pub reply: Sender<Result<Value, String>>,
}

/// Jeton d'accès, créé au premier usage et conservé dans le profil.
pub fn load_or_create_token(profile_dir: &Path) -> io::Result<String> {
    let path = profile_dir.join("mcp-token");
    if let Ok(token) = fs::read_to_string(&path) {
        let token = token.trim().to_owned();
        if token.len() >= 32 {
            return Ok(token);
        }
    }
    let token = crate::engine::random_token();
    fs::create_dir_all(profile_dir)?;
    fs::write(&path, &token)?;
    Ok(token)
}

/// Démarre le serveur sur `127.0.0.1:port` (0 : port libre quelconque).
pub fn start(port: u16, token: String) -> io::Result<(SocketAddr, UnboundedReceiver<McpCall>)> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let address = listener.local_addr()?;
    let (calls, receiver) = unbounded();
    thread::Builder::new().name("titanfox-mcp".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let (token, calls) = (token.clone(), calls.clone());
            let _ = thread::Builder::new().name("titanfox-mcp-conn".into()).spawn(move || {
                if let Err(error) = serve_connection(stream, &token, &calls) {
                    log::debug!("connexion MCP : {error}");
                }
            });
        }
    })?;
    Ok((address, receiver))
}

fn tools() -> Value {
    let tab_id = json!({ "type": "integer", "description": "Identifiant de l'onglet (voir list_tabs)." });
    let no_args = json!({ "type": "object", "properties": {} });
    json!([
        { "name": "get_state", "description": "État du navigateur : moteur, GPU, bloqueur, onglet actif.", "inputSchema": no_args },
        { "name": "list_tabs", "description": "Liste les onglets ouverts.", "inputSchema": no_args },
        { "name": "open_tab", "description": "Ouvre un onglet ; sans url, la page « Nouvel onglet ».",
          "inputSchema": { "type": "object", "properties": { "url": { "type": "string", "description": "Adresse, page titanfox:// ou recherche." } } } },
        { "name": "close_tab", "description": "Ferme un onglet.",
          "inputSchema": { "type": "object", "properties": { "id": tab_id }, "required": ["id"] } },
        { "name": "activate_tab", "description": "Affiche un onglet.",
          "inputSchema": { "type": "object", "properties": { "id": tab_id }, "required": ["id"] } },
        { "name": "navigate", "description": "Charge une adresse (ou lance une recherche) dans l'onglet actif, ou dans l'onglet id.",
          "inputSchema": { "type": "object", "properties": { "url": { "type": "string" }, "id": tab_id }, "required": ["url"] } },
        { "name": "reload", "description": "Recharge l'onglet actif.", "inputSchema": no_args },
        { "name": "go_back", "description": "Page précédente de l'onglet actif.", "inputSchema": no_args },
        { "name": "go_forward", "description": "Page suivante de l'onglet actif.", "inputSchema": no_args },
        { "name": "open_private_window", "description": "Ouvre une fenêtre de navigation privée, éventuellement sur une adresse.",
          "inputSchema": { "type": "object", "properties": { "url": { "type": "string" } } } },
        { "name": "shortcut", "description": "Déclenche un raccourci du navigateur, comme au clavier : zoom_in, zoom_out, zoom_reset, find, find_next, find_previous, print, fullscreen, new_private_window, show_downloads, escape…",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] } },
        { "name": "move_tab", "description": "Déplace un onglet à une autre place (index à partir de 0).",
          "inputSchema": { "type": "object", "properties": { "id": tab_id, "index": { "type": "integer" } }, "required": ["id", "index"] } },
        { "name": "split_tab", "description": "Affiche l'onglet à droite de l'onglet actif, côte à côte (WebView du système) ; sans id, sépare les deux pages.",
          "inputSchema": { "type": "object", "properties": { "id": tab_id } } },
        { "name": "translate_page", "description": "Traduit la page de l'onglet sur l'ordinateur ; télécharge les modèles de Mozilla (environ 25 Mo par langue) s'ils manquent. original : revient au texte d'origine.",
          "inputSchema": { "type": "object", "properties": { "id": tab_id, "original": { "type": "boolean" } } } },
        { "name": "set_engine", "description": "Change le moteur de rendu : « servo » ou « system » (WebView du système). Les onglets se rechargent.",
          "inputSchema": { "type": "object", "properties": { "engine": { "type": "string", "enum": ["servo", "system"] } }, "required": ["engine"] } },
        { "name": "hibernate_tab", "description": "Met un onglet en veille (sa page est retirée du moteur).",
          "inputSchema": { "type": "object", "properties": { "id": tab_id }, "required": ["id"] } },
        { "name": "eval_js", "description": "Exécute du JavaScript dans la page (onglet actif ou id) et renvoie sa valeur en JSON.",
          "inputSchema": { "type": "object", "properties": { "script": { "type": "string" }, "id": tab_id }, "required": ["script"] } },
        { "name": "screenshot", "description": "Capture la page (onglet actif ou id) en PNG.",
          "inputSchema": { "type": "object", "properties": { "id": tab_id } } },
    ])
}

fn is_known_tool(name: &str) -> bool {
    tools().as_array().is_some_and(|tools| tools.iter().any(|tool| tool["name"] == name))
}

/// Traite un message JSON-RPC. `None` : c'était une notification, sans réponse.
fn handle_rpc(message: &Value, dispatch: &dyn Fn(&str, Value) -> Result<Value, String>) -> Option<Value> {
    let id = message.get("id")?.clone();
    let error = |code: i32, text: &str| {
        Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }))
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return error(-32600, "requête invalide");
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version =
                if SUPPORTED_VERSIONS.contains(&requested) { requested } else { SUPPORTED_VERSIONS[0] };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "titanfox", "version": env!("CARGO_PKG_VERSION") },
            })
        },
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return error(-32602, "paramètre « name » manquant");
            };
            if !is_known_tool(name) {
                return error(-32602, &format!("outil inconnu : {name}"));
            }
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            // Une erreur d'outil est un résultat (isError), pas une erreur de protocole.
            match dispatch(name, args) {
                // Une image est renvoyée comme contenu image, pas comme texte.
                Ok(Value::Object(map)) if map.contains_key("image_png") => json!({
                    "content": [{ "type": "image", "data": map["image_png"], "mimeType": "image/png" }],
                    "isError": false,
                }),
                Ok(value) => {
                    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
                    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
                },
                Err(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": true }),
            }
        },
        _ => return error(-32601, "méthode inconnue"),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

/// Une page web malveillante peut viser un port local : on refuse toute
/// requête qui annonce une origine autre que la machine elle-même.
fn origin_is_local(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or_default();
    let host = host.split(['/', ':']).next().unwrap_or_default();
    matches!(host, "localhost" | "127.0.0.1")
}

fn serve_connection(mut stream: TcpStream, token: &str, calls: &UnboundedSender<McpCall>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());

    let (mut authorized, mut origin_ok, mut length) = (false, true, 0usize);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => authorized = value.strip_prefix("Bearer ") == Some(token),
            "origin" => origin_ok = origin_is_local(value),
            "content-length" => length = value.parse().unwrap_or(usize::MAX),
            _ => {},
        }
    }

    if length > MAX_BODY_BYTES {
        return respond(&mut stream, "413 Payload Too Large", r#"{"error":"requête trop grande"}"#);
    }
    // Le corps est lu avant toute réponse : fermer la connexion avec des
    // données non lues ferait perdre la réponse au client (RST sous Windows).
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    if !origin_ok {
        return respond(&mut stream, "403 Forbidden", r#"{"error":"origine refusée"}"#);
    }
    if !authorized {
        return respond(&mut stream, "401 Unauthorized", r#"{"error":"jeton absent ou incorrect"}"#);
    }
    if method != "POST" || path != "/mcp" {
        return respond(&mut stream, "405 Method Not Allowed", r#"{"error":"POST /mcp attendu"}"#);
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let error = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "JSON invalide" } });
        return respond(&mut stream, "400 Bad Request", &error.to_string());
    };

    let dispatch = |tool: &str, args: Value| -> Result<Value, String> {
        let (reply, result) = channel();
        calls
            .unbounded_send(McpCall { tool: tool.to_owned(), args, reply })
            .map_err(|_| "le navigateur se ferme".to_owned())?;
        result.recv_timeout(CALL_TIMEOUT).map_err(|_| "le navigateur n'a pas répondu".to_owned())?
    };
    match handle_rpc(&message, &dispatch) {
        Some(response) => respond(&mut stream, "200 OK", &response.to_string()),
        None => respond(&mut stream, "202 Accepted", ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(message: Value) -> Option<Value> {
        handle_rpc(&message, &|tool, args| match tool {
            "list_tabs" => Ok(json!([{ "id": 1 }])),
            "screenshot" => Ok(json!({ "image_png": "iVBOR" })),
            "close_tab" => Err(format!("onglet {} introuvable", args["id"])),
            _ => Ok(Value::Null),
        })
    }

    #[test]
    fn initialize_negotiates_the_version() {
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(reply["result"]["serverInfo"]["name"], "titanfox");
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize", "params": { "protocolVersion": "1999-01-01" } })).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], SUPPORTED_VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_reply() {
        assert!(rpc(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    }

    #[test]
    fn tools_are_listed_with_schemas() {
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "navigate"));
        assert!(tools.iter().all(|tool| tool["inputSchema"]["type"] == "object"));
    }

    #[test]
    fn tool_calls_return_results_and_tool_errors() {
        let ok = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_tabs" } })).unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"].as_str().unwrap().contains("\"id\": 1"));

        let failed = rpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "close_tab", "arguments": { "id": 9 } } })).unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(failed["result"]["content"][0]["text"], "onglet 9 introuvable");
    }

    #[test]
    fn screenshots_are_image_content() {
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "screenshot" } })).unwrap();
        let content = &reply["result"]["content"][0];
        assert_eq!(content["type"], "image");
        assert_eq!(content["mimeType"], "image/png");
        assert_eq!(content["data"], "iVBOR");
    }

    #[test]
    fn unknown_tools_and_methods_are_protocol_errors() {
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "format_disk" } })).unwrap();
        assert_eq!(reply["error"]["code"], -32602);
        let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" })).unwrap();
        assert_eq!(reply["error"]["code"], -32601);
    }

    #[test]
    fn only_local_origins_are_accepted() {
        assert!(origin_is_local("http://localhost:3000"));
        assert!(origin_is_local("http://127.0.0.1"));
        assert!(!origin_is_local("https://evil.example"));
        assert!(!origin_is_local("http://localhost.evil.example"));
        assert!(!origin_is_local("null"));
    }

    fn http(address: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn http_requires_the_token_and_serves_calls() {
        let (address, mut calls) = start(0, "secret-token".into()).unwrap();
        // Tient lieu d'interface : répond aux appels d'outils.
        thread::spawn(move || {
            while let Some(call) = futures::executor::block_on(futures::StreamExt::next(&mut calls)) {
                let _ = call.reply.send(Ok(json!({ "tool": call.tool })));
            }
        });
        let body = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"reload"}}"#;
        let post = |extra: &str| {
            format!("POST /mcp HTTP/1.1\r\nHost: x\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len())
        };

        assert!(http(address, &post("")).starts_with("HTTP/1.1 401"));
        assert!(http(address, &post("Authorization: Bearer faux\r\n")).starts_with("HTTP/1.1 401"));
        let evil = post("Authorization: Bearer secret-token\r\nOrigin: https://evil.example\r\n");
        assert!(http(address, &evil).starts_with("HTTP/1.1 403"));

        let response = http(address, &post("Authorization: Bearer secret-token\r\n"));
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        let json: Value = serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(json["id"], 7);
        assert!(json["result"]["content"][0]["text"].as_str().unwrap().contains("reload"));

        let get = "GET /mcp HTTP/1.1\r\nAuthorization: Bearer secret-token\r\n\r\n";
        assert!(http(address, get).starts_with("HTTP/1.1 405"));
    }

    #[test]
    fn token_is_created_once_and_reused() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-mcp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let first = load_or_create_token(&dir).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(load_or_create_token(&dir).unwrap(), first);
        fs::remove_dir_all(dir).unwrap();
    }
}
