//! Modèles de traduction : liste publiée par Mozilla, téléchargement vérifié,
//! rangement dans le profil (`<profil>/traduction/`).
//!
//! Rien n'est demandé au réseau avant [`Store::install`], appelé après
//! l'accord de l'utilisateur ; Mozilla y voit une adresse IP et les langues
//! téléchargées, jamais une page.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::languages::{ENGINE_BYTES, download_bytes, language, route};

const RECORDS: &str = "https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models-v2/records";
const FILES: &str = "https://firefox-settings-attachments.cdn.mozilla.net/";
/// Moteur Bergamot de Firefox, version 1.1 (`translations-wasm`) : la dernière
/// qui va avec la colle JavaScript publiée (`assets/bergamot.js`). Les
/// suivantes en demandent une qui n'existe que dans Firefox.
const ENGINE_FILE: &str = "main-workspace/translations-wasm/76ec99f8-04d5-47df-8c52-a3a38d864141.wasm";
const ENGINE_SHA256: &str = "9bfb4cc9dc176c7cbaa6b2890d9f6868c0ada6f44168a0bb0903dbfb88278d92";
/// Dernière génération de modèles essayée avec ce moteur.
const MAX_MAJOR: u32 = 3;
/// Au-delà, ce n'est pas un modèle.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Fichiers d'un modèle, sous leur nom de `fileType`.
pub(crate) const KINDS: [&str; 5] = ["model", "lex", "vocab", "srcvocab", "trgvocab"];

/// Modèle installé, tel que le reçoit la page du traducteur.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Model {
    pub de: String,
    pub vers: String,
    pub version: String,
    /// `gemm-precision` de Marian.
    pub precision: String,
    pub fichiers: Vec<String>,
}

/// Modèle installé, pour les réglages.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub from: String,
    pub to: String,
    pub version: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct Attachment {
    hash: String,
    size: u64,
    location: String,
}

/// Fichier de la liste de Mozilla.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    name: String,
    version: String,
    file_type: String,
    source_language: String,
    target_language: String,
    decompressed_hash: String,
    attachment: Attachment,
    #[serde(default, rename = "filter_expression")]
    filter: Option<String>,
}

#[derive(Deserialize)]
struct Records {
    // Un fichier illisible (nouveau format) ne cache pas les autres.
    data: Vec<serde_json::Value>,
}

pub struct Store {
    dir: PathBuf,
    records: String,
    files: String,
    /// Une seule installation à la fois.
    busy: Mutex<()>,
    received: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

pub(crate) fn engine_path(dir: &Path) -> PathBuf {
    dir.join(format!("moteur-{}.wasm", &ENGINE_SHA256[..12]))
}

pub(crate) fn model_dir(dir: &Path, from: &str, to: &str) -> PathBuf {
    dir.join(format!("{from}-{to}"))
}

/// `en-fr`, `zh-Hans-en` : deux langues connues.
pub(crate) fn parse_pair(pair: &str) -> Option<(&'static str, &'static str)> {
    let exact = |code: &str| language(code).map(|l| l.code).filter(|found| *found == code);
    pair.match_indices('-').find_map(|(at, _)| Some((exact(&pair[..at])?, exact(&pair[at + 1..])?)))
}

impl Store {
    pub fn new(profile_dir: &Path) -> Self {
        Self::with_source(profile_dir, RECORDS, FILES)
    }

    /// Autre source que Mozilla (essais).
    pub fn with_source(profile_dir: &Path, records: &str, files: &str) -> Self {
        Self {
            dir: profile_dir.join("traduction"),
            records: records.to_owned(),
            files: files.to_owned(),
            busy: Mutex::default(),
            received: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn engine_ready(&self) -> bool {
        engine_path(&self.dir).exists()
    }

    fn model(&self, from: &str, to: &str) -> Option<Model> {
        let text = fs::read(model_dir(&self.dir, from, to).join("modele.json")).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Modèles pour traduire de `from` vers `to`, si tout est installé.
    pub fn ready(&self, from: &str, to: &str) -> Option<Vec<Model>> {
        let route = route(from, to);
        if route.is_empty() || !self.engine_ready() {
            return None;
        }
        route.into_iter().map(|(from, to)| self.model(from, to)).collect()
    }

    /// Octets à télécharger pour traduire de `from` vers `to` (estimation).
    pub fn missing_bytes(&self, from: &str, to: &str) -> u64 {
        let models: u64 =
            route(from, to).into_iter().filter(|(a, b)| self.model(a, b).is_none()).map(|(a, b)| download_bytes(a, b)).sum();
        models + if self.engine_ready() { 0 } else { ENGINE_BYTES }
    }

    /// Octets reçus et attendus de l'installation en cours.
    pub fn progress(&self) -> (u64, u64) {
        (self.received.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    /// Abandonne l'installation en cours.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn installed(&self) -> Vec<Installed> {
        let mut list: Vec<Installed> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let (from, to) = parse_pair(name.to_str()?)?;
                let model = self.model(from, to)?;
                Some(Installed { from: from.into(), to: to.into(), version: model.version, bytes: folder_bytes(&entry.path()) })
            })
            .collect();
        list.sort_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
        list
    }

    pub fn remove(&self, from: &str, to: &str) -> io::Result<()> {
        let _guard = self.lock();
        fs::remove_dir_all(model_dir(&self.dir, from, to))
    }

    /// Retire tous les modèles et le moteur.
    pub fn remove_all(&self) -> io::Result<()> {
        let _guard = self.lock();
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Télécharge ce qui manque pour traduire de `from` vers `to` (bloquant).
    pub fn install(&self, from: &str, to: &str) -> Result<(), String> {
        let _guard = self.lock();
        self.cancelled.store(false, Ordering::Relaxed);
        self.received.store(0, Ordering::Relaxed);
        self.total.store(self.missing_bytes(from, to), Ordering::Relaxed);
        let result = self.install_missing(from, to);
        self.total.store(0, Ordering::Relaxed);
        result
    }

    fn install_missing(&self, from: &str, to: &str) -> Result<(), String> {
        let wanted: Vec<_> = route(from, to).into_iter().filter(|(a, b)| self.model(a, b).is_none()).collect();
        fs::create_dir_all(&self.dir).map_err(|e| format!("dossier des modèles : {e}"))?;
        let mut downloads = Vec::new();
        if !wanted.is_empty() {
            let records = self.records()?;
            for (from, to) in wanted {
                let files = select(&records, from, to);
                if files.is_empty() {
                    return Err(format!("aucun modèle de traduction {from} → {to}"));
                }
                downloads.push((from, to, files));
            }
        }
        // Tailles exactes, maintenant connues.
        let engine = if self.engine_ready() { 0 } else { ENGINE_BYTES };
        let exact = downloads.iter().flat_map(|(_, _, files)| files).map(|file| file.attachment.size).sum::<u64>() + engine;
        self.total.store(exact, Ordering::Relaxed);
        if engine > 0 {
            let bytes = self.fetch(ENGINE_FILE, ENGINE_SHA256, ENGINE_BYTES)?;
            write_atomically(&engine_path(&self.dir), &bytes).map_err(|e| format!("moteur de traduction : {e}"))?;
        }
        for (from, to, files) in downloads {
            self.install_model(from, to, &files)?;
        }
        Ok(())
    }

    fn install_model(&self, from: &str, to: &str, files: &[Record]) -> Result<(), String> {
        // Tout est écrit à côté, puis renommé : un modèle est entier ou absent.
        let staging = self.dir.join(format!("{from}-{to}.nouveau"));
        let _ = fs::remove_dir_all(&staging);
        let result = (|| {
            fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            for file in files {
                let packed = self.fetch(&file.attachment.location, &file.attachment.hash, file.attachment.size)?;
                let bytes = unpack(&packed).map_err(|e| format!("modèle illisible : {e}"))?;
                if hex(&Sha256::digest(&bytes)) != file.decompressed_hash.to_ascii_lowercase() {
                    return Err("empreinte inattendue, fichier refusé".to_owned());
                }
                fs::write(staging.join(&file.file_type), bytes).map_err(|e| e.to_string())?;
            }
            let network = files.iter().find(|file| file.file_type == "model");
            let model = Model {
                de: from.to_owned(),
                vers: to.to_owned(),
                version: files.first().map(|file| file.version.clone()).unwrap_or_default(),
                // Comme Firefox : d'après le nom du réseau.
                precision: if network.is_some_and(|file| file.name.contains("intgemm8")) { "int8shiftAll" } else { "int8shiftAlphaAll" }.to_owned(),
                fichiers: files.iter().map(|file| file.file_type.clone()).collect(),
            };
            let text = serde_json::to_vec_pretty(&model).map_err(|e| e.to_string())?;
            fs::write(staging.join("modele.json"), text).map_err(|e| e.to_string())?;
            let place = model_dir(&self.dir, from, to);
            let _ = fs::remove_dir_all(&place);
            fs::rename(&staging, &place).map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result.map_err(|e| format!("modèle {from} → {to} : {e}"))
    }

    fn records(&self) -> Result<Vec<Record>, String> {
        let list: Records = agent()
            .get(&self.records)
            .call()
            .and_then(|mut response| response.body_mut().read_json())
            .map_err(|e| format!("liste des modèles : {e}"))?;
        Ok(list.data.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect())
    }

    /// Télécharge en mémoire un fichier de Mozilla à l'empreinte connue.
    fn fetch(&self, location: &str, sha256: &str, size: u64) -> Result<Vec<u8>, String> {
        if size > MAX_BYTES {
            return Err("fichier trop gros".into());
        }
        let mut response = agent().get(format!("{}{location}", self.files)).call().map_err(|e| e.to_string())?;
        let mut reader = response.body_mut().with_config().limit(size + 1).reader();
        let mut bytes = Vec::with_capacity(size as usize);
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            let count = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..count]);
            self.received.fetch_add(count as u64, Ordering::Relaxed);
        }
        if hex(&Sha256::digest(&bytes)) != sha256.to_ascii_lowercase() {
            return Err("empreinte inattendue, fichier refusé".into());
        }
        Ok(bytes)
    }
}

/// Fin du message d'une installation abandonnée par l'utilisateur.
const CANCELLED: &str = "abandonné";

impl Store {
    /// L'erreur d'[`Store::install`] vient-elle de [`Store::cancel`] ?
    pub fn was_cancelled(error: &str) -> bool {
        error.ends_with(CANCELLED)
    }
}

/// Fichiers du modèle le plus récent de `from` vers `to` que ce navigateur
/// peut prendre : ni version d'essai, ni réservée à d'autres (Android,
/// versions de développement de Firefox).
fn select(records: &[Record], from: &str, to: &str) -> Vec<Record> {
    let allowed = |filter: &Option<String>| match filter.as_deref().map(str::trim) {
        None | Some("") => true,
        Some(filter) => filter.contains("env.appinfo.OS != 'Android'"),
    };
    let candidates: Vec<(&Record, (u32, u32))> = records
        .iter()
        .filter(|r| r.source_language == from && r.target_language == to && allowed(&r.filter) && KINDS.contains(&r.file_type.as_str()))
        .filter_map(|r| Some((r, version(&r.version)?)))
        .filter(|(_, (major, _))| *major <= MAX_MAJOR)
        .collect();
    let mut versions: Vec<(u32, u32)> = candidates.iter().map(|(_, version)| *version).collect();
    versions.sort_unstable();
    versions.dedup();
    // La plus récente qui soit complète : la liste peut être en cours de publication.
    versions.into_iter().rev().find_map(|wanted| {
        let mut files: Vec<Record> = Vec::new();
        for (record, _) in candidates.iter().filter(|(_, version)| *version == wanted) {
            if !files.iter().any(|file| file.file_type == record.file_type) {
                files.push((*record).clone());
            }
        }
        let has = |kind: &str| files.iter().any(|file| file.file_type == kind);
        (has("model") && has("lex") && (has("vocab") || (has("srcvocab") && has("trgvocab")))).then_some(files)
    }).unwrap_or_default()
}

/// « 3.1 » ; `None` pour une version d'essai (« 3.0a1 »).
fn version(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.').unwrap_or((text, "0"));
    Some((major.parse().ok()?, minor.parse().ok()?))
}

fn unpack(packed: &[u8]) -> io::Result<Vec<u8>> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(packed).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    decoder.take(MAX_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    File::create(&tmp)?.write_all(bytes)?;
    fs::rename(&tmp, path)
}

fn folder_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| entry.metadata().ok()).map(|meta| meta.len()).sum()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .user_agent("TitanFox")
        .build()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: &str, kind: &str, filter: &str) -> Record {
        serde_json::from_value(serde_json::json!({
            "name": format!("{kind}.enfr.intgemm.alphas.bin"), "version": version, "fileType": kind, "sourceLanguage": "en",
            "targetLanguage": "fr", "decompressedHash": "00", "filter_expression": filter, "autre": 1,
            "attachment": { "hash": "00", "size": 3, "location": "x", "filename": "y" },
        }))
        .unwrap()
    }

    fn model(version: &str, filter: &str) -> Vec<Record> {
        ["lex", "model", "vocab"].map(|kind| record(version, kind, filter)).to_vec()
    }

    #[test]
    fn the_newest_complete_model_for_everyone_is_chosen() {
        let chosen = |lists: &[Vec<Record>]| select(&lists.concat(), "en", "fr").first().map(|file| file.version.clone());
        assert_eq!(chosen(&[model("3.0", ""), model("3.10", ""), model("3.9", "")]).as_deref(), Some("3.10"));
        assert_eq!(chosen(&[model("3.0", ""), model("3.1a1", ""), model("4.0", "")]).as_deref(), Some("3.0"));
        assert_eq!(
            chosen(&[model("3.0", "env.appinfo.OS != 'Android'"), model("3.1", "env.appinfo.OS == 'Android'"), model("3.2", "env.channel == 'nightly'")])
                .as_deref(),
            Some("3.0")
        );
        // Publication en cours : le vocabulaire manque encore.
        assert_eq!(chosen(&[model("3.0", ""), vec![record("3.1", "model", ""), record("3.1", "lex", "")]]).as_deref(), Some("3.0"));
        assert_eq!(chosen(&[]), None);
    }

    #[test]
    fn pairs_are_exact() {
        assert_eq!(parse_pair("en-fr"), Some(("en", "fr")));
        assert_eq!(parse_pair("zh-Hans-en"), Some(("zh-Hans", "en")));
        assert_eq!(parse_pair("en-zh-Hant"), Some(("en", "zh-Hant")));
        assert_eq!(parse_pair("en-fr.nouveau"), None);
        assert_eq!(parse_pair("en-US"), None);
        assert_eq!(parse_pair(".."), None);
    }

    #[test]
    fn models_are_listed_and_removed() {
        let profile = std::env::temp_dir().join(format!("tf-traduction-{}", std::process::id()));
        let store = Store::new(&profile);
        assert!(store.installed().is_empty() && store.ready("en", "fr").is_none());
        let before = store.missing_bytes("de", "fr");
        let dir = model_dir(store.dir(), "en", "fr");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("model"), [0; 10]).unwrap();
        // Sans sa fiche, un modèle n'existe pas.
        assert!(store.installed().is_empty());
        let model = Model { de: "en".into(), vers: "fr".into(), version: "3.0".into(), precision: String::new(), fichiers: vec!["model".into()] };
        fs::write(dir.join("modele.json"), serde_json::to_vec(&model).unwrap()).unwrap();
        assert_eq!(store.installed().len(), 1);
        assert_eq!(before - store.missing_bytes("de", "fr"), download_bytes("en", "fr"));
        assert!(store.ready("en", "fr").is_none(), "il manque le moteur");
        fs::write(engine_path(store.dir()), b"x").unwrap();
        assert_eq!(store.ready("en", "fr"), Some(vec![model]));
        store.remove("en", "fr").unwrap();
        assert!(store.installed().is_empty());
        store.remove_all().unwrap();
        store.remove_all().unwrap();
        let _ = fs::remove_dir_all(profile);
    }
}
