//! Adresses qu'un moteur ne doit pas afficher lui-même : téléchargements,
//! torrents et liens magnet (confiés au gestionnaire de téléchargements du
//! shell), PDF quand le moteur ne sait pas les afficher.

/// Ce qu'il faut faire d'une adresse de navigation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkKind {
    /// Page ordinaire : le moteur l'affiche.
    Page,
    /// Fichier à télécharger (archive, programme, image disque…).
    Download,
    /// Lien magnet ou fichier .torrent.
    Torrent,
    /// Document PDF.
    Pdf,
}

/// Extensions dont l'adresse désigne presque toujours un fichier à
/// télécharger plutôt qu'une page.
const DOWNLOAD_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "img", "dmg", "exe", "msi",
    "msix", "appx", "apk", "deb", "rpm", "appimage", "jar", "bin", "torrent", "pkg", "cab", "vhd",
    "vhdx", "ova", "wim", "esd",
];

/// Classe une adresse d'après son schéma et l'extension de son chemin.
pub fn classify(url: &str) -> LinkKind {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("magnet:") {
        return LinkKind::Torrent;
    }
    let Ok(parsed) = url::Url::parse(url.trim()) else { return LinkKind::Page };
    if !matches!(parsed.scheme(), "http" | "https" | "file") {
        return LinkKind::Page;
    }
    let path = parsed.path().to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or_default();
    let Some((_, extension)) = file.rsplit_once('.') else { return LinkKind::Page };
    match extension {
        "pdf" => LinkKind::Pdf,
        "torrent" => LinkKind::Torrent,
        ext if DOWNLOAD_EXTENSIONS.contains(&ext) => LinkKind::Download,
        _ => LinkKind::Page,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_classified() {
        assert_eq!(classify("https://example.org/"), LinkKind::Page);
        assert_eq!(classify("https://example.org/page.html?x=1"), LinkKind::Page);
        assert_eq!(classify("https://cdn.test/files/setup.EXE"), LinkKind::Download);
        assert_eq!(classify("https://cdn.test/a/archive.tar.gz?token=1"), LinkKind::Download);
        assert_eq!(classify("https://papers.test/article.pdf#page=2"), LinkKind::Pdf);
        assert_eq!(classify("file:///C:/docs/notice.pdf"), LinkKind::Pdf);
        assert_eq!(classify("https://tracker.test/ubuntu.torrent"), LinkKind::Torrent);
        assert_eq!(classify("magnet:?xt=urn:btih:abc"), LinkKind::Torrent);
        assert_eq!(classify("mailto:a@b.c"), LinkKind::Page);
        // Un nom de domaine en .zip n'est pas un fichier.
        assert_eq!(classify("https://site.zip/"), LinkKind::Page);
    }
}
