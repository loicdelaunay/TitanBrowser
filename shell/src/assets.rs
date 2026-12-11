//! Icônes embarquées dans l'exécutable (Material Symbols Rounded, licence
//! Apache 2.0).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Icon {
            $($variant),*
        }

        impl Icon {
            /// Chemin de l'icône pour l'élément `svg()` de GPUI.
            pub fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("icons/", $file, ".svg")),*
                }
            }

            #[cfg(test)]
            const ALL: &'static [Icon] = &[$(Self::$variant),*];
        }

        fn icon_bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $file, ".svg") => {
                    Some(include_bytes!(concat!("../assets/icons/", $file, ".svg")).as_slice())
                })*
                _ => None,
            }
        }
    };
}

icons! {
    Add => "add",
    Apps => "apps",
    ArrowBack => "arrow_back",
    ArrowForward => "arrow_forward",
    Bedtime => "bedtime",
    Bookmarks => "bookmarks",
    Check => "check",
    CheckCircle => "check_circle",
    Close => "close",
    Code => "code",
    Database => "database",
    Delete => "delete",
    Error => "error",
    ExpandLess => "expand_less",
    ExpandMore => "expand_more",
    Folder => "folder",
    History => "history",
    Import => "input",
    Info => "info",
    Install => "install_desktop",
    Lock => "lock",
    Maximize => "crop_square",
    Memory => "memory",
    Minimize => "remove",
    NewReleases => "new_releases",
    NoEncryption => "no_encryption",
    OpenInNew => "open_in_new",
    Palette => "palette",
    PanelClose => "left_panel_close",
    PanelOpen => "left_panel_open",
    Progress => "progress_activity",
    Public => "public",
    Refresh => "refresh",
    Restore => "filter_none",
    Rocket => "rocket_launch",
    Search => "search",
    Settings => "settings",
    Shield => "shield",
    ShieldFill => "shield_fill",
    Star => "star",
    StarFill => "star_fill",
    Tab => "tab",
    Update => "update",
    Web => "web",
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_an_embedded_svg() {
        for icon in Icon::ALL {
            let bytes = Assets.load(icon.path()).unwrap().unwrap_or_else(|| panic!("{icon:?}"));
            assert!(bytes.starts_with(b"<svg"), "{icon:?}");
        }
        assert!(Assets.load("icons/inconnue.svg").unwrap().is_none());
    }
}
