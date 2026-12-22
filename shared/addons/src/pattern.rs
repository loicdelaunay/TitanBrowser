//! Adresses visées par un addon : `https://*.exemple.fr/chemin/*`, comme les
//! extensions de Chrome. Le script des pages (`assets/runtime.js`, fonction
//! `matches`) applique exactement les mêmes règles.

use anyhow::{Result, bail};

/// `*://` vaut http et https ; `*.` devant le domaine comprend le domaine
/// lui-même ; le chemin accepte `*` n'importe où ; `<all_urls>` : tout le web.
pub fn matches(pattern: &str, url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    if pattern == "<all_urls>" {
        return true;
    }
    let Some((wanted, pattern)) = pattern.split_once("://") else { return false };
    if wanted != "*" && wanted != scheme {
        return false;
    }
    let (host_pattern, path_pattern) = split(pattern);
    let (host, path) = split(rest.split('#').next().unwrap_or(rest));
    // Les ports et les identifiants ne comptent pas.
    let host = host.rsplit('@').next().unwrap_or(host).split(':').next().unwrap_or(host).to_ascii_lowercase();
    let host_ok = match host_pattern.strip_prefix("*.") {
        _ if host_pattern == "*" => true,
        Some(base) => host == base || host.strip_suffix(base).is_some_and(|rest| rest.ends_with('.')),
        None => host == host_pattern,
    };
    host_ok && glob(path_pattern, path)
}

fn split(text: &str) -> (&str, &str) {
    text.find(['/', '?']).map_or((text, "/"), |at| text.split_at(at))
}

fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

/// Domaine visé, sans `*.` ; `None` s'il n'y en a pas un seul.
pub fn host_of(pattern: &str) -> Option<String> {
    let (host, _) = split(pattern.split_once("://")?.1);
    let host = host.strip_prefix("*.").unwrap_or(host);
    (host != "*").then(|| host.to_owned())
}

pub fn check(pattern: &str) -> Result<()> {
    if pattern == "<all_urls>" {
        return Ok(());
    }
    let valid = pattern.split_once("://").is_some_and(|(scheme, rest)| {
        let (host, path) = split(rest);
        let name = host.strip_prefix("*.").unwrap_or(host);
        matches!(scheme, "*" | "http" | "https")
            && (host == "*" || (!name.is_empty() && !name.contains(['*', ':', '@']) && name == name.to_ascii_lowercase()))
            && path.starts_with('/')
            && rest.contains('/')
    });
    if !valid {
        bail!("adresse {pattern:?} : la forme attendue est « https://*.exemple.fr/* »");
    }
    Ok(())
}

/// Cas communs aux deux versions (Rust ici, JavaScript dans `tests/runtime.mjs`).
#[cfg(test)]
pub(crate) const CASES: &str = include_str!("../tests/patterns.json");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_follow_the_shared_cases() {
        let cases: Vec<(String, String, bool)> = serde_json::from_str(CASES).unwrap();
        assert!(cases.len() > 15);
        for (pattern, url, expected) in cases {
            check(&pattern).unwrap();
            assert_eq!(matches(&pattern, &url), expected, "{pattern} — {url}");
        }
    }

    #[test]
    fn malformed_patterns_are_refused() {
        for text in ["exemple.fr", "https://exemple.fr", "ftp://a.fr/*", "https://a*.fr/*", "https://a.fr:81/*", "https:///x", "https://A.fr/*"] {
            assert!(check(text).is_err(), "{text}");
        }
    }
}
