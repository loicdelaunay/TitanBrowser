//! Installation d'un addon : un dossier, ou une archive .zip qui le contient.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use sha2::{Digest, Sha256};

use crate::{Addon, user_dir};

const MAX_FILES: usize = 500;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// Fichiers d'un addon : chemin relatif et contenu.
pub(crate) type Files = Vec<(PathBuf, Vec<u8>)>;

/// Empreinte du contenu, posée à l'installation d'un addon du catalogue :
/// tant qu'elle correspond, personne n'a modifié ses fichiers et il peut être
/// mis à jour tout seul.
const SEAL: &str = ".catalogue";

fn seal(files: &Files) -> String {
    let mut files: Vec<_> = files.iter().map(|(path, bytes)| (path.to_string_lossy().replace('\\', "/"), bytes)).collect();
    files.sort();
    let mut hash = Sha256::new();
    for (path, bytes) in files {
        hash.update(format!("{path}\0{}\0", bytes.len()));
        hash.update(bytes);
    }
    hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// L'addon de `folder` vient-il du catalogue, tel quel ?
pub(crate) fn is_sealed(folder: &Path) -> bool {
    let Ok(expected) = fs::read_to_string(folder.join(SEAL)) else { return false };
    let mut files = Files::new();
    read_folder(folder, Path::new(""), &mut files).is_ok() && seal(&files) == expected.trim()
}

/// Archive .zip d'un addon, toujours identique pour les mêmes fichiers.
pub(crate) fn pack(files: &[(PathBuf, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut files: Vec<_> = files.iter().map(|(path, bytes)| (path.to_string_lossy().replace('\\', "/"), bytes)).collect();
    files.sort();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for (path, bytes) in files {
        writer.start_file(path, options)?;
        writer.write_all(bytes)?;
    }
    Ok(writer.finish()?.into_inner())
}

/// Archive du dossier d'un addon (voir [`pack`]).
pub fn pack_folder(folder: &Path) -> Result<Vec<u8>> {
    let mut files = Files::new();
    read_folder(folder, Path::new(""), &mut files)?;
    pack(&files)
}

/// Installe une archive du catalogue, qui doit bien contenir `id` en `version`.
pub(crate) fn install_archive(data_dir: &Path, bytes: &[u8], id: &str, version: &str) -> Result<Addon> {
    place(data_dir, read_zip(bytes)?, None, true, |addon| {
        if addon.id() != id || addon.manifest.version != version {
            bail!("l'archive contient {} {}, pas {id} {version}", addon.id(), addon.manifest.version);
        }
        Ok(())
    })
}

/// Installe l'addon de `source` (dossier ou .zip) dans le profil, à la place
/// de sa version précédente. Rien n'est changé s'il n'est pas valable.
pub fn install(data_dir: &Path, source: &Path) -> Result<Addon> {
    let files = if source.is_dir() {
        let mut files = Files::new();
        read_folder(source, Path::new(""), &mut files)?;
        files
    } else {
        read_zip(&fs::read(source).with_context(|| format!("{} illisible", source.display()))?)?
    };
    place(data_dir, files, Some(source), false, |_| Ok(()))
}

/// Installe des fichiers préparés par TitanFox (script utilisateur) : jamais
/// mis à jour tout seuls.
pub(crate) fn place_user(data_dir: &Path, files: Files) -> Result<Addon> {
    place(data_dir, files, None, false, |_| Ok(()))
}

/// Pose les fichiers dans le profil. `source` : d'où ils viennent, pour une
/// installation à la main. `sealed` : ils viennent du catalogue, tels quels.
fn place(data_dir: &Path, files: Files, source: Option<&Path>, sealed: bool, check: impl FnOnce(&Addon) -> Result<()>) -> Result<Addon> {
    let root = files
        .iter()
        .filter(|(path, _)| path.file_name().is_some_and(|name| name == "addon.json"))
        .filter_map(|(path, _)| path.parent().map(Path::to_path_buf))
        .min_by_key(|path| path.components().count())
        .context("addon.json introuvable")?;

    let dir = user_dir(data_dir);
    let staging = dir.join(format!(".installation-{}", std::process::id()));
    let result = (|| {
        let _ = fs::remove_dir_all(&staging);
        let files: Files =
            files.into_iter().filter_map(|(path, bytes)| Some((path.strip_prefix(&root).ok()?.to_path_buf(), bytes))).collect();
        for (path, bytes) in &files {
            let target = staging.join(path);
            fs::create_dir_all(target.parent().unwrap_or(&staging))?;
            fs::write(target, bytes)?;
        }
        if sealed {
            fs::write(staging.join(SEAL), seal(&files))?;
        }
        let addon = Addon::read(&staging)?;
        check(&addon)?;
        let target = dir.join(addon.id());
        if source.and_then(|source| source.canonicalize().ok()).is_some_and(|source| target.canonicalize().is_ok_and(|target| source == target)) {
            bail!("cet addon est déjà dans le dossier des addons");
        }
        if target.exists() {
            fs::remove_dir_all(&target).context("ancienne version non remplacée")?;
        }
        fs::rename(&staging, &target).context("installation impossible")?;
        Addon::read(&target)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

/// Retire un addon du profil (jamais un addon livré avec TitanFox).
pub fn remove(data_dir: &Path, addon: &Addon) -> Result<()> {
    let dir = user_dir(data_dir);
    let folder = addon.folder.as_deref().filter(|folder| folder.parent() == Some(dir.as_path())).context("addon livré avec TitanFox")?;
    fs::remove_dir_all(folder).with_context(|| format!("{} n'a pas pu être retiré", folder.display()))
}

fn read_folder(root: &Path, relative: &Path, files: &mut Files) -> Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let path = relative.join(entry.file_name());
        // Ni liens, ni dossiers cachés (`.git`).
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            read_folder(root, &path, files)?;
        } else if kind.is_file() {
            if files.len() >= MAX_FILES || entry.metadata()?.len() > MAX_BYTES {
                bail!("trop de fichiers, ou fichier trop volumineux : est-ce bien le dossier d'un addon ?");
            }
            files.push((path, fs::read(entry.path())?));
        }
    }
    Ok(())
}

pub(crate) fn read_zip(bytes: &[u8]) -> Result<Files> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("archive .zip illisible")?;
    if archive.len() > MAX_FILES {
        bail!("trop de fichiers dans l'archive");
    }
    let mut files = Files::new();
    let mut left = MAX_BYTES;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).context("archive .zip abîmée")?;
        let Some(path) = entry.enclosed_name().filter(|path| path.components().all(|part| matches!(part, Component::Normal(_)))) else {
            bail!("chemin dangereux dans l'archive");
        };
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let mut content = Vec::new();
        (&mut entry).take(left + 1).read_to_end(&mut content)?;
        left = left.checked_sub(content.len() as u64).context("archive trop volumineuse")?;
        files.push((path, content));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{"id":"essai","name":"Essai","version":"1","pages":[{"matches":["https://a.fr/*"],"js":["src/a.js"]}]}"#;

    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn archives_and_folders_are_installed_and_removed() {
        let data = std::env::temp_dir().join(format!("titanfox-install-{}", crate::secret()));
        fs::create_dir_all(&data).unwrap();
        let archive = data.join("essai.zip");
        // Archive faite à la main : un dossier autour des fichiers.
        fs::write(&archive, zip(&[("essai-main/addon.json", MANIFEST), ("essai-main/src/a.js", "1")])).unwrap();
        let addon = install(&data, &archive).unwrap();
        assert_eq!(addon.id(), "essai");
        assert!(crate::load(&data).0.iter().any(|addon| addon.id() == "essai" && addon.origin == crate::Origin::User));

        // Nouvelle version depuis un dossier ; une version cassée ne remplace rien.
        let folder = data.join("source");
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("addon.json"), MANIFEST.replace(r#""version":"1""#, r#""version":"2""#)).unwrap();
        assert!(install(&data, &folder).is_err(), "src/a.js manque");
        assert_eq!(Addon::read(&user_dir(&data).join("essai")).unwrap().manifest.version, "1");
        fs::write(folder.join("src/a.js"), "2").unwrap();
        assert_eq!(install(&data, &folder).unwrap().manifest.version, "2");

        fs::write(&archive, zip(&[("../addon.json", MANIFEST)])).unwrap();
        assert!(install(&data, &archive).is_err());
        assert_eq!(fs::read_dir(user_dir(&data)).unwrap().count(), 1, "aucun reste d'installation");

        remove(&data, &addon).unwrap();
        assert!(!user_dir(&data).join("essai").exists());
        fs::remove_dir_all(data).unwrap();
    }
}
