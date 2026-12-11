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
    ArrowSelectorTool => "arrow_selector_tool",
    Bedtime => "bedtime",
    BookmarkAdd => "bookmark_add",
    Bookmarks => "bookmarks",
    Check => "check",
    CheckCircle => "check_circle",
    ChevronRight => "chevron_right",
    Close => "close",
    Code => "code",
    ContentCopy => "content_copy",
    ContentCut => "content_cut",
    ContentPaste => "content_paste",
    Contrast => "contrast",
    DarkMode => "dark_mode",
    Database => "database",
    Delete => "delete",
    Description => "description",
    Error => "error",
    ExpandLess => "expand_less",
    ExpandMore => "expand_more",
    Folder => "folder",
    History => "history",
    Image => "image",
    Import => "input",
    Info => "info",
    Install => "install_desktop",
    Lan => "lan",
    LightMode => "light_mode",
    Link => "link",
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
    Power => "power_settings_new",
    Progress => "progress_activity",
    Public => "public",
    Refresh => "refresh",
    Restore => "filter_none",
    Rocket => "rocket_launch",
    Search => "search",
    SelectAll => "select_all",
    Settings => "settings",
    Shield => "shield",
    ShieldFill => "shield_fill",
    Star => "star",
    StarFill => "star_fill",
    Storage => "storage",
    SwipeVertical => "swipe_vertical",
    Tab => "tab",
    Terminal => "terminal",
    Update => "update",
    Web => "web",
    ZoomIn => "zoom_in",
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
