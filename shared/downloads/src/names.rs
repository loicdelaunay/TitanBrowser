//! Noms de fichiers : Content-Disposition, URL, nettoyage, unicité, découpage.

use std::path::{Path, PathBuf};

use crate::state::Segment;

/// Nom utilisé quand aucun nom n'est trouvé.
pub(crate) const DEFAULT_NAME: &str = "telechargement";
/// Extension du fichier partiel.
pub(crate) const PART_EXT: &str = ".tfpart";
/// En dessous de cette taille, un seul segment.
pub(crate) const SEGMENT_THRESHOLD: u64 = 1024 * 1024;
/// Taille minimale d'un segment.
pub(crate) const MIN_SEGMENT: u64 = 256 * 1024;

/// Décode les séquences `%XX` (octets bruts).
pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Extrait le nom de fichier d'un en-tête Content-Disposition.
///
/// `filename*=` (RFC 5987, décodé en pourcent) est prioritaire sur `filename=`.
pub(crate) fn parse_content_disposition(header: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    let mut extended: Option<String> = None;
    for (key, value) in split_params(header) {
        let key = key.trim().to_ascii_lowercase();
        if key == "filename*" {
            // charset'langue'valeur
            let mut parts = value.splitn(3, '\'');
            let charset = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let _lang = parts.next();
            let Some(encoded) = parts.next() else { continue };
            let raw = percent_decode(encoded.trim_matches('"'));
            let decoded = if charset == "iso-8859-1" || charset == "latin1" {
                raw.iter().map(|&b| b as char).collect()
            } else {
                String::from_utf8_lossy(&raw).into_owned()
            };
            if !decoded.trim().is_empty() {
                extended = Some(decoded);
            }
        } else if key == "filename" {
            let v = value.trim();
            let v = if v.starts_with('"') { unquote(v) } else { v.to_string() };
            if !v.trim().is_empty() {
                plain = Some(v);
            }
        }
    }
    extended.or(plain)
}

/// Découpe `type; a=b; c="d;e"` en paires (clé, valeur brute), en respectant les guillemets.
fn split_params(header: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for c in header.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' if in_quotes => {
                current.push(c);
                escaped = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                current.push(c);
            }
            ';' if !in_quotes => parts.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    parts.push(current);
    parts
        .into_iter()
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

/// Retire les guillemets et les échappements `\x`.
fn unquote(v: &str) -> String {
    let inner = v.strip_prefix('"').unwrap_or(v);
    let inner = inner.strip_suffix('"').unwrap_or(inner);
    let mut out = String::new();
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else {
            out.push(c);
        }
    }
    out
}

/// Dernier segment non vide du chemin de l'URL, décodé.
pub(crate) fn name_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let last = parsed.path_segments()?.rfind(|s| !s.is_empty())?;
    let decoded = String::from_utf8_lossy(&percent_decode(last)).into_owned();
    if decoded.trim().is_empty() { None } else { Some(decoded) }
}

/// Rend un nom valide sous Windows (caractères interdits, noms réservés, points finaux).
pub(crate) fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).trim_start_matches(' ').to_string();
    if out.is_empty() {
        return DEFAULT_NAME.to_string();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    // Limite raisonnable (les chemins Windows restent courts).
    if out.chars().count() > 200 {
        let (stem, ext) = split_ext(&out);
        let keep: String = stem.chars().take(200 - ext.chars().count().min(50)).collect();
        out = format!("{keep}{}", ext.chars().take(50).collect::<String>());
    }
    out
}

/// Sépare « nom » et « .ext » (l'extension inclut le point ; vide s'il n'y en a pas).
pub(crate) fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Chemin du fichier partiel associé à un chemin final.
pub(crate) fn part_path(final_path: &Path) -> PathBuf {
    let mut s = final_path.as_os_str().to_owned();
    s.push(PART_EXT);
    PathBuf::from(s)
}

/// Clé de comparaison de chemins (insensible à la casse, comme Windows).
pub(crate) fn path_key(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Premier chemin libre parmi « nom.ext », « nom (1).ext », « nom (2).ext »…
///
/// Un chemin est pris s'il existe sur disque, si son `.tfpart` existe, ou si `taken` le dit.
pub(crate) fn unique_path(dir: &Path, name: &str, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let (stem, ext) = split_ext(name);
    for i in 0u32.. {
        let candidate = if i == 0 { name.to_string() } else { format!("{stem} ({i}){ext}") };
        let path = dir.join(candidate);
        if !path.exists() && !part_path(&path).exists() && !taken(&path) {
            return path;
        }
    }
    unreachable!("boucle infinie")
}

/// Découpe `total` octets en au plus `n` segments (1 seul si petit fichier).
pub(crate) fn split_segments(total: u64, n: u8) -> Vec<Segment> {
    if total == 0 {
        return vec![Segment { start: 0, end: 0, received: 0 }];
    }
    let mut count = if total <= SEGMENT_THRESHOLD { 1 } else { u64::from(n.clamp(1, 16)) };
    count = count.min((total / MIN_SEGMENT).max(1));
    let size = total / count;
    (0..count)
        .map(|i| {
            let start = i * size;
            let end = if i + 1 == count { total } else { start + size };
            Segment { start, end, received: 0 }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition() {
        assert_eq!(parse_content_disposition("attachment; filename=\"rapport final.pdf\"").as_deref(), Some("rapport final.pdf"));
        assert_eq!(parse_content_disposition("attachment; filename=simple.zip").as_deref(), Some("simple.zip"));
        assert_eq!(
            parse_content_disposition("attachment; filename=\"fallback.txt\"; filename*=UTF-8''%C3%A9t%C3%A9%202024.txt")
                .as_deref(),
            Some("été 2024.txt")
        );
        assert_eq!(
            parse_content_disposition("attachment; filename*=utf-8'fr'na%C3%AFf.txt; filename=\"x.txt\"").as_deref(),
            Some("naïf.txt")
        );
        assert_eq!(parse_content_disposition("attachment; filename*=iso-8859-1''caf%E9.txt").as_deref(), Some("café.txt"));
        assert_eq!(parse_content_disposition("attachment; filename=\"a;b \\\"c\\\".txt\"").as_deref(), Some("a;b \"c\".txt"));
        assert_eq!(parse_content_disposition("inline"), None);
        assert_eq!(parse_content_disposition("attachment; filename=\"\""), None);
    }

    #[test]
    fn nom_depuis_url() {
        assert_eq!(name_from_url("https://ex.fr/dossier/mon%20fichier.iso?x=1").as_deref(), Some("mon fichier.iso"));
        assert_eq!(name_from_url("https://ex.fr/a/b/").as_deref(), Some("b"));
        assert_eq!(name_from_url("https://ex.fr/"), None);
    }

    #[test]
    fn nettoyage() {
        assert_eq!(sanitize("a<b>c:d\"e/f\\g|h?i*j.txt"), "a_b_c_d_e_f_g_h_i_j.txt");
        assert_eq!(sanitize("  nom.  "), "nom");
        assert_eq!(sanitize(""), DEFAULT_NAME);
        assert_eq!(sanitize("..."), DEFAULT_NAME);
        assert_eq!(sanitize("con.txt"), "_con.txt");
        assert_eq!(percent_decode("a%2"), b"a%2");
    }

    #[test]
    fn noms_sans_collision() {
        let dir = std::env::temp_dir().join(format!("tf-dl-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let none = |_: &Path| false;
        assert_eq!(unique_path(&dir, "f.txt", &none), dir.join("f.txt"));
        std::fs::write(dir.join("f.txt"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "f.txt", &none), dir.join("f (1).txt"));
        std::fs::write(dir.join("f (1).txt.tfpart"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "f.txt", &none), dir.join("f (2).txt"));
        let reserved = dir.join("f (2).txt");
        let taken = |p: &Path| path_key(p) == path_key(&reserved);
        assert_eq!(unique_path(&dir, "f.txt", &taken), dir.join("f (3).txt"));
        assert_eq!(unique_path(&dir, "sansext", &none), dir.join("sansext"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decoupage() {
        let s = split_segments(3 * 1024 * 1024, 8);
        assert_eq!(s.len(), 8);
        assert_eq!(s[0].start, 0);
        assert_eq!(s.last().unwrap().end, 3 * 1024 * 1024);
        for w in s.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        assert_eq!(split_segments(500_000, 8).len(), 1);
        assert_eq!(split_segments(1_100_000, 8).len(), 4); // limité par MIN_SEGMENT
        assert_eq!(split_segments(100 * 1024 * 1024, 40).len(), 16);
        assert_eq!(split_segments(100 * 1024 * 1024, 0).len(), 1);
        assert_eq!(split_segments(0, 8), vec![Segment { start: 0, end: 0, received: 0 }]);
    }
}
