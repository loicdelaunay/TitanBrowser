//! Extensions de mots de passe : quand l'une d'elles est active, TitanFox se
//! retire pour ne pas afficher deux propositions sur le même champ.

use crate::extensions::ExtensionInfo;

/// Identifiants du Chrome Web Store.
const IDS: [&str; 14] = [
    "nngceckbapebfimnlniiiahkandclblb", // Bitwarden
    "aeblfdkhhhdcdjpifhhbdiojplfjncoa", // 1Password
    "hdokiejnpimakedhajhdlcegeplioahd", // LastPass
    "fdjamakpfbbddfjaooikfcpapjohcfmg", // Dashlane
    "oboonakemofpalcgghocfoadofidjkkk", // KeePassXC
    "ghmbeldphafepmbegfdlkpapadhbakde", // Proton Pass
    "eiaeiblijfjekdanodkjadfinkhbfgcd", // NordPass
    "pnlccmojcmeohlpggmfnbbiapkmbliob", // RoboForm
    "bfogiafebfohielmmehodmfbbebbbpei", // Keeper
    "kmcfomidfpdkfieipokbalgegidffkal", // Enpass
    "pejdijmoenmkgeppbflobdenhhabjlaj", // Mots de passe iCloud
    "didegimhafipceonhjepacocaffmoppf", // Passbolt
    "igkpcodhieompeloncfnbekccinhapdb", // Zoho Vault
    "caljgklbbfbcjjanaijlacgncafpegll", // Avira
];

/// Débuts de noms, pour une extension installée depuis un dossier.
const NAMES: [&str; 14] = [
    "bitwarden", "1password", "lastpass", "dashlane", "keepass", "proton pass", "nordpass", "roboform", "keeper", "enpass",
    "icloud password", "passbolt", "zoho vault", "vaultwarden",
];

fn is_manager(extension: &ExtensionInfo) -> bool {
    let name = extension.name.to_lowercase();
    IDS.contains(&extension.id.as_str()) || NAMES.iter().any(|known| name.starts_with(known))
}

/// Nom de l'extension de mots de passe active, s'il y en a une.
pub fn active(extensions: &[ExtensionInfo]) -> Option<&str> {
    extensions.iter().find(|e| e.enabled && is_manager(e)).map(|e| e.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extension(id: &str, name: &str, enabled: bool) -> ExtensionInfo {
        ExtensionInfo {
            id: id.into(),
            name: name.into(),
            version: "1".into(),
            description: String::new(),
            enabled,
            icon_png: None,
            manifest_version: 3,
            path: Default::default(),
            store_url: None,
            popup_path: None,
            options_path: None,
        }
    }

    #[test]
    fn an_active_password_extension_is_found() {
        let bitwarden = |enabled| extension("nngceckbapebfimnlniiiahkandclblb", "Gestionnaire de mots de passe", enabled);
        assert!(active(&[bitwarden(true)]).is_some());
        assert_eq!(active(&[bitwarden(false)]), None, "installée mais désactivée");
        assert_eq!(active(&[extension("dossier", "Bitwarden Password Manager", true)]), Some("Bitwarden Password Manager"));
        assert_eq!(active(&[extension("cjpalhdlnbpafiamejdnhcphjbkeiagm", "uBlock Origin", true)]), None);
        assert!(IDS.iter().all(|id| crate::extensions::is_store_id(id)));
    }
}
