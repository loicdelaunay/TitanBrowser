//! Table des raccourcis d'origine d'un Mac, en JSON, pour l'essai du script des
//! pages (`shared/ipc/tests/raccourcis.mjs`).

use titanfox_ipc::shortcuts::{Overrides, keymap};

fn main() {
    println!("{}", serde_json::to_string(&keymap(&Overrides::new(), true)).unwrap_or_default());
}
