//! Points de journalisation : une ligne de code écrit dans la console à chaque
//! passage, sans arrêter la page ni changer sa source.
//!
//! Chacun est un point d'arrêt dont la condition journalise puis vaut faux ;
//! par prudence, tout arrêt est aussi désactivé (un `debugger;` de la page la
//! figerait, faute de débogueur pour la relancer).

use std::collections::{HashSet, VecDeque};

use serde_json::{Value, json};

use super::target;
use crate::ctx::{Ctx, Output, PageId, lock, number};
use crate::tools::{Tool, page_id};

const FORMAT: &str = "<url>:<ligne>[:<colonne>] <expression>";
const MAX_SCRIPTS: usize = 5000;
const MAX_LOGPOINTS: usize = 200;

#[derive(Default)]
pub struct State {
    /// Adresses des scripts connus du débogueur.
    pub scripts: VecDeque<String>,
    set: Vec<String>,
}

impl State {
    pub fn parsed(&mut self, params: &Value) {
        let url = params["url"].as_str().unwrap_or_default();
        if url.is_empty() || self.scripts.iter().any(|known| known == url) {
            return;
        }
        if self.scripts.len() >= MAX_SCRIPTS {
            self.scripts.pop_front();
        }
        self.scripts.push_back(url.to_owned());
    }

    /// Script désigné par son adresse, ou par la fin de son chemin.
    fn find(&self, url: &str) -> Result<String, String> {
        if self.scripts.iter().any(|script| script == url) {
            return Ok(url.to_owned());
        }
        let path = |script: &str| script.split(['?', '#']).next().unwrap_or_default().to_owned();
        let suffix = format!("/{url}");
        let found: Vec<&String> = self.scripts.iter().filter(|script| script.ends_with(&suffix) || path(script).ends_with(&suffix)).collect();
        match found[..] {
            [script] => Ok(script.clone()),
            [] => {
                let name = |url: &str| path(url).rsplit('/').next().unwrap_or_default().to_lowercase();
                let similar: Vec<&str> = self.scripts.iter().filter(|script| name(script) == name(url)).take(5).map(String::as_str).collect();
                let similar = if similar.is_empty() { String::new() } else { format!(" Scripts du même nom : {}.", similar.join(", ")) };
                Err(format!(
                    "aucun script de la page ne correspond à « {url} ». Donner l'adresse du script tel que la page le reçoit, ou la fin de \
                     son chemin ; les fichiers d'origine (source maps) ne sont pas reconnus.{similar}"
                ))
            },
            _ => {
                let all: Vec<&str> = found.into_iter().map(String::as_str).collect();
                Err(format!("« {url} » désigne plusieurs scripts : {}. Donner un chemin plus long.", all.join(", ")))
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Logpoint {
    url: String,
    /// À partir de 1, comme la colonne.
    line: u64,
    column: Option<u64>,
    expression: String,
}

/// Lit `<url>:<ligne>[:<colonne>] <expression>` ; l'adresse peut contenir des « : ».
fn parse(text: &str) -> Result<Logpoint, String> {
    let wrong = || format!("point « {text} » mal écrit ; format attendu : {FORMAT}, par exemple src/app.js:42 'total', cart.total");
    let (place, expression) = text.trim().split_once(char::is_whitespace).ok_or_else(wrong)?;
    let expression = expression.trim().to_owned();
    let mut parts: Vec<&str> = place.split(':').collect();
    let mut numbers = Vec::new();
    while numbers.len() < 2
        && parts.len() > 1
        && let Some(n) = parts.last().and_then(|part| part.parse::<u64>().ok())
    {
        numbers.push(n);
        parts.pop();
    }
    let (line, column) = match numbers[..] {
        [line] => (line, None),
        [column, line] => (line, Some(column)),
        _ => return Err(wrong()),
    };
    let url = parts.join(":");
    if url.is_empty() || expression.is_empty() {
        return Err(wrong());
    }
    if line == 0 || column == Some(0) {
        return Err(format!("point « {text} » : lignes et colonnes se comptent à partir de 1"));
    }
    Ok(Logpoint { url, line, column, expression })
}

fn place(url: &str, line: u64, column: Option<u64>) -> String {
    match column {
        Some(column) => format!("{url}:{line}:{column}"),
        None => format!("{url}:{line}"),
    }
}

impl Logpoint {
    /// Condition du point d'arrêt : journalise, puis vaut faux. Une expression
    /// qui échoue le dit, sans déranger la page. Les retours à la ligne ferment
    /// un éventuel commentaire `//`.
    fn condition(&self) -> String {
        let place = json!(place(&self.url, self.line, self.column));
        format!("try {{ console.log({}\n) }} catch (error) {{ console.error('Point de journalisation', {place}, ':', String(error)) }}; false", self.expression)
    }

    /// L'expression s'écrit-elle comme les arguments de `console.log` ? Les deux
    /// formes ensemble écartent celles qui sortiraient des parenthèses.
    fn check(&self, ctx: &Ctx, page: PageId) -> Result<(), String> {
        for script in [format!("[{}\n]", self.expression), format!("console.log({}\n)", self.expression)] {
            let params = json!({ "expression": script, "sourceURL": "", "persistScript": false });
            let reply = ctx.cdp(page, "Runtime.compileScript", params)?;
            if let Some(details) = reply.get("exceptionDetails") {
                let error = details["exception"]["description"].as_str().or(details["text"].as_str()).unwrap_or("erreur de syntaxe");
                return Err(format!("l'expression « {} » ne se compile pas : {error}. L'écrire comme les arguments de console.log(…).", self.expression));
            }
        }
        Ok(())
    }
}

pub const SET: Tool = Tool {
    name: "set_logpoints",
    description: "Définit tous les points de journalisation de la page : ceux qui ne sont pas dans la liste sont retirés, une liste \
                  vide les retire tous. Un tel point écrit des expressions dans la console chaque fois qu'une ligne s'exécute, sans \
                  arrêter la page ni changer sa source ; lire le résultat avec list_console_messages. Ils survivent aux \
                  rechargements, jusqu'à leur retrait ou la fermeture de la page. Les fichiers d'origine (source maps), les workers \
                  et les cadres d'autres sites ne sont pas pris en charge.",
    read_only: false,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            (
                "logpoints*",
                json!({
                    "type": "array",
                    "items": { "type": "string" },
                    "description": format!(
                        "Points au format {FORMAT}. L'adresse est celle d'un script de la page, entière ou la fin de son chemin. Ligne et \
                         colonne se comptent à partir de 1 ; une ligne sans code passe à la suivante. L'expression s'écrit comme les \
                         arguments de console.log(), voit les variables locales et s'évalue avant la ligne. Exemple : \"src/cart.js:42 \
                         'total', cart.total\". Liste vide : tout retirer."
                    ),
                }),
            ),
        ]
    },
    run: set,
};

fn set(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    if !args["logpoints"].is_array() {
        return Err("paramètre « logpoints » manquant : une liste, éventuellement vide".into());
    }
    let wanted = super::texts(args, "logpoints")?.iter().map(|text| parse(text)).collect::<Result<Vec<_>, _>>()?;
    if wanted.len() > MAX_LOGPOINTS {
        return Err(format!("trop de points : {MAX_LOGPOINTS} au plus"));
    }
    let page = target(ctx, args)?;
    let state = ctx.sessions.page(page);
    let previous = std::mem::take(&mut lock(&state.collect).logpoints.set);
    if wanted.is_empty() {
        remove(ctx, page, &previous);
        if !previous.is_empty() {
            ctx.cdp(page, "Debugger.disable", json!({}))?;
            lock(&state.collect).logpoints.scripts.clear();
        }
        return Ok(Output::text("No logpoints are set on the page."));
    }

    // Tout est vérifié avant de rien changer ; `Debugger.enable` annonce les
    // scripts déjà chargés.
    let resolved = (|| {
        ctx.cdp(page, "Debugger.enable", json!({}))?;
        ctx.cdp(page, "Debugger.setSkipAllPauses", json!({ "skip": true }))?;
        let mut resolved: Vec<Logpoint> = Vec::new();
        for mut point in wanted {
            point.check(ctx, page)?;
            point.url = lock(&state.collect).logpoints.find(&point.url)?;
            // Le dernier point donné pour un endroit l'emporte.
            resolved.retain(|other| (&other.url, other.line, other.column) != (&point.url, point.line, point.column));
            resolved.push(point);
        }
        Ok::<_, String>(resolved)
    })();
    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(error) => {
            if previous.is_empty() {
                // Rien à surveiller : le débogueur ralentirait la page pour rien.
                let _ = ctx.cdp(page, "Debugger.disable", json!({}));
                lock(&state.collect).logpoints.scripts.clear();
            }
            lock(&state.collect).logpoints.set = previous;
            return Err(error);
        },
    };

    remove(ctx, page, &previous);
    let mut lines = Vec::new();
    let mut unbound = Vec::new();
    let mut used = HashSet::new();
    for point in &resolved {
        let place = place(&point.url, point.line, point.column);
        let (id, found) = match add(ctx, page, point) {
            Ok(added) => added,
            Err(error) => {
                unbound.push(format!("{place} ({error})"));
                continue;
            },
        };
        let Some(line) = found else {
            remove(ctx, page, &[id]);
            unbound.push(place);
            continue;
        };
        if used.insert(id.clone()) {
            lock(&state.collect).logpoints.set.push(id);
        }
        let moved = if line == point.line { String::new() } else { format!(", moved to line {line}") };
        lines.push(format!("- {place} logging `{}` [bound{moved}]", point.expression));
    }

    let mut out = Output::default();
    if lines.is_empty() {
        out.push("No logpoints are set on the page.");
    } else {
        out.push(format!("{} logpoint(s) set on the page:", lines.len()));
        lines.iter().for_each(|line| out.push(line));
    }
    if !unbound.is_empty() {
        return Err(format!("{}\nPas de code exécutable à : {}. Choisir des lignes qui en contiennent ; les autres points sont en place.", out.text, unbound.join(", ")));
    }
    out.push("Le résultat apparaît dans list_console_messages dès qu'une de ces lignes s'exécute ; get_console_message montre les objets en entier.");
    Ok(out)
}

/// Pose un point : son identifiant et la ligne retenue par le moteur.
fn add(ctx: &Ctx, page: PageId, point: &Logpoint) -> Result<(String, Option<u64>), String> {
    let mut params = json!({ "url": point.url, "lineNumber": point.line - 1, "condition": point.condition() });
    if let Some(column) = point.column {
        params["columnNumber"] = json!(column - 1);
    }
    let reply = ctx.cdp(page, "Debugger.setBreakpointByUrl", params)?;
    let id = reply["breakpointId"].as_str().ok_or("point refusé par le moteur")?.to_owned();
    Ok((id, reply["locations"][0].get("lineNumber").and_then(number).map(|line| line + 1)))
}

fn remove(ctx: &Ctx, page: PageId, ids: &[String]) {
    for id in ids {
        // Déjà disparu avec le moteur : rien à retirer.
        let _ = ctx.cdp(page, "Debugger.removeBreakpoint", json!({ "breakpointId": id }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_read() {
        let point = parse("http://a:80/x.js:4:2 'a b', c").unwrap();
        assert_eq!(point, Logpoint { url: "http://a:80/x.js".into(), line: 4, column: Some(2), expression: "'a b', c".into() });
        assert_eq!(parse("src/a.js:7 x").unwrap().column, None);
        for wrong in ["src/a.js x", "src/a.js:7", ":7 x", "a.js:0 x", "a.js:1:0 x", ""] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn scripts_are_found_by_the_end_of_their_path() {
        let mut state = State::default();
        for url in ["http://a/src/app.js?v=1", "http://a/lib/util.js", "http://b/lib/util.js"] {
            state.parsed(&json!({ "url": url }));
        }
        assert_eq!(state.find("src/app.js").unwrap(), "http://a/src/app.js?v=1");
        assert!(state.find("util.js").unwrap_err().contains("plusieurs"));
        assert!(state.find("autre/app.js").unwrap_err().contains("http://a/src/app.js"));
    }
}
