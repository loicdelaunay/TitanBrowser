//! Addons livrés avec TitanFox, inclus dans le programme.

use crate::{Addon, Origin};

macro_rules! files {
    ($folder:literal: $($name:literal),+ $(,)?) => {
        &[$(($name, include_str!(concat!("../../../addons/", $folder, "/", $name)))),+]
    };
}

const ADDONS: [&[(&str, &str)]; 1] = [files!("youtube-music": "addon.json", "page.js", "style.css")];

pub fn all() -> Vec<Addon> {
    ADDONS
        .iter()
        .filter_map(|files| {
            let read = |name: &str| {
                files.iter().find(|(file, _)| *file == name).map(|(_, text)| (*text).to_owned()).ok_or_else(|| anyhow::anyhow!("absent"))
            };
            read("addon.json").and_then(|manifest| Addon::new(&manifest, Origin::Builtin, None, read)).ok()
        })
        .collect()
}
