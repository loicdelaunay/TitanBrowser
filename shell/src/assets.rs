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
    AccountCircle => "account_circle",
    Add => "add",
    Apps => "apps",
    ArrowBack => "arrow_back",
    ArrowDown => "keyboard_arrow_down",
    ArrowForward => "arrow_forward",
    ArrowSelectorTool => "arrow_selector_tool",
    ArrowUp => "keyboard_arrow_up",
    Bedtime => "bedtime",
    Block => "block",
    Bolt => "bolt",
    BookmarkAdd => "bookmark_add",
    Bookmarks => "bookmarks",
    CalendarToday => "calendar_today",
    Check => "check",
    CheckCircle => "check_circle",
    ChevronLeft => "chevron_left",
    ChevronRight => "chevron_right",
    SplitscreenRight => "splitscreen_right",
    SwapHoriz => "swap_horiz",
    Close => "close",
    Cloud => "cloud",
    Code => "code",
    ContentCopy => "content_copy",
    ContentCut => "content_cut",
    ContentPaste => "content_paste",
    Contrast => "contrast",
    CreditCard => "credit_card",
    DarkMode => "dark_mode",
    Database => "database",
    Delete => "delete",
    Description => "description",
    DesktopWindows => "desktop_windows",
    DockToLeft => "dock_to_left",
    Download => "download",
    Edit => "edit",
    EnergySavingsLeaf => "energy_savings_leaf",
    Error => "error",
    ExpandLess => "expand_less",
    ExpandMore => "expand_more",
    Extension => "extension",
    Folder => "folder",
    FolderOpen => "folder_open",
    Fullscreen => "fullscreen",
    FullscreenExit => "fullscreen_exit",
    History => "history",
    Home => "home",
    Image => "image",
    Import => "input",
    Incognito => "domino_mask",
    Info => "info",
    Install => "install_desktop",
    Keep => "keep",
    KeepFill => "keep_fill",
    Key => "key",
    Lan => "lan",
    Layers => "layers",
    LightMode => "light_mode",
    Link => "link",
    List => "list",
    LocationOn => "location_on",
    Lock => "lock",
    MatchCase => "match_case",
    Maximize => "crop_square",
    Memory => "memory",
    Mic => "mic",
    MoreVert => "more_vert",
    Minimize => "remove",
    NewReleases => "new_releases",
    NoEncryption => "no_encryption",
    Notifications => "notifications",
    OpenInNew => "open_in_new",
    Keyboard => "keyboard",
    Reset => "restart_alt",
    Later => "schedule",
    Save => "save",
    SkipNext => "skip_next",
    SkipPrevious => "skip_previous",
    Speak => "text_to_speech",
    Palette => "palette",
    PanelClose => "left_panel_close",
    PanelOpen => "left_panel_open",
    PartlyCloudy => "partly_cloudy_day",
    Pause => "pause",
    Pdf => "picture_as_pdf",
    PlayArrow => "play_arrow",
    Power => "power_settings_new",
    PhotoCamera => "photo_camera",
    PictureInPicture => "picture_in_picture",
    Print => "print",
    Progress => "progress_activity",
    Public => "public",
    Rainy => "rainy",
    Refresh => "refresh",
    Restore => "filter_none",
    Rocket => "rocket_launch",
    ScreenshotRegion => "screenshot_region",
    Search => "search",
    SelectAll => "select_all",
    SelectWindow => "select_window",
    Sensors => "sensors",
    Settings => "settings",
    Shield => "shield",
    ShieldFill => "shield_fill",
    Smartphone => "smartphone",
    Snow => "ac_unit",
    Star => "star",
    StarFill => "star_fill",
    Storage => "storage",
    SwipeVertical => "swipe_vertical",
    Tab => "tab",
    Terminal => "terminal",
    Tune => "tune",
    Update => "update",
    Videocam => "videocam",
    Visibility => "visibility",
    VisibilityOff => "visibility_off",
    VolumeOff => "volume_off",
    VolumeUp => "volume_up",
    Web => "web",
    ZoomIn => "zoom_in",
    MenuBook => "menu_book",
    Translate => "translate",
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
