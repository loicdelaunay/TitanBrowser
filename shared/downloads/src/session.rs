//! Session d'un site (ses cookies), prêtée à yt-dlp avec l'accord de
//! l'utilisateur : la vidéo est alors demandée au nom de son compte.
//!
//! Elle ne vit qu'en mémoire, le temps du téléchargement, et dans un fichier
//! réservé à l'utilisateur pendant que yt-dlp tourne. Elle n'est ni
//! enregistrée avec les téléchargements, ni journalisée, et ce que yt-dlp
//! écrit dans le fichier n'est jamais relu.

use std::fmt;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zeroize::{Zeroize, Zeroizing};

/// Un cookie du navigateur.
#[derive(Clone, Default)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// `.exemple.fr` : aussi pour les sous-domaines.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Secondes Unix ; `None` : jusqu'à la fermeture du navigateur.
    pub expires: Option<i64>,
}

impl Drop for Cookie {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

/// Cookies d'un site, prêts pour yt-dlp.
#[derive(Clone)]
pub struct Session {
    /// Au format Netscape (`cookies.txt`).
    text: Zeroizing<String>,
    signed_in: bool,
    /// Distingue deux comptes sans garder de quoi les reconnaître.
    account: u64,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session(…)")
    }
}

/// Cookies qui signent les demandes d'un compte YouTube (un seul suffit).
const YOUTUBE_ACCOUNT: [&str; 3] = ["SAPISID", "__Secure-1PAPISID", "__Secure-3PAPISID"];

impl Session {
    /// Session YouTube : seuls les cookies de youtube.com sont gardés, yt-dlp
    /// n'a pas besoin de ceux des autres sites de Google.
    pub fn youtube(cookies: &[Cookie]) -> Self {
        let mut text = Zeroizing::new(String::from("# Netscape HTTP Cookie File\n"));
        let mut hasher = DefaultHasher::new();
        let (mut login, mut account) = (false, false);
        for cookie in cookies {
            let host = cookie.domain.trim_start_matches('.').to_ascii_lowercase();
            if host != "youtube.com" && !host.ends_with(".youtube.com") {
                continue;
            }
            let Some(line) = line(cookie) else { continue };
            text.push_str(&line);
            // Comme yt-dlp : connecté si LOGIN_INFO est là, avec une signature.
            login |= cookie.name == "LOGIN_INFO";
            if YOUTUBE_ACCOUNT.contains(&cookie.name.as_str()) {
                account = true;
                cookie.value.hash(&mut hasher);
            }
        }
        Self { text, signed_in: login && account, account: hasher.finish() }
    }

    /// Un compte est-il connecté ?
    pub fn signed_in(&self) -> bool {
        self.signed_in
    }

    pub(crate) fn account(&self) -> u64 {
        self.account
    }

    /// Écrit la session dans un fichier, effacé avec la valeur renvoyée.
    pub(crate) fn write(&self, state_dir: &Path) -> Result<PrivateFile, String> {
        PrivateFile::new(&folder(state_dir), "session", self.text.as_bytes()).map_err(|e| format!("fichier de session : {e}"))
    }
}

/// Ligne du format Netscape ; `None` : cookie qui la rendrait illisible.
fn line(cookie: &Cookie) -> Option<Zeroizing<String>> {
    let path = if cookie.path.is_empty() { "/" } else { &cookie.path };
    let fields = [&cookie.name, &cookie.value, &cookie.domain, path];
    if cookie.name.is_empty() || cookie.domain.is_empty() || fields.iter().any(|field| field.contains(['\t', '\r', '\n', '\0'])) {
        return None;
    }
    let flag = |on: bool| if on { "TRUE" } else { "FALSE" };
    Some(Zeroizing::new(format!(
        "{}{}\t{}\t{path}\t{}\t{}\t{}\t{}\n",
        if cookie.http_only { "#HttpOnly_" } else { "" },
        cookie.domain,
        flag(cookie.domain.starts_with('.')),
        flag(cookie.secure),
        // 0 : cookie de session.
        cookie.expires.unwrap_or(0).max(0),
        cookie.name,
        cookie.value,
    )))
}

/// Dossier des fichiers confidentiels de passage.
fn folder(state_dir: &Path) -> PathBuf {
    state_dir.join("sessions")
}

/// Au démarrage : retire ce qu'un arrêt brutal aurait laissé.
pub(crate) fn clean(state_dir: &Path) {
    let folder = folder(state_dir);
    if folder.exists()
        && let Err(error) = fs::remove_dir_all(&folder)
    {
        log::warn!("fichiers de session à effacer : {error}");
    }
}

/// Fichier que seul l'utilisateur peut lire, supprimé avec cette valeur.
pub(crate) struct PrivateFile(PathBuf);

impl PrivateFile {
    pub fn new(folder: &Path, name: &str, content: &[u8]) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        fs::create_dir_all(folder)?;
        let path = folder.join(format!("{name}-{}-{}.txt", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        // Reste d'un processus de même numéro : jamais réutilisé, ses droits sont inconnus.
        let _ = fs::remove_file(&path);
        let mut file = create(&path)?;
        // Supprimé même si l'écriture échoue.
        let kept = Self(path);
        file.write_all(content)?;
        Ok(kept)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PrivateFile {
    fn drop(&mut self) {
        // Windows : un antivirus peut tenir le fichier un instant.
        for _ in 0..20 {
            match fs::remove_file(&self.0) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => std::thread::sleep(std::time::Duration::from_millis(50)),
                _ => return,
            }
        }
        // Sinon vidé ; le prochain démarrage le retirera.
        let _ = File::create(&self.0);
        log::warn!("fichier de session pas encore effacé");
    }
}

/// Nouveau fichier, protégé dès sa création.
#[cfg(unix)]
fn create(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Nouveau fichier, protégé dès sa création.
#[cfg(windows)]
fn create(path: &Path) -> io::Result<File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE};

    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    // Aucun droit hérité du dossier ; tous au seul propriétaire (OW).
    let rights = wide("D:P(A;;FA;;;OW)".as_ref());
    let name = wide(path.as_os_str());
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: textes terminés par un zéro, vivants pendant les appels ; le
    // descripteur est libéré après usage et la poignée n'a qu'un propriétaire.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(rights.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let attributes =
            SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
        let handle = CreateFileW(name.as_ptr(), FILE_GENERIC_WRITE, 0, &attributes, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut());
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        if handle == INVALID_HANDLE_VALUE { Err(error) } else { Ok(File::from_raw_handle(handle)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, value: &str, domain: &str) -> Cookie {
        Cookie { name: name.into(), value: value.into(), domain: domain.into(), path: "/".into(), secure: true, http_only: false, expires: Some(1_900_000_000) }
    }

    #[test]
    fn netscape_format() {
        let mut login = cookie("LOGIN_INFO", "a=b:c", ".youtube.com");
        login.http_only = true;
        let mut volatile = cookie("YSC", "x", "www.youtube.com");
        (volatile.expires, volatile.secure, volatile.path) = (None, false, String::new());
        let session = Session::youtube(&[
            login,
            volatile,
            cookie("SAPISID", "secret", ".youtube.com"),
            // Autres sites, et valeurs qui ajouteraient une ligne : écartés.
            cookie("SID", "google", ".google.com"),
            cookie("X", "piège", ".notyoutube.com"),
            cookie("Y", "a\n.google.com\tTRUE", ".youtube.com"),
            cookie("", "sans nom", ".youtube.com"),
        ]);
        assert_eq!(
            session.text.as_str(),
            "# Netscape HTTP Cookie File\n\
             #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\tLOGIN_INFO\ta=b:c\n\
             www.youtube.com\tFALSE\t/\tFALSE\t0\tYSC\tx\n\
             .youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsecret\n"
        );
        assert!(session.signed_in());
        assert!(!format!("{session:?}").contains("secret"));
    }

    #[test]
    fn a_visitor_is_not_signed_in() {
        assert!(!Session::youtube(&[]).signed_in());
        assert!(!Session::youtube(&[cookie("VISITOR_INFO1_LIVE", "v", ".youtube.com")]).signed_in());
        // Déconnecté : YouTube retire LOGIN_INFO mais laisse parfois le reste.
        assert!(!Session::youtube(&[cookie("__Secure-3PAPISID", "v", ".youtube.com")]).signed_in());
        let of = |value: &str| Session::youtube(&[cookie("SAPISID", value, ".youtube.com")]).account();
        assert_ne!(of("un"), of("deux"));
    }

    #[test]
    fn the_file_is_private_and_removed() {
        let dir = std::env::temp_dir().join(format!("tf-session-{}", std::process::id()));
        let session = Session::youtube(&[cookie("SAPISID", "secret", ".youtube.com")]);
        let file = session.write(&dir).unwrap();
        let path = file.path().to_owned();
        assert!(fs::read_to_string(&path).unwrap().contains("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Windows : le propriétaire seul, sans droit hérité.
        #[cfg(windows)]
        {
            let shown = std::process::Command::new("icacls").arg(&path).output().unwrap();
            let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
            assert_eq!(shown.matches(":(").count(), 1, "{shown}");
            assert!(!shown.contains("(I)"), "{shown}");
        }
        // yt-dlp le réécrit en place.
        fs::write(&path, "autre").unwrap();
        drop(file);
        assert!(!path.exists());

        // Arrêt brutal : retiré au démarrage suivant.
        std::mem::forget(session.write(&dir).unwrap());
        assert_eq!(fs::read_dir(folder(&dir)).unwrap().count(), 1);
        clean(&dir);
        assert!(!folder(&dir).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
