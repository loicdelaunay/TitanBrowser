//! Profils : plusieurs TitanFox séparés sur le même ordinateur (travail,
//! personnel), chacun avec ses onglets, favoris, mots de passe, connexions et
//! réglages.
//!
//! Un profil est un dossier de données, et chaque profil ouvert est un
//! TitanFox de plus : rien n'est partagé, sauf l'application elle-même et ses
//! mises à jour. Le profil principal garde l'emplacement d'origine ; les
//! autres sont dans son dossier `profiles/`, et leur liste dans
//! `profiles.json`. L'option `--profile=<id>` choisit le profil d'un lancement.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::instance;
use crate::profile::Profile;

/// Identifiant du profil principal.
pub const MAIN: &str = "main";
const OPTION: &str = "--profile=";
/// Couleurs proposées, dans l'ordre d'attribution.
pub const COLORS: &[u32] = &[0x6750A4, 0x0061A4, 0x006A60, 0x9C4146, 0x8B5000, 0x426916, 0x984061, 0x4F616E];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Entry {
    /// 32 chiffres hexadécimaux tirés au hasard, ou [`MAIN`].
    pub id: String,
    pub name: String,
    pub color: u32,
}

impl Entry {
    pub fn is_main(&self) -> bool {
        self.id == MAIN
    }

    /// Première lettre du nom, pour la pastille.
    pub fn initial(&self) -> String {
        self.name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
    }
}

/// Profil de ce processus.
struct Current {
    /// Profil principal, même si un autre est ouvert.
    base: Profile,
    id: String,
}

static CURRENT: OnceLock<Current> = OnceLock::new();

fn current() -> &'static Current {
    CURRENT.get_or_init(|| Current { base: Profile::detect(), id: MAIN.to_owned() })
}

pub fn current_id() -> &'static str {
    &current().id
}

pub fn is_main() -> bool {
    current_id() == MAIN
}

/// Dossier du profil principal : liste des profils, mises à jour préparées.
pub fn base_dir() -> &'static Path {
    &current().base.data_dir
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn directory(base: &Path, id: &str) -> PathBuf {
    if id == MAIN { base.to_path_buf() } else { base.join("profiles").join(id) }
}

fn list_file(base: &Path) -> PathBuf {
    base.join("profiles.json")
}

/// Tous les profils, le principal en tête.
pub fn all() -> Vec<Entry> {
    read(base_dir())
}

fn read(base: &Path) -> Vec<Entry> {
    let saved = fs::read(list_file(base)).ok().and_then(|json| serde_json::from_slice::<Vec<Entry>>(&json).ok());
    let mut list: Vec<Entry> = saved.unwrap_or_default().into_iter().filter(|entry| entry.is_main() || valid_id(&entry.id)).collect();
    if !list.iter().any(Entry::is_main) {
        list.insert(0, Entry { id: MAIN.into(), name: "Principal".into(), color: COLORS[0] });
    }
    list.sort_by_key(|entry| !entry.is_main());
    list
}

fn write(base: &Path, list: &[Entry]) -> io::Result<()> {
    // Par un fichier voisin : un autre profil peut lire au même moment.
    let next = base.join("profiles.json.tmp");
    fs::write(&next, serde_json::to_vec_pretty(list)?)?;
    fs::rename(next, list_file(base))
}

/// Profil de ce lancement, d'après la ligne de commande. Sans option et avec
/// des adresses (lien d'une autre application), un profil déjà ouvert les
/// prend si le principal ne l'est pas.
pub fn choose(args: &[String]) -> Profile {
    let base = Profile::detect();
    let asked = args.iter().find_map(|arg| arg.strip_prefix(OPTION)).map(str::to_owned);
    let links = args.iter().any(|arg| !arg.starts_with("--"));
    let known = read(&base.data_dir);
    let id = pick(&known, asked.as_deref(), links, |id| instance::is_running(&directory(&base.data_dir, id)));
    let current = CURRENT.get_or_init(|| Current { base, id });
    if current.id == MAIN {
        return current.base.clone();
    }
    Profile { portable: current.base.portable, ..Profile::in_dir(&directory(&current.base.data_dir, &current.id)) }
}

fn pick(known: &[Entry], asked: Option<&str>, links: bool, running: impl Fn(&str) -> bool) -> String {
    if let Some(id) = asked {
        // Profil effacé depuis (vieux raccourci) : le principal.
        return known.iter().find(|entry| entry.id == id).map_or(MAIN, |entry| &entry.id).to_owned();
    }
    if links
        && known.len() > 1
        && !running(MAIN)
        && let Some(entry) = known.iter().skip(1).find(|entry| running(&entry.id))
    {
        return entry.id.clone();
    }
    MAIN.to_owned()
}

/// Option à ajouter pour relancer TitanFox dans ce profil (raccourcis, mises à jour).
pub fn argument() -> Option<String> {
    (!is_main()).then(|| format!("{OPTION}{}", current_id()))
}

/// Suffixe des identités données au système (barre des tâches, démarrage).
pub fn suffix() -> String {
    if is_main() { String::new() } else { format!(".{}", current_id()) }
}

/// Ouvre un profil, ou ramène sa fenêtre s'il l'est déjà.
pub fn open(id: &str) -> io::Result<()> {
    let mut args: Vec<OsString> = vec!["--focus".into()];
    args.push(format!("{OPTION}{id}").into());
    Command::new(std::env::current_exe()?).args(args).spawn().map(drop)
}

/// Autres profils ouverts en ce moment.
pub fn others_running() -> Vec<Entry> {
    all().into_iter().filter(|entry| entry.id != current_id() && instance::is_running(&directory(base_dir(), &entry.id))).collect()
}

pub fn create(name: &str) -> io::Result<Entry> {
    create_in(base_dir(), name)
}

fn create_in(base: &Path, name: &str) -> io::Result<Entry> {
    let mut list = read(base);
    let color = COLORS.iter().copied().find(|color| list.iter().all(|entry| entry.color != *color)).unwrap_or(COLORS[list.len() % COLORS.len()]);
    let entry = Entry { id: crate::engine::random_token(), name: clean(name), color };
    let dir = directory(base, &entry.id);
    fs::create_dir_all(&dir)?;
    // Le serveur pour assistants a un port par profil ouvert.
    let port = 47800 + list.len() as u16;
    fs::write(dir.join("settings.json"), format!("{{\n  \"mcp_port\": {port}\n}}\n"))?;
    list.push(entry.clone());
    write(base, &list)?;
    Ok(entry)
}

fn clean(name: &str) -> String {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
    if name.is_empty() { "Nouveau profil".into() } else { name }
}

/// Change le nom ou la couleur d'un profil.
pub fn change(id: &str, name: Option<&str>, color: Option<u32>) -> io::Result<()> {
    let mut list = all();
    if let Some(entry) = list.iter_mut().find(|entry| entry.id == id) {
        if let Some(name) = name {
            entry.name = clean(name);
        }
        entry.color = color.unwrap_or(entry.color);
    }
    write(base_dir(), &list)
}

/// Efface un profil et toutes ses données. Refusé pour le principal, celui-ci
/// et un profil ouvert.
pub fn remove(id: &str) -> io::Result<()> {
    if id == current_id() {
        return Err(io::Error::other("ce profil est celui que vous utilisez"));
    }
    if instance::is_running(&directory(base_dir(), id)) {
        return Err(io::Error::other("ce profil est ouvert : fermez-le d'abord"));
    }
    remove_in(base_dir(), id)
}

fn remove_in(base: &Path, id: &str) -> io::Result<()> {
    // Jamais un chemin venu d'ailleurs : `id` est vérifié avant d'effacer.
    if !valid_id(id) {
        return Err(io::Error::other("le profil principal ne s'efface pas"));
    }
    let dir = directory(base, id);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    let list: Vec<Entry> = read(base).into_iter().filter(|entry| entry.id != id).collect();
    write(base, &list)
}

/// Identifiant du stockage de WebKit de ce profil ; `None` : celui de
/// l'application (profil principal).
#[cfg(any(target_os = "macos", test))]
pub fn store_identifier(id: &str) -> Option<[u8; 16]> {
    if !valid_id(id) {
        return None;
    }
    let mut out = [0; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&id[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_created_and_removed_with_their_data() {
        let base = std::env::temp_dir().join(format!("titanfox-profils-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        assert_eq!(read(&base).len(), 1, "le profil principal existe toujours");
        let work = create_in(&base, "  Travail\n ").unwrap();
        let home = create_in(&base, "").unwrap();
        assert_eq!((work.name.as_str(), home.name.as_str()), ("Travail", "Nouveau profil"));
        assert!(work.color != home.color && work.id != home.id && valid_id(&work.id));
        assert_eq!(work.initial(), "T");
        let names: Vec<_> = read(&base).into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["Principal", "Travail", "Nouveau profil"]);
        // Ses réglages se lisent, avec un port d'assistant à lui.
        let settings = crate::settings::SettingsFile::load(&directory(&base, &work.id)).settings;
        assert_eq!(settings.mcp_port, 47801);
        remove_in(&base, &work.id).unwrap();
        assert!(!directory(&base, &work.id).exists() && directory(&base, &home.id).exists());
        for bad in [MAIN, "..", "", "../../autre"] {
            assert!(remove_in(&base, bad).is_err(), "{bad}");
        }
        assert!(base.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_right_profile_opens() {
        let entry = |id: &str| Entry { id: id.into(), name: id.into(), color: 0 };
        let known = [entry(MAIN), entry("a"), entry("b")];
        let running = |open: &'static [&'static str]| move |id: &str| open.contains(&id);
        assert_eq!(pick(&known, Some("b"), false, running(&[])), "b");
        assert_eq!(pick(&known, Some("effacé"), false, running(&["a"])), MAIN);
        assert_eq!(pick(&known, None, false, running(&["a"])), MAIN, "lancé à la main : le principal");
        assert_eq!(pick(&known, None, true, running(&["b"])), "b", "lien : le profil ouvert");
        assert_eq!(pick(&known, None, true, running(&[MAIN, "b"])), MAIN);
        assert_eq!(pick(&known, None, true, running(&[])), MAIN);
    }

    #[test]
    fn webkit_stores_follow_the_identifier() {
        assert_eq!(store_identifier("000102030405060708090a0b0c0d0eff").unwrap()[15], 0xff);
        assert!(store_identifier(MAIN).is_none());
    }
}
