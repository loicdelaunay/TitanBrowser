//! Liens vers d'autres applications (`claude://`, `zoommtg:`, `mailto:`…).
//!
//! WebKit ne les ouvre pas lui-même : c'est au navigateur de les remettre au
//! système, après l'accord de l'utilisateur (autorisation « app:<schéma> » du
//! site). WebView2, lui, pose sa propre question.

/// Ce que les pages chargent elles-mêmes, et les schémas qu'aucune page n'a à
/// lancer (liste de Chrome).
const NOT_APPS: &[&str] = &[
    "http", "https", "about", "data", "blob", "file", "javascript", "ws", "wss", "magnet", "titanfox", "view-source",
    "webkit-extension", "safari-web-extension", "chrome-extension", "moz-extension",
    "afp", "disk", "disks", "hcp", "mk", "ms-help", "nntp", "res", "shell", "smb", "vbscript", "vnd.ms.radio",
];

const KIND: &str = "app:";

/// Schéma d'une adresse qu'une autre application doit ouvrir.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn app_scheme(url: &str) -> Option<String> {
    let scheme = url.trim_start().split_once(':')?.0.to_ascii_lowercase();
    let valid = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && !NOT_APPS.contains(&scheme.as_str())).then_some(scheme)
}

/// Autorisation demandée pour ce schéma.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn permission_kind(scheme: &str) -> String {
    format!("{KIND}{scheme}")
}

/// Schéma d'une autorisation « app:<schéma> ».
pub fn scheme_of(kind: &str) -> Option<&str> {
    kind.strip_prefix(KIND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_links_for_other_applications_are_handed_over() {
        assert_eq!(app_scheme("claude://login/google-auth?code=1").as_deref(), Some("claude"));
        assert_eq!(app_scheme("ZoomMtg://zoom.us/join").as_deref(), Some("zoommtg"));
        assert_eq!(app_scheme("mailto:moi@exemple.fr").as_deref(), Some("mailto"));
        assert_eq!(app_scheme("com.exemple.app:/retour").as_deref(), Some("com.exemple.app"));
        for url in ["https://claude.ai", "about:blank", "data:text/html,a", "javascript:alert(1)", "file:///etc/passwd", "smb://nas", "webkit-extension://a/b", "/chemin", "1a:b", "a b:c", ""] {
            assert_eq!(app_scheme(url), None, "{url}");
        }
        assert_eq!(scheme_of(&permission_kind("claude")), Some("claude"));
        assert_eq!(scheme_of("camera"), None);
    }
}
