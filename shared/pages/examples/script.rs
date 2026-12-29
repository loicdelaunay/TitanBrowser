//! Écrit le script de chaque document, avec les réglages d'origine : pour
//! l'essayer tel quel dans un navigateur (`cargo run -p titanfox-pages --example script`).

fn main() {
    print!("{}", titanfox_pages::scripts::build_document_script(&Default::default(), &Default::default(), &Default::default()));
}
