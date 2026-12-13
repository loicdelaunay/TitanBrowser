//! Listes de filtres proposées par TitanFox (ordinateur et Android).

/// Liste de filtres proposée par TitanFox.
pub struct FilterListInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub url: &'static str,
    /// Activée sur un profil neuf.
    pub default: bool,
}

/// Catalogue des listes de filtres connues, activables d'un clic.
pub const FILTER_CATALOG: [FilterListInfo; 12] = [
    FilterListInfo {
        name: "EasyList",
        description: "Publicités, la liste de référence.",
        url: "https://easylist.to/easylist/easylist.txt",
        default: true,
    },
    FilterListInfo {
        name: "EasyPrivacy",
        description: "Traqueurs et mesures d'audience.",
        url: "https://easylist.to/easylist/easyprivacy.txt",
        default: true,
    },
    FilterListInfo {
        name: "Liste FR",
        description: "Publicités des sites francophones.",
        url: "https://easylist-downloads.adblockplus.org/liste_fr.txt",
        default: true,
    },
    FilterListInfo {
        name: "uBlock filters",
        description: "Complément d'EasyList maintenu par uBlock Origin.",
        url: "https://ublockorigin.github.io/uAssets/filters/filters.txt",
        default: false,
    },
    FilterListInfo {
        name: "uBlock Privacy",
        description: "Traqueurs supplémentaires (uBlock Origin).",
        url: "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
        default: false,
    },
    FilterListInfo {
        name: "uBlock Badware",
        description: "Sites malveillants ou trompeurs (uBlock Origin).",
        url: "https://ublockorigin.github.io/uAssets/filters/badware.txt",
        default: false,
    },
    FilterListInfo {
        name: "AdGuard Base",
        description: "Publicités, sans les règles déjà dans EasyList.",
        url: "https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt",
        default: false,
    },
    FilterListInfo {
        name: "AdGuard Français",
        description: "Publicités des sites en français (AdGuard).",
        url: "https://filters.adtidy.org/extension/ublock/filters/16.txt",
        default: false,
    },
    FilterListInfo {
        name: "Peter Lowe",
        description: "Serveurs de publicité et de pistage connus.",
        url: "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=1&mimetype=plaintext",
        default: false,
    },
    FilterListInfo {
        name: "Fanboy Annoyances",
        description: "Fenêtres surgissantes, lettres d'information, widgets sociaux.",
        url: "https://secure.fanboy.co.nz/fanboy-annoyance.txt",
        default: false,
    },
    FilterListInfo {
        name: "EasyList Cookie",
        description: "Bandeaux de consentement aux cookies.",
        url: "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
        default: false,
    },
    FilterListInfo {
        name: "Online Malicious URL Blocklist",
        description: "Adresses de logiciels malveillants (URLhaus).",
        url: "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-ag-online.txt",
        default: false,
    },
];

pub fn default_filter_lists() -> Vec<String> {
    FILTER_CATALOG.iter().filter(|list| list.default).map(|list| list.url.to_owned()).collect()
}
