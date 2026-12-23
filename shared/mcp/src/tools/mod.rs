//! Les outils, par famille. Noms, paramètres et réponses suivent ceux de
//! Chrome DevTools MCP, pour que les assistants s'y retrouvent.

pub mod collect;
pub mod interact;
pub mod lite;
pub mod measure;

use serde_json::{Map, Value, json};

use crate::ctx::{Backend, CDP_TIMEOUT, Ctx, Output, PageId, PageInfo, lock};
use crate::keys::Access;

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// Lit sans rien changer : permis à une clé en lecture seule.
    pub read_only: bool,
    /// Peut passer pendant qu'un autre outil occupe la page (dialogues).
    pub concurrent: bool,
    /// Propriétés du schéma ; un nom suivi de « * » est obligatoire.
    pub params: fn() -> Vec<(&'static str, Value)>,
    pub run: fn(&Ctx, &Value) -> Result<Output, String>,
}

impl Tool {
    fn to_json(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for (name, schema) in (self.params)() {
            let name = match name.strip_suffix('*') {
                Some(name) => {
                    required.push(name);
                    name
                },
                None => name,
            };
            properties.insert(name.to_owned(), schema);
        }
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
            "annotations": { "readOnlyHint": self.read_only },
        })
    }
}

/// Paramètre `pageId`, commun à presque tous les outils.
pub fn page_id() -> (&'static str, Value) {
    ("pageId", json!({ "type": "number", "description": "Page visée (voir list_pages) ; sans lui, la page sélectionnée." }))
}

fn all() -> impl Iterator<Item = &'static Tool> {
    interact::TOOLS.iter().chain(collect::TOOLS).chain(measure::TOOLS)
}

/// L'outil marche-t-il avec le moteur en service ?
fn available(tool: &Tool, backend: &dyn Backend) -> bool {
    backend.has_cdp() || lite::supports(tool.name)
}

/// Réponse à `tools/list`, limitée à ce que la clé permet.
pub fn list(backend: &dyn Backend, access: Access) -> Vec<Value> {
    let own = backend
        .own_tools()
        .into_iter()
        .filter(|tool| tool["hidden"] != true && (access.control || is_read_only(tool)))
        .map(|mut tool| {
            tool.as_object_mut().map(|tool| tool.remove("hidden"));
            tool
        });
    all()
        .filter(|tool| available(tool, backend) && (access.control || tool.read_only))
        .map(Tool::to_json)
        .chain(own)
        .collect()
}

fn is_read_only(tool: &Value) -> bool {
    tool["annotations"]["readOnlyHint"] == true
}

pub fn exists(backend: &dyn Backend, name: &str) -> bool {
    all().any(|tool| tool.name == name) || backend.own_tools().iter().any(|tool| tool["name"] == name)
}

/// Exécute un outil en suivant la page qu'il vise ([`collect::follow`]), pour
/// que sa console et ses requêtes soient connues ensuite. Un suivi qui échoue
/// n'empêche pas l'outil.
fn following(ctx: &Ctx, tool: &Tool, page: Option<PageInfo>, run: impl FnOnce() -> Result<Output, String>) -> Result<Output, String> {
    let follow = |page: PageId| {
        if let Err(error) = collect::follow(ctx, page) {
            log::debug!("MCP : page {page} non suivie : {error}");
        }
    };
    if tool.name == "new_page" {
        let before = ctx.pages();
        let result = run();
        if let (Ok(before), Ok(after)) = (before, ctx.pages()) {
            let new = |page: &&PageInfo| page.web && before.iter().all(|other| other.id != page.id);
            after.iter().filter(new).for_each(|page| follow(page.id));
        }
        return result;
    }
    // Un outil concurrent passe pendant un dialogue : la page ne répondrait pas.
    let aimed = !tool.concurrent && tool.name != "close_page" && (tool.params)().iter().any(|(name, _)| name.trim_end_matches('*') == "pageId");
    let page = page.filter(|page| page.web && aimed).map(|page| page.id);
    page.into_iter().for_each(follow);
    let result = run();
    // Les cadres apparus entre-temps.
    page.into_iter().for_each(follow);
    result
}

const READ_ONLY: &str = "cette clé est en lecture seule : elle ne peut pas utiliser cet outil";

/// L'adresse demandée est-elle un fichier de l'ordinateur ?
fn is_local_file(address: &str) -> bool {
    let address = address.trim().trim_start_matches("view-source:").trim_start();
    let drive = address.as_bytes().get(1) == Some(&b':') && address.as_bytes()[0].is_ascii_alphabetic();
    drive || address.starts_with(['/', '\\', '~']) || address.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("file:"))
}

/// Exécute un outil connu ([`exists`]).
pub fn run(ctx: &Ctx, name: &str, args: &Value) -> Result<Output, String> {
    if !ctx.access.files && args.get("url").and_then(Value::as_str).is_some_and(is_local_file) {
        return Err("cette clé n'a pas accès aux fichiers de l'ordinateur".into());
    }
    if let Some(tool) = all().find(|tool| tool.name == name) {
        if !tool.read_only && !ctx.access.control {
            return Err(READ_ONLY.into());
        }
        if !available(tool, &**ctx.backend) {
            return Err(format!("« {name} » n'existe pas avec ce moteur : il faut WebView2 (Windows)"));
        }
        let page = ctx.page(args).ok();
        let state = page.as_ref().map(|page| ctx.sessions.page(page.id));
        let _busy = state.as_ref().filter(|_| !tool.concurrent).map(|state| lock(&state.busy));
        if !ctx.backend.has_cdp() {
            return lite::run(ctx, name, args);
        }
        return following(ctx, tool, page, || (tool.run)(ctx, args));
    }
    let own = ctx.backend.own_tools();
    let tool = own.iter().find(|tool| tool["name"] == name).ok_or_else(|| format!("outil inconnu : {name}"))?;
    if !is_read_only(tool) && !ctx.access.control {
        return Err(READ_ONLY.into());
    }
    let value = ctx.backend.browser(name, args.clone(), CDP_TIMEOUT)?;
    Ok(match value.get("image_png").and_then(Value::as_str) {
        Some(png) => Output::image("image/png", png),
        None => Output::json(&value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_files_are_recognised() {
        for address in ["file:///C:/a.txt", " FILE://x", "C:\\Users\\a", "d:/x", "/etc/hosts", "\\\\nas\\partage", "~/a", "view-source:file:///x"] {
            assert!(is_local_file(address), "{address}");
        }
        for address in ["https://exemple.test/file:", "titanfox://settings", "localhost:3000", "météo", ""] {
            assert!(!is_local_file(address), "{address}");
        }
    }
}
