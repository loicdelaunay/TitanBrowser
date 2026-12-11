//! Sous Windows : icône et informations de version intégrées à titanfox.exe.
//!
//! Le fichier de ressources est produit ici, version comprise, puis compilé
//! par `embed-resource`. L'icône porte l'identifiant 1 : c'est celle que GPUI
//! charge pour ses fenêtres.

use std::path::PathBuf;

fn main() {
    // L'icône vient de assets/logo.webp, découpée par tools/icongen.
    println!("cargo:rerun-if-changed=assets/windows/titanfox.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("assets").join("windows").join("titanfox.ico");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let numbers: Vec<String> = version
        .split(['.', '-'])
        .take(3)
        .map(|part| part.parse::<u16>().unwrap_or(0).to_string())
        .chain(std::iter::repeat("0".to_owned()))
        .take(4)
        .collect();
    let numbers = numbers.join(",");
    let icon = icon.display().to_string().replace('\\', "\\\\");

    let rc = format!(
        r#"#include <winver.h>
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040C04B0"
        BEGIN
            VALUE "CompanyName", "TitanFox"
            VALUE "FileDescription", "TitanFox"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "titanfox"
            VALUE "OriginalFilename", "titanfox.exe"
            VALUE "ProductName", "TitanFox"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x040C, 1200
    END
END
"#
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("titanfox.rc");
    std::fs::write(&out, rc).expect("titanfox.rc");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_optional()
        .expect("ressources Windows de titanfox.exe");
}
