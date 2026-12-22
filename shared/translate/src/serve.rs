//! Fichiers de la page invisible du traducteur, servis par le protocole
//! [`crate::SCHEME`] : la page et ses scripts (dans le programme), le moteur et
//! les modèles (dans le profil). Rien d'autre n'est lisible par là.

use std::borrow::Cow;
use std::path::Path;

use crate::models;

pub struct Served {
    pub content_type: &'static str,
    pub bytes: Cow<'static, [u8]>,
}

/// Fichier demandé par `path` (`/`, `/moteur.wasm`, `/modele/en-fr/lex`…).
/// `dir` : dossier de [`crate::Store`].
pub fn serve(dir: &Path, path: &str) -> Option<Served> {
    let text = |content_type, text: &'static str| Some(Served { content_type, bytes: Cow::Borrowed(text.as_bytes()) });
    match path {
        "/" => return text("text/html; charset=utf-8", include_str!("../assets/moteur.html")),
        "/moteur.js" => return text("text/javascript; charset=utf-8", include_str!("../assets/moteur.js")),
        "/ouvrier.js" => return text("text/javascript; charset=utf-8", include_str!("../assets/ouvrier.js")),
        "/bergamot.js" => return text("text/javascript; charset=utf-8", include_str!("../assets/bergamot.js")),
        // Compilé de `gemm.wat`.
        "/gemm.wasm" => return Some(Served { content_type: "application/wasm", bytes: Cow::Borrowed(include_bytes!("../assets/gemm.wasm")) }),
        _ => {},
    }
    let (file, content_type) = if path == "/moteur.wasm" {
        (models::engine_path(dir), "application/wasm")
    } else {
        let (pair, kind) = path.strip_prefix("/modele/")?.split_once('/')?;
        let (from, to) = models::parse_pair(pair)?;
        if !models::KINDS.contains(&kind) {
            return None;
        }
        (models::model_dir(dir, from, to).join(kind), "application/octet-stream")
    };
    std::fs::read(file).ok().map(|bytes| Served { content_type, bytes: Cow::Owned(bytes) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_files_are_served() {
        let dir = std::env::temp_dir().join(format!("tf-traduction-sert-{}", std::process::id()));
        let model = models::model_dir(&dir, "en", "fr");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("lex"), b"abc").unwrap();
        std::fs::write(model.join("secret"), b"abc").unwrap();
        assert!(serve(&dir, "/").unwrap().bytes.starts_with(b"<!doctype html>"));
        assert_eq!(&*serve(&dir, "/modele/en-fr/lex").unwrap().bytes, b"abc");
        for refused in ["/modele/en-fr/secret", "/modele/en-fr/../lex", "/modele/../en-fr/lex", "/modele/en-fr/model", "/autre", "", "/moteur.wasm"] {
            assert!(serve(&dir, refused).is_none(), "{refused}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
