//! Range les addons du dépôt dans le catalogue publié sur GitHub.
//!
//!   cargo run -p titanfox-addons --example catalogue
//!
//! Pour chaque dossier `addons/<id>` : crée `catalogue/v1/<id>/<version>.zip`
//! et réécrit `index.json`. Une version déjà publiée ne change plus : après
//! une modification, il faut augmenter `version` dans `addon.json`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::json;
use titanfox_addons::catalogue::{Entry, digest};
use titanfox_addons::{Addon, pack_folder};

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons").canonicalize()?;
    let folder = root.join("catalogue/v1");
    let mut sources: Vec<PathBuf> =
        fs::read_dir(&root)?.flatten().map(|entry| entry.path()).filter(|path| path.join("addon.json").is_file()).collect();
    sources.sort();
    // Garder les anciennes versions en premier pour les clients Android qui
    // installent la première entrée par identifiant après filtrage de la liste.
    let mut entries: Vec<Entry> = serde_json::from_slice(&fs::read(folder.join("compat.json"))?)?;
    for entry in &entries {
        if digest(&fs::read(folder.join(&entry.file))?) != entry.sha256 {
            bail!("Archive de compatibilité modifiée : {}", entry.file);
        }
    }
    for source in sources {
        let addon = Addon::read(&source)?;
        let manifest = &addon.manifest;
        if source.file_name().is_none_or(|name| name != manifest.id.as_str()) {
            bail!("{} : le dossier doit porter l'identifiant de l'addon", source.display());
        }
        let bytes = pack_folder(&source)?;
        let file = format!("{}/{}.zip", manifest.id, manifest.version);
        let target = folder.join(&file);
        match fs::read(&target) {
            Ok(published) if published != bytes => {
                bail!("{file} est déjà publié avec un autre contenu : augmentez « version » dans addon.json")
            },
            Ok(_) => println!("inchangé : {file}"),
            Err(_) => {
                fs::create_dir_all(folder.join(&manifest.id))?;
                fs::write(&target, &bytes)?;
                println!("ajouté : {file} ({} octets)", bytes.len());
            },
        }
        entries.push(Entry {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            description: manifest.description.clone(),
            author: manifest.author.clone(),
            platforms: manifest.platforms.clone(),
            min_titanfox: manifest.min_titanfox.clone(),
            file,
            sha256: digest(&bytes),
        });
    }
    fs::write(folder.join("index.json"), serde_json::to_string_pretty(&json!({ "format": 1, "addons": entries }))? + "\n")?;
    Ok(())
}
