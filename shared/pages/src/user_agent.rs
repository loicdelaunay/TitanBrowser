//! Agent utilisateur annoncé aux sites : Chrome par défaut (le plus répandu,
//! donc le mieux accepté), ou Edge, Firefox, Safari, celui du moteur, ou un
//! texte choisi. Avec les indices client (`Sec-CH-UA`,
//! `navigator.userAgentData`) qui vont avec : un site qui les lit voit le
//! même navigateur que dans l'agent utilisateur, et non « WebView ».

use titanfox_ipc::{UserAgentConfig, UserAgentPreset};

/// Système annoncé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UaPlatform {
    Windows,
    Mac,
    Linux,
    Android,
}

impl UaPlatform {
    /// Nom du système dans les indices client (`Sec-CH-UA-Platform`).
    pub fn client_hint_name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Mac => "macOS",
            Self::Linux => "Linux",
            Self::Android => "Android",
        }
    }

    /// Version du système dans les indices client (Windows 11 : « 15.0.0 »).
    pub fn client_hint_version(self) -> &'static str {
        match self {
            Self::Windows => "15.0.0",
            Self::Mac => "15.0.0",
            Self::Linux => "",
            Self::Android => "15.0.0",
        }
    }
}

/// Agent utilisateur à appliquer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAgent {
    pub string: String,
    /// Marques des indices client (nom, version majeure). `None` : navigateur
    /// sans indices client (Firefox, Safari) ou texte personnalisé.
    pub brands: Option<Vec<(String, String)>>,
    /// Version complète annoncée.
    pub full_version: String,
    pub platform: UaPlatform,
    pub mobile: bool,
}

impl UserAgent {
    /// Paramètres de `Emulation.setUserAgentOverride` (protocole DevTools) :
    /// sans indices client, le moteur n'en envoie aucun.
    pub fn devtools_override(&self) -> serde_json::Value {
        // `navigator.platform` assorti au système annoncé.
        let navigator_platform = if self.string.contains("(iPhone;") {
            "iPhone"
        } else {
            match self.platform {
                UaPlatform::Windows => "Win32",
                UaPlatform::Mac => "MacIntel",
                UaPlatform::Linux => "Linux x86_64",
                UaPlatform::Android => "Linux armv81",
            }
        };
        let mut params = serde_json::json!({ "userAgent": self.string, "platform": navigator_platform });
        if let Some(brands) = &self.brands {
            let list = |full: bool| -> Vec<serde_json::Value> {
                brands
                    .iter()
                    .map(|(brand, major)| {
                        let version = if full && brand != GREASE_BRAND { self.full_version.clone() } else { major.clone() };
                        serde_json::json!({ "brand": brand, "version": version })
                    })
                    .collect()
            };
            params["userAgentMetadata"] = serde_json::json!({
                "brands": list(false),
                "fullVersionList": list(true),
                "fullVersion": self.full_version,
                "platform": self.platform.client_hint_name(),
                "platformVersion": self.platform.client_hint_version(),
                "architecture": if self.mobile { "" } else { "x86" },
                "model": "",
                "mobile": self.mobile,
                "bitness": if self.mobile { "" } else { "64" },
                "wow64": false,
            });
        }
        params
    }
}

/// Marque factice des navigateurs Chromium (évite que les sites comparent
/// la liste à l'identique).
const GREASE_BRAND: &str = "Not_A Brand";

/// Jours depuis le 1er janvier 1970 à la sortie de versions connues : sans
/// version lisible dans le moteur, la version annoncée suit la date (un
/// navigateur annoncé trop ancien fait afficher « mettez à jour votre
/// navigateur »). Chrome et Firefox sortent toutes les quatre semaines,
/// Safari une fois par an.
const CHROME_131_DAY: i64 = 20_039; // 12 novembre 2024
const FIREFOX_133_DAY: i64 = 20_053; // 26 novembre 2024
const SAFARI_26_DAY: i64 = 20_346; // 15 septembre 2025

/// Jours écoulés depuis le 1er janvier 1970.
pub fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(SAFARI_26_DAY)
}

fn estimated(anchor_version: i64, anchor_day: i64, period: i64, day: i64) -> i64 {
    anchor_version + (day - anchor_day).max(0) / period
}

/// Version majeure de Chromium lue dans l'agent du moteur (« Chrome/150… »).
fn engine_chrome_major(engine: &str) -> Option<u32> {
    let rest = &engine[engine.find("Chrome/")? + "Chrome/".len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn chrome_string(platform: UaPlatform, major: i64) -> String {
    let (system, mobile) = match platform {
        UaPlatform::Windows => ("Windows NT 10.0; Win64; x64", ""),
        UaPlatform::Mac => ("Macintosh; Intel Mac OS X 10_15_7", ""),
        UaPlatform::Linux => ("X11; Linux x86_64", ""),
        // Forme réduite de Chrome pour Android (sans modèle d'appareil).
        UaPlatform::Android => ("Linux; Android 10; K", "Mobile "),
    };
    format!("Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 {mobile}Safari/537.36")
}

fn firefox_string(platform: UaPlatform, version: i64) -> String {
    match platform {
        UaPlatform::Windows => {
            format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:{version}.0) Gecko/20100101 Firefox/{version}.0")
        },
        UaPlatform::Mac => {
            format!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:{version}.0) Gecko/20100101 Firefox/{version}.0")
        },
        UaPlatform::Linux => format!("Mozilla/5.0 (X11; Linux x86_64; rv:{version}.0) Gecko/20100101 Firefox/{version}.0"),
        UaPlatform::Android => {
            format!("Mozilla/5.0 (Android 15; Mobile; rv:{version}.0) Gecko/{version}.0 Firefox/{version}.0")
        },
    }
}

fn safari_string(platform: UaPlatform, version: i64) -> String {
    match platform {
        // Sur téléphone : Safari pour iPhone (version du système figée par Apple).
        UaPlatform::Android => format!(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) \
             Version/{version}.0 Mobile/15E148 Safari/604.1"
        ),
        _ => format!(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) \
             Version/{version}.0 Safari/605.1.15"
        ),
    }
}

/// Agent utilisateur pour ce réglage ; `engine` : celui du moteur, `day` :
/// la date (jours depuis 1970). `None` : garder celui du moteur.
pub fn compose(config: &UserAgentConfig, engine: &str, platform: UaPlatform, day: i64) -> Option<UserAgent> {
    let mobile = platform == UaPlatform::Android;
    let chrome = engine_chrome_major(engine).map_or_else(|| estimated(131, CHROME_131_DAY, 28, day), i64::from);
    let chromium = |name: &str, string: String| UserAgent {
        string,
        brands: Some(vec![
            (name.to_owned(), chrome.to_string()),
            ("Chromium".to_owned(), chrome.to_string()),
            (GREASE_BRAND.to_owned(), "24".to_owned()),
        ]),
        full_version: format!("{chrome}.0.0.0"),
        platform,
        mobile,
    };
    let plain = |string: String, version: i64| UserAgent {
        string,
        brands: None,
        full_version: format!("{version}.0"),
        platform,
        mobile,
    };
    match config.preset {
        UserAgentPreset::Engine => None,
        UserAgentPreset::Custom => {
            let custom = config.custom.trim();
            (!custom.is_empty()).then(|| plain(custom.to_owned(), 0))
        },
        UserAgentPreset::Chrome => Some(chromium("Google Chrome", chrome_string(platform, chrome))),
        UserAgentPreset::Edge => {
            let token = if mobile { "EdgA" } else { "Edg" };
            Some(chromium("Microsoft Edge", format!("{} {token}/{chrome}.0.0.0", chrome_string(platform, chrome))))
        },
        UserAgentPreset::Firefox => {
            let version = estimated(133, FIREFOX_133_DAY, 28, day);
            Some(plain(firefox_string(platform, version), version))
        },
        UserAgentPreset::Safari => {
            let version = estimated(26, SAFARI_26_DAY, 365, day);
            Some(plain(safari_string(platform, version), version))
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEBVIEW2: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                            Chrome/150.0.0.0 Safari/537.36 Edg/150.0.0.0";
    /// 18 décembre 2026.
    const DAY: i64 = 20_805;

    fn preset(preset: UserAgentPreset) -> UserAgentConfig {
        UserAgentConfig { preset, custom: String::new() }
    }

    #[test]
    fn chrome_is_announced_with_the_engine_version_and_its_client_hints() {
        let ua = compose(&preset(UserAgentPreset::Chrome), WEBVIEW2, UaPlatform::Windows, DAY).unwrap();
        assert_eq!(
            ua.string,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36"
        );
        let params = ua.devtools_override();
        assert_eq!(params["userAgentMetadata"]["brands"][0]["brand"], "Google Chrome");
        assert_eq!(params["userAgentMetadata"]["brands"][0]["version"], "150");
        assert_eq!(params["userAgentMetadata"]["fullVersionList"][0]["version"], "150.0.0.0");
        assert_eq!(params["userAgentMetadata"]["platform"], "Windows");
        assert_eq!(params["userAgentMetadata"]["mobile"], false);
    }

    #[test]
    fn edge_firefox_and_safari_presets() {
        let edge = compose(&preset(UserAgentPreset::Edge), WEBVIEW2, UaPlatform::Windows, DAY).unwrap();
        assert!(edge.string.ends_with("Safari/537.36 Edg/150.0.0.0"));
        let firefox = compose(&preset(UserAgentPreset::Firefox), WEBVIEW2, UaPlatform::Windows, DAY).unwrap();
        assert_eq!(firefox.string, "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0");
        // Firefox et Safari n'ont pas d'indices client.
        assert!(firefox.devtools_override().get("userAgentMetadata").is_none());
        let safari = compose(&preset(UserAgentPreset::Safari), WEBVIEW2, UaPlatform::Windows, DAY).unwrap();
        assert!(safari.string.contains("Version/27.0 Safari/605.1.15"));
    }

    #[test]
    fn phones_get_mobile_agents() {
        let webview = "Mozilla/5.0 (Linux; Android 16; Pixel 11 Pro Build/X; wv) AppleWebKit/537.36 (KHTML, like Gecko) \
                       Version/4.0 Chrome/151.0.7000.12 Mobile Safari/537.36";
        let chrome = compose(&preset(UserAgentPreset::Chrome), webview, UaPlatform::Android, DAY).unwrap();
        assert_eq!(
            chrome.string,
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Mobile Safari/537.36"
        );
        assert!(chrome.mobile);
        let edge = compose(&preset(UserAgentPreset::Edge), webview, UaPlatform::Android, DAY).unwrap();
        assert!(edge.string.ends_with(" EdgA/151.0.0.0"));
        let firefox = compose(&preset(UserAgentPreset::Firefox), webview, UaPlatform::Android, DAY).unwrap();
        assert!(firefox.string.starts_with("Mozilla/5.0 (Android 15; Mobile; rv:159.0)"));
        let safari = compose(&preset(UserAgentPreset::Safari), webview, UaPlatform::Android, DAY).unwrap();
        assert!(safari.string.contains("(iPhone; CPU iPhone OS 18_6 like Mac OS X)"));
    }

    #[test]
    fn versions_follow_the_date_without_a_chromium_engine() {
        let webkit = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        let chrome = compose(&preset(UserAgentPreset::Chrome), webkit, UaPlatform::Mac, DAY).unwrap();
        assert!(chrome.string.contains("Chrome/158.0.0.0"));
        assert!(chrome.string.contains("Macintosh; Intel Mac OS X 10_15_7"));
    }

    #[test]
    fn engine_and_custom_presets() {
        assert_eq!(compose(&preset(UserAgentPreset::Engine), WEBVIEW2, UaPlatform::Windows, DAY), None);
        assert_eq!(compose(&preset(UserAgentPreset::Custom), WEBVIEW2, UaPlatform::Windows, DAY), None);
        let custom = UserAgentConfig { preset: UserAgentPreset::Custom, custom: "  MonNavigateur/1.0 ".into() };
        let ua = compose(&custom, WEBVIEW2, UaPlatform::Windows, DAY).unwrap();
        assert_eq!(ua.string, "MonNavigateur/1.0");
        assert!(ua.brands.is_none());
    }
}
