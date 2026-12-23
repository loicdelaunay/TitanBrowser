//! Pistes que la page ajoute elle-même à la trace, avec `console.timeStamp` ou
//! `performance.measure` (`detail.devtools`).

use std::collections::HashMap;

use serde_json::Value;

use super::events::Event;
use super::insights::ms;

pub struct Track {
    pub name: String,
    pub group: Option<String>,
    pub entries: Vec<Entry>,
}

pub struct Entry {
    pub name: String,
    pub ts: f64,
    pub duration: f64,
    pub details: Vec<(String, String)>,
}

pub fn read(list: &[Event]) -> Vec<Track> {
    let mut tracks: Vec<Track> = Vec::new();
    let mut add = |name: &str, group: Option<&str>, entry: Entry| {
        let group = group.filter(|group| !group.is_empty());
        match tracks.iter_mut().find(|track| track.name == name && track.group.as_deref() == group) {
            Some(track) => track.entries.push(entry),
            None => tracks.push(Track { name: name.to_owned(), group: group.map(str::to_owned), entries: vec![entry] }),
        }
    };
    let same = |event: &Event| (event.pid, event.name.clone(), event.id2.to_string());
    let ends: HashMap<_, f64> = list.iter().filter(|event| event.ph == "e").map(|event| (same(event), event.ts)).collect();
    // Étapes nommées, qui peuvent servir de début ou de fin à une autre.
    let mut stamps: HashMap<&str, f64> = HashMap::new();
    for event in list {
        if event.name == "TimeStamp" {
            let data = event.data();
            let name = data["name"].as_str().or(data["message"].as_str()).unwrap_or_default();
            stamps.insert(name, event.ts);
            let Some(track) = data["track"].as_str().filter(|track| !track.is_empty()) else { continue };
            let time = |value: &Value| value.as_f64().or_else(|| stamps.get(value.as_str()?).copied());
            let end = time(&data["end"]).unwrap_or(event.ts);
            let start = time(&data["start"]).unwrap_or(end);
            let entry = Entry { name: name.to_owned(), ts: start, duration: (end - start).max(0.), details: Vec::new() };
            add(track, data["trackGroup"].as_str(), entry);
        } else if event.ph == "b" {
            let detail: Value = event.args["detail"].as_str().and_then(|detail| serde_json::from_str(detail).ok()).unwrap_or_default();
            let devtools = &detail["devtools"];
            let (Some(track), Some(end)) = (devtools["track"].as_str(), ends.get(&same(event))) else { continue };
            let mut details: Vec<(String, String)> = devtools["properties"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_str().map_or_else(|| pair[1].to_string(), str::to_owned))))
                .collect();
            details.extend(devtools["tooltipText"].as_str().map(|text| ("infobulle".to_owned(), text.to_owned())));
            add(track, devtools["trackGroup"].as_str(), Entry { name: event.name.clone(), ts: event.ts, duration: end - event.ts, details });
        }
    }
    tracks
}

fn count(entries: usize) -> String {
    format!("{entries} entrée{}", if entries > 1 { "s" } else { "" })
}

/// Liste des pistes, pour le résumé de la trace.
pub fn summary(tracks: &[Track]) -> String {
    let mut text = String::new();
    for track in tracks {
        let group = track.group.as_ref().map(|group| format!(" (groupe « {group} »)")).unwrap_or_default();
        text += &format!("- {}{group} : {}\n", track.name, count(track.entries.len()));
    }
    text
}

pub struct Filter<'a> {
    pub name: &'a str,
    pub group: Option<&'a str>,
    pub bounds: (f64, f64),
    pub page: usize,
    pub page_size: usize,
}

pub fn detail(tracks: &[Track], filter: &Filter) -> Result<String, String> {
    let found: Vec<&Track> = tracks.iter().filter(|track| track.name == filter.name && (filter.group.is_none() || track.group.as_deref() == filter.group)).collect();
    if found.is_empty() {
        let known = summary(tracks);
        let known = if known.is_empty() { "aucune" } else { known.trim_end() };
        return Err(format!("aucune piste de ce nom. Pistes de la trace :\n{known}"));
    }
    let mut text = String::new();
    for track in found {
        let entries: Vec<&Entry> = track.entries.iter().filter(|entry| entry.ts <= filter.bounds.1 && entry.ts + entry.duration >= filter.bounds.0).collect();
        if let Some(group) = &track.group {
            text += &format!("# Groupe : {group}\n");
        }
        text += &format!("## Piste : {} ({})\n", track.name, count(entries.len()));

        let mut totals: Vec<(&str, usize, f64, f64)> = Vec::new();
        for entry in &entries {
            match totals.iter_mut().find(|total| total.0 == entry.name) {
                Some((_, count, total, max)) => {
                    *count += 1;
                    *total += entry.duration;
                    *max = max.max(entry.duration);
                },
                None => totals.push((&entry.name, 1, entry.duration, entry.duration)),
            }
        }
        totals.sort_by(|a, b| b.2.total_cmp(&a.2));
        text += "Plus longues entrées (durée comprise) :\n";
        for (name, count, total, max) in totals.iter().take(10) {
            text += &format!("- {name} : nombre {count}, total {}, maximum {}\n", ms(*total), ms(*max));
        }

        text += "Entrées :\n";
        for entry in entries.iter().skip(filter.page * filter.page_size).take(filter.page_size) {
            let details: String = entry.details.iter().map(|(name, value)| format!(", {name} : {value}")).collect();
            text += &format!("- {}, ts : {:.0}, durée : {}{details}\n", entry.name, entry.ts, ms(entry.duration));
        }
        let pages = entries.len().div_ceil(filter.page_size);
        if pages > 1 {
            text += &format!("Page {} sur {pages} (pageIdx commence à 0).\n", filter.page + 1);
        }
    }
    Ok(text)
}
