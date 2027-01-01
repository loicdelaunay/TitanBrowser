//! Créer un brouillon ou vérifier et empaqueter un addon sans modifier le catalogue.
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use serde_json::json;
use titanfox_addons::{Addon, Manifest, pack_folder};

fn create(parent: &Path, id: &str, host: &str, name: &str) -> Result<()> {
    ensure!(
        host.len() <= 253
            && host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            }),
        "Domaine attendu, par exemple www.exemple.fr"
    );
    let manifest = serde_json::to_string_pretty(&json!({
        "id": id, "name": name, "version": "1.0",
        "description": format!("Met en évidence les titres sur {host}."),
        "pages": [{
            "matches": [format!("https://{host}/*")], "run_at": "ready",
            "js": ["page.js"], "css": ["style.css"]
        }],
        "settings": [{"key":"titles","type":"toggle","label":"Souligner les titres","default":true}]
    }))?;
    Manifest::parse(&manifest)?;
    let dir = parent.join(id);
    fs::create_dir_all(parent)?;
    fs::create_dir(&dir).with_context(|| format!("Impossible de créer {} (déjà présent ?)", dir.display()))?;
    fs::write(dir.join("addon.json"), format!("{manifest}\n"))?;
    fs::write(
        dir.join("page.js"),
        format!(
            "function apply() {{\n  document.documentElement.classList.toggle('tf-{id}', titan.settings.get('titles'));\n}}\ntitan.settings.onChange(apply);\napply();\n"
        ),
    )?;
    fs::write(
        dir.join("style.css"),
        format!("html.tf-{id} h1 {{ text-decoration: underline; }}\n"),
    )?;
    fs::write(
        dir.join("README.md"),
        format!("# {name}\n\nSur https://{host}/, activez et désactivez le soulignement des titres depuis le menu ⋮.\n"),
    )?;
    println!("{}", dir.display());
    Ok(())
}

fn package(dir: &Path) -> Result<Vec<u8>> {
    let addon = Addon::read(dir)?;
    ensure!(
        dir.file_name().is_some_and(|s| s == addon.id()),
        "Le dossier doit s’appeler {}",
        addon.id()
    );
    for file in addon.manifest.pages.iter().flat_map(|page| &page.js) {
        let path = dir.join(file);
        // Les scripts sont des corps de fonction. Vérifier la syntaxe sans les exécuter.
        let result = Command::new("node")
            .args([
                "-e",
                "new Function('titan', require('node:fs').readFileSync(process.argv[1], 'utf8'))",
                "--",
            ])
            .arg(&path)
            .status()
            .context("Node.js est nécessaire pour vérifier les scripts")?;
        ensure!(result.success(), "Script invalide dans {}", path.display());
    }
    pack_folder(dir)
}

fn main() -> Result<()> {
    let drafts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.scratch/addons");
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, id, host, name] if cmd == "new" => create(&drafts, id, host, name),
        [cmd, path] if cmd == "check" => {
            println!("Addon valide ({} octets)", package(Path::new(path))?.len());
            Ok(())
        }
        [cmd, path, output] if cmd == "zip" => {
            use std::io::Write;
            let dir = Path::new(path).canonicalize()?;
            let output = std::path::absolute(output)?;
            ensure!(
                output.extension().is_some_and(|ext| ext == "zip")
                    && !output.parent().context("Destination attendue")?.canonicalize()?.starts_with(&dir),
                "Choisissez un fichier .zip hors du dossier source"
            );
            let bytes = package(&dir)?;
            fs::File::create_new(&output)?.write_all(&bytes)?;
            println!("{}", output.display());
            Ok(())
        }
        _ => anyhow::bail!("new <id> <domaine> <nom> | check <dossier> | zip <dossier> <fichier.zip>"),
    }
}

#[test]
fn draft_is_installable_and_never_overwritten() -> Result<()> {
    let root = std::env::temp_dir().join(format!("tf-atelier-{}", std::process::id()));
    fs::create_dir(&root)?;
    assert!(create(&root, "../test", "example.org", "Test").is_err());
    assert!(create(&root, "test", "*.org", "Test").is_err());
    create(&root, "test", "example.org", "Test")?;
    assert!(create(&root, "test", "example.org", "Autre").is_err());
    let archive = root.join("test.zip");
    fs::write(&archive, package(&root.join("test"))?)?;
    assert_eq!(titanfox_addons::install(&root.join("profile"), &archive)?.manifest.name, "Test");
    fs::remove_dir_all(root)?;
    Ok(())
}
