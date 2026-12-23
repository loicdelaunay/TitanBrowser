//! Photographie de la mémoire JavaScript de la page (`.heapsnapshot`).

use std::collections::HashMap;
use std::io::Write;
use std::time::Duration;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::{create, output_file, wait};
use crate::ctx::{Ctx, Output, lock, text};
use crate::tools::{Tool, page_id};

#[derive(Default)]
pub struct State {
    /// Contenu reçu ; absent hors d'une prise.
    received: Option<String>,
}

impl State {
    pub fn chunk(&mut self, params: &Value) {
        if let Some(received) = &mut self.received {
            received.push_str(params["chunk"].as_str().unwrap_or_default());
        }
    }
}

pub const TOOL: Tool = Tool {
    name: "take_heapsnapshot",
    description: "Photographie la mémoire JavaScript de la page, pour voir ce qui l'occupe et chercher les fuites. Le fichier s'ouvre dans les DevTools (panneau « Mémoire ») ; la réponse donne la taille totale et les classes les plus lourdes.",
    read_only: false,
    concurrent: false,
    params: || vec![page_id(), ("filePath*", json!({ "type": "string", "description": "Chemin absolu du fichier .heapsnapshot à écrire." }))],
    run,
};

fn run(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let path = output_file(ctx, Some(text(args, "filePath")?), "", ".heapsnapshot")?;
    let page = ctx.web_page(args)?.id;
    let state = ctx.sessions.page(page);
    ctx.backend.watch(page, &["HeapProfiler.addHeapSnapshotChunk"])?;
    lock(&state.measure).heap.received = Some(String::new());
    let taken = ctx.cdp(page, "HeapProfiler.enable", json!({})).and_then(|_| {
        ctx.cdp_in(page, None, "HeapProfiler.takeHeapSnapshot", json!({ "reportProgress": false, "captureNumericValue": true }), Duration::from_secs(120))
    });
    // Les morceaux peuvent finir d'arriver juste après la réponse.
    let complete = |state: &mut super::State| state.heap.received.as_ref().is_some_and(|text| text.trim_end().ends_with('}')).then_some(());
    let complete = taken.is_ok() && wait(&state, Duration::from_secs(5), complete).is_some();
    let snapshot = lock(&state.measure).heap.received.take().unwrap_or_default();
    let _ = ctx.cdp(page, "HeapProfiler.disable", json!({}));
    taken?;
    if !complete {
        return Err("la photographie de la mémoire est incomplète".into());
    }
    create(&path)?.write_all(snapshot.as_bytes()).map_err(|error| format!("{} : {error}", path.display()))?;
    let mut output = Output::text(format!("Photographie de la mémoire enregistrée dans {}", path.display()));
    if let Ok(summary) = summarize(&snapshot) {
        output.push(summary);
    }
    Ok(output)
}

/// Le format de V8 : des nombres à la file, décrits par `meta`.
#[derive(Deserialize)]
struct Snapshot {
    snapshot: Header,
    nodes: Vec<u64>,
    #[allow(dead_code)]
    edges: IgnoredAny,
    strings: Vec<String>,
}

#[derive(Deserialize)]
struct Header {
    meta: Meta,
}

#[derive(Deserialize)]
struct Meta {
    node_fields: Vec<String>,
    /// Le premier champ est une liste de noms, les autres un simple type.
    node_types: Vec<Value>,
}

fn summarize(json: &str) -> Result<String, String> {
    let snapshot: Snapshot = serde_json::from_str(json).map_err(|error| error.to_string())?;
    let meta = &snapshot.snapshot.meta;
    let field = |name: &str| meta.node_fields.iter().position(|field| field == name).ok_or("champ absent");
    let (kind, name, size) = (field("type")?, field("name")?, field("self_size")?);
    let mut total = 0;
    let mut classes: HashMap<&str, (u64, u64)> = HashMap::new();
    for node in snapshot.nodes.chunks_exact(meta.node_fields.len()) {
        let kind = meta.node_types[kind][node[kind] as usize].as_str().unwrap_or("?");
        // Les objets se rangent par constructeur, le reste par nature.
        let class = match kind {
            "object" | "native" => snapshot.strings.get(node[name] as usize).map_or("?", String::as_str),
            other => other,
        };
        let entry = classes.entry(class).or_default();
        entry.0 += 1;
        entry.1 += node[size];
        total += node[size];
    }
    let mut classes: Vec<_> = classes.into_iter().collect();
    classes.sort_by_key(|(_, (_, size))| std::cmp::Reverse(*size));
    let ko = |bytes: u64| format!("{:.1} Ko", bytes as f64 / 1000.);
    let mut text = format!("Taille totale : {}. Les plus lourds (taille propre, nombre) :", ko(total));
    for (class, (count, size)) in classes.into_iter().take(12) {
        let class: String = class.chars().take(80).collect();
        text += &format!("\n- {class} : {}, {count}", ko(size));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_is_summarized_by_class() {
        let json = json!({
            "snapshot": { "meta": { "node_fields": ["type", "name", "self_size"], "node_types": [["object", "string"], "string", "number"] } },
            "nodes": [0, 0, 1000, 0, 0, 500, 1, 1, 200],
            "edges": [1, 2],
            "strings": ["Fiche", "texte"],
        });
        let text = summarize(&json.to_string()).unwrap();
        assert!(text.contains("Taille totale : 1.7 Ko") && text.contains("- Fiche : 1.5 Ko, 2") && text.contains("- string : 0.2 Ko, 1"), "{text}");
    }
}
