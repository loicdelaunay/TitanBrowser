//! Valeurs JavaScript et piles d'appels reçues du moteur, mises en texte.

use serde_json::Value;

use super::truncate;

const DESCRIPTION_MAX: usize = 400;
const STACK_MAX_LINES: usize = 50;

fn str_of<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

/// Un `Runtime.RemoteObject`, comme la console de Chrome : `(3) [1, 2, 3]`,
/// `{a: 1}`, `Map(1) {1 => 2}`…
pub fn describe(object: &Value) -> String {
    let subtype = str_of(object, "subtype");
    if object["type"] == "object" && !matches!(subtype, "node" | "trustedtype") && object["preview"].is_object() {
        return preview(&object["preview"]);
    }
    if let Some(text) = object["value"].as_str() {
        return text.to_owned();
    }
    if let Some(text) = object["unserializableValue"].as_str() {
        return text.to_owned();
    }
    if let Some(text) = object["description"].as_str() {
        return truncate(text, DESCRIPTION_MAX);
    }
    match object.get("value") {
        Some(value) => value.to_string(),
        None => str_of(object, "type").to_owned(),
    }
}

/// Se représente fidèlement en JSON (sinon : son aperçu).
pub fn is_json(object: &Value) -> bool {
    match str_of(object, "type") {
        "object" => matches!(str_of(object, "subtype"), "" | "array" | "null"),
        "function" | "symbol" | "bigint" => false,
        _ => object.get("unserializableValue").is_none(),
    }
}

pub fn is_error(object: &Value) -> bool {
    object["type"] == "object" && object["subtype"] == "error"
}

fn property(kind: &str, subtype: &str, text: &str) -> String {
    match kind {
        "accessor" => "(...)".into(),
        "function" => "ƒ".into(),
        "string" => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n")),
        "object" if subtype.is_empty() && text == "Object" => "{…}".into(),
        _ => text.to_owned(),
    }
}

fn preview(preview: &Value) -> String {
    let subtype = str_of(preview, "subtype");
    let description = str_of(preview, "description");
    if matches!(
        subtype,
        "arraybuffer" | "dataview" | "date" | "error" | "internal#entry" | "null" | "node" | "regexp" | "trustedtype" | "webassemblymemory"
    ) {
        return description.to_owned();
    }
    let array = matches!(subtype, "array" | "typedarray");
    let properties = preview["properties"].as_array().map(Vec::as_slice).unwrap_or_default();
    let value = |item: &Value, text: &str| property(str_of(item, "type"), str_of(item, "subtype"), str_of(item, text));
    let mut items: Vec<String> = Vec::new();
    if let Some(entries) = preview["entries"].as_array() {
        for entry in entries {
            let text = value(&entry["value"], "description");
            items.push(match entry.get("key") {
                Some(key) => format!("{} => {text}", value(key, "description")),
                None => text,
            });
        }
    } else {
        for item in properties {
            let name = str_of(item, "name");
            let text = value(item, "value");
            match name {
                _ if array && name == items.len().to_string() => items.push(text),
                "[[PrimitiveValue]]" => items.push(text),
                "[[PromiseState]]" | "[[GeneratorState]]" => items.push(format!("<{}>", str_of(item, "value"))),
                "[[PromiseResult]]" => match items.last_mut() {
                    Some(state) if state != "<pending>" => *state = format!("{state}: {text}"),
                    _ => {},
                },
                _ if !array && item["type"] == "accessor" => {},
                _ => items.push(format!("{name}: {text}")),
            }
        }
    }
    if preview["overflow"] == true {
        items.push("…".into());
    }
    let items = items.join(", ");
    if !array {
        return if description == "Object" { format!("{{{items}}}") } else { format!("{description} {{{items}}}") };
    }
    // « Array(3) » → « (3) » ; un tableau d'un élément se passe de longueur.
    let (name, length) = description.trim_end_matches([')', ']']).rsplit_once(['(', '[']).unwrap_or((description, "0"));
    let name = if name == "Array" { "" } else { name };
    let length = if matches!(length, "0" | "1") { String::new() } else { format!("({length})") };
    format!("{name}{length} [{items}]").trim_start().to_owned()
}

/// Appels d'une pile (`Runtime.StackTrace`), appelants asynchrones compris.
/// Lignes et colonnes comptées à partir de 1.
pub fn frames(stack: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let mut fragment = Some(stack);
    let mut first = true;
    while let Some(stack) = fragment.filter(|stack| stack.is_object()) {
        let frames = stack["callFrames"].as_array().map(Vec::as_slice).unwrap_or_default();
        if !first && !frames.is_empty() {
            let title = stack["description"].as_str().unwrap_or("async");
            lines.push(format!("{:-<40}", format!("--- {title} ")));
        }
        lines.extend(frames.iter().map(frame));
        first = false;
        fragment = stack.get("parent");
    }
    lines
}

fn frame(frame: &Value) -> String {
    let name = Some(str_of(frame, "functionName")).filter(|name| !name.is_empty()).unwrap_or("<anonymous>");
    let url = str_of(frame, "url");
    if url.is_empty() {
        return format!("at {name}");
    }
    let position = |name: &str| frame[name].as_i64().unwrap_or(0);
    if url.starts_with("wasm://") {
        return format!("at {name} ({url}:0x{:x})", position("columnNumber"));
    }
    format!("at {name} ({url}:{}:{})", position("lineNumber") + 1, position("columnNumber") + 1)
}

/// Assemble des lignes de pile, en nombre limité.
pub fn join_frames(mut lines: Vec<String>) -> String {
    if lines.len() > STACK_MAX_LINES {
        let more = lines.len() - STACK_MAX_LINES;
        lines.truncate(STACK_MAX_LINES);
        lines.push(format!("... and {more} more frames"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_read_like_in_the_console() {
        assert_eq!(describe(&json!({ "type": "string", "value": "a" })), "a");
        assert_eq!(describe(&json!({ "type": "number", "value": 3 })), "3");
        assert_eq!(describe(&json!({ "type": "undefined" })), "undefined");
        assert_eq!(describe(&json!({ "type": "bigint", "unserializableValue": "1n", "description": "1n" })), "1n");
        let array = json!({ "type": "object", "subtype": "array", "preview": {
            "type": "object", "subtype": "array", "description": "Array(2)", "overflow": false,
            "properties": [{ "name": "0", "type": "number", "value": "1" }, { "name": "1", "type": "string", "value": "b" }] } });
        assert_eq!(describe(&array), "(2) [1, 'b']");
        let object = json!({ "type": "object", "preview": {
            "type": "object", "description": "Object", "overflow": true,
            "properties": [{ "name": "a", "type": "object", "value": "Object" }] } });
        assert_eq!(describe(&object), "{a: {…}, …}");
        let map = json!({ "type": "object", "subtype": "map", "preview": {
            "type": "object", "subtype": "map", "description": "Map(1)", "overflow": false, "properties": [],
            "entries": [{ "key": { "type": "string", "description": "k" }, "value": { "type": "number", "description": "2" } }] } });
        assert_eq!(describe(&map), "Map(1) {'k' => 2}");
    }

    #[test]
    fn stacks_count_from_one() {
        let stack = json!({
            "callFrames": [{ "functionName": "f", "url": "http://a/x.js", "lineNumber": 2, "columnNumber": 0 }],
            "parent": { "description": "setTimeout", "callFrames": [{ "functionName": "", "url": "", "lineNumber": 0, "columnNumber": 0 }] },
        });
        assert_eq!(frames(&stack), ["at f (http://a/x.js:3:1)", "--- setTimeout -------------------------", "at <anonymous>"]);
    }
}
