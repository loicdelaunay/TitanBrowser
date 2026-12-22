//! Import et export des identifiants en CSV, aux formats de Chrome, Edge,
//! Firefox et Bitwarden. Ces fichiers contiennent les mots de passe en clair :
//! l'interface le dit avant l'export, et invite à les supprimer.

use anyhow::{Result, bail};
use titanfox_pages::passwords::{clean_username, valid_password};
use zeroize::Zeroizing;

use super::{Login, Secret, site};

/// Taille maximale d'un fichier importé.
pub const MAX_FILE: u64 = 20 * 1024 * 1024;

type Cell = Zeroizing<String>;

/// Identifiant lu dans un fichier : site, nom, mot de passe, note.
pub type Entry = (String, String, Secret, Option<Secret>);

#[derive(Debug, Default)]
pub struct Import {
    pub entries: Vec<Entry>,
    /// Lignes sans mot de passe, sans site web (applications Android…) ou
    /// illisibles.
    pub skipped: usize,
}

/// Lignes d'un CSV (RFC 4180) : guillemets doublés, champs sur plusieurs lignes.
fn rows(text: &str, separator: char) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut cell = Cell::default();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                },
                '"' => quoted = false,
                c => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if cell.is_empty() => quoted = true,
            '\r' if chars.peek() == Some(&'\n') => {},
            '\n' | '\r' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            },
            c if c == separator => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
    rows
}

/// Lit un fichier exporté par un autre navigateur ou gestionnaire.
pub fn import(text: &str) -> Result<Import> {
    let text = text.trim_start_matches('\u{feff}');
    let header = text.lines().next().unwrap_or_default();
    // Un tableur français réenregistre avec des points-virgules.
    let separator = if header.contains(';') && !header.contains(',') { ';' } else { ',' };
    let mut rows = rows(text, separator).into_iter();
    let names: Vec<String> = rows.next().unwrap_or_default().iter().map(|cell| cell.trim().to_lowercase()).collect();
    let column = |known: &[&str]| known.iter().find_map(|name| names.iter().position(|n| n == name));
    let (Some(url), Some(username), Some(password)) = (
        column(&["url", "login_uri", "website", "login_url", "site"]),
        column(&["username", "login_username", "login", "user"]),
        column(&["password", "login_password"]),
    ) else {
        bail!("ce fichier n'a pas les colonnes attendues (url, username, password) : exportez-le au format CSV depuis Chrome, Edge, Firefox ou Bitwarden");
    };
    let note = column(&["note", "notes"]);
    // Bitwarden exporte aussi ses notes, cartes et identités.
    let kind = names.iter().position(|n| n == "type").filter(|_| names.iter().any(|n| n == "login_password"));

    let mut import = Import::default();
    for row in rows {
        let cell = |index: usize| row.get(index).map_or("", |cell| cell.as_str());
        if kind.is_some_and(|index| cell(index) != "login") {
            continue;
        }
        // Bitwarden sépare plusieurs adresses par des virgules.
        let mut origins: Vec<String> = Vec::new();
        for address in cell(url).split(',') {
            if let Some(origin) = site::origin_from_input(address)
                && !origins.contains(&origin)
            {
                origins.push(origin);
            }
        }
        let secret = Secret::from(cell(password));
        let (Some(name), true, false) = (clean_username(cell(username)), valid_password(&secret), origins.is_empty()) else {
            import.skipped += 1;
            continue;
        };
        let note = note.map(cell).filter(|note| !note.trim().is_empty() && note.len() <= 10_000).map(Secret::from);
        for origin in origins {
            import.entries.push((origin, name.clone(), secret.clone(), note.clone()));
        }
    }
    Ok(import)
}

/// Fichier CSV au format de Chrome, que lisent tous les autres.
pub fn export(logins: &[Login]) -> Zeroizing<String> {
    let size = logins.iter().map(|l| 2 * (l.origin.len() * 2 + l.username.len() + l.password.expose().len() + l.note.expose().len()) + 32).sum::<usize>();
    let mut out = Zeroizing::new(String::with_capacity(size + 64));
    out.push_str("name,url,username,password,note\r\n");
    for login in logins {
        let host = site::host_of(&login.origin);
        for (index, cell) in [&host, &format!("{}/", login.origin), &login.username, login.password.expose(), login.note.expose()].iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push('"');
            for c in cell.chars() {
                if c == '"' {
                    out.push('"');
                }
                out.push(c);
            }
            out.push('"');
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(String, String, String, String)> {
        import(text)
            .unwrap()
            .entries
            .into_iter()
            .map(|(origin, name, password, note)| (origin, name, password.expose().into(), note.map_or(String::new(), |n| n.expose().into())))
            .collect()
    }

    fn entry(origin: &str, name: &str, password: &str, note: &str) -> (String, String, String, String) {
        (origin.into(), name.into(), password.into(), note.into())
    }

    #[test]
    fn chrome_and_edge() {
        let text = "name,url,username,password,note\r\nexemple.fr,https://exemple.fr/connexion,camille,\"a,b\"\"c\",\"deux\nlignes\"\r\n\
                    appli,android://hash@com.exemple/,camille,x,\r\nvide,https://vide.fr/,camille,,\r\n";
        assert_eq!(read(text), [entry("https://exemple.fr", "camille", "a,b\"c", "deux\nlignes")]);
        assert_eq!(import(text).unwrap().skipped, 2);
        // Edge et les anciens Chrome : sans note.
        assert_eq!(read("\u{feff}name,url,username,password\nx,http://a.fr:81/,b,c"), [entry("http://a.fr:81", "b", "c", "")]);
    }

    #[test]
    fn firefox() {
        let text = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
                    \"https://exemple.fr\",\"camille\",\"é;à\",,\"https://exemple.fr\",\"{1}\",\"1\",\"2\",\"3\"\r\n\
                    \"chrome://FirefoxAccounts\",\"x\",\"{jeton}\",\"\",,\"{2}\",\"1\",\"2\",\"3\"\r\n";
        assert_eq!(read(text), [entry("https://exemple.fr", "camille", "é;à", "")]);
        assert_eq!(import(text).unwrap().skipped, 1);
    }

    #[test]
    fn bitwarden() {
        let text = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
                    ,,login,Exemple,ma note,,0,\"https://exemple.fr,https://exemple.com/x,https://exemple.fr/y\",camille,un,\n\
                    ,,note,Secrets,texte,,0,,,,\n,1,login,Nu,,,0,nas.maison.fr,root,deux,\n";
        assert_eq!(
            read(text),
            [
                entry("https://exemple.fr", "camille", "un", "ma note"),
                entry("https://exemple.com", "camille", "un", "ma note"),
                entry("https://nas.maison.fr", "root", "deux", ""),
            ]
        );
        assert_eq!(import(text).unwrap().skipped, 0);
    }

    #[test]
    fn other_files_are_refused_without_quoting_them() {
        for text in ["", "a,b,c\n1,2,3", "url,username\nhttps://a.fr,b", "tres-secret"] {
            let error = import(text).unwrap_err().to_string();
            assert!(!error.contains("tres-secret"));
        }
        assert_eq!(read("url;username;password\nhttps://a.fr;b;c"), [entry("https://a.fr", "b", "c", "")]);
        // Hostile : nom sur plusieurs lignes, guillemet jamais fermé.
        assert_eq!(import("url,username,password\nhttps://a.fr,\"b\nc\",d").unwrap().skipped, 1);
        assert_eq!(import("url,username,password\nhttps://a.fr,\"b,c,d\n").unwrap().entries.len(), 0);
        assert!(!format!("{:?}", import("url,username,password\nhttps://a.fr,b,tres-secret").unwrap()).contains("tres-secret"));
    }

    #[test]
    fn exports_read_back() {
        let login = Login {
            id: "1".into(),
            origin: "https://exemple.fr:8443".into(),
            username: "camille, \"cam\"".into(),
            password: "a\"b,c;d é".into(),
            note: "deux\nlignes".into(),
            created: 0,
            modified: 0,
            used: 0,
        };
        let text = export(&[login]);
        assert!(text.starts_with("name,url,username,password,note\r\n"));
        assert_eq!(read(&text), [entry("https://exemple.fr:8443", "camille, \"cam\"", "a\"b,c;d é", "deux\nlignes")]);
    }
}
