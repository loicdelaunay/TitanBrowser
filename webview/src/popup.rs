//! Fenêtres popup ouvertes par les pages : `window.open(adresse, nom,
//! "width=…,height=…")`, l'ouverture des connexions « Se connecter avec
//! Google », des autres fenêtres OAuth et des paiements. Comme dans Chrome et
//! Firefox, une taille ou une position demandées font une petite fenêtre
//! posée sur la page ; sinon, la page s'ouvre dans un nouvel onglet.
//!
//! Ce module ne fait que des calculs, sans dépendance au système : il est
//! testé sur toutes les plateformes.

// Seul le moteur WebView2 (Windows) s'en sert.
#![cfg_attr(not(windows), allow(dead_code))]

use titanfox_ipc::{PopupLevel, Rect};

/// Taille demandée par une page (largeur, hauteur), en pixels CSS.
pub type Size = (u32, u32);
/// Position demandée par une page (gauche, haut), en pixels CSS à l'écran.
pub type Position = (i32, i32);

/// Taille d'une popup qui n'en demande pas (pixels CSS).
pub const DEFAULT_SIZE: Size = (500, 600);
/// Taille minimale d'une popup (pixels CSS).
pub const MIN_SIZE: Size = (260, 200);

/// Une fenêtre demandée par une page devient-elle une popup (plutôt qu'un
/// onglet) ? Oui dès qu'elle demande une taille ou une position.
pub fn is_popup(size: Option<Size>, position: Option<Position>) -> bool {
    size.is_some() || position.is_some()
}

/// Fenêtre ouverte par une extension (`chrome.windows.create`, ex. la fenêtre
/// « Déverrouiller » ou « clé d'accès » de Bitwarden) : affichée dans le popup
/// d'extension, où ses pages s'exécutent (la fenêtre de WebView2 les laisse vides).
pub fn is_extension_page(url: &str) -> bool {
    url.get(..19).is_some_and(|scheme| scheme.eq_ignore_ascii_case("chrome-extension://"))
}

/// Ce que l'utilisateur vient de toucher dans la page.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Un lien, avec son adresse.
    Link(String),
    /// Un bouton ou un champ.
    Control,
    /// Autre chose : texte, image, vidéo, fond de la page.
    Other,
}

/// Préfixe du message de [`CLICK_SCRIPT`].
pub const CLICK_MESSAGE: &str = "__tf_click:";

/// Signale ce que l'utilisateur touche, avant que la page n'y réagisse : un
/// script publicitaire ouvre souvent sa fenêtre au premier clic, où qu'il soit.
pub const CLICK_SCRIPT: &str = r#"(() => {
  if (window.__titanfoxClick || window.top !== window) return;
  window.__titanfoxClick = true;
  const report = (event) => {
    if (!event.isTrusted || !window.ipc) return;
    let kind = 'other';
    for (const node of event.composedPath ? event.composedPath() : [event.target]) {
      if (!node || node.nodeType !== 1) continue;
      if (node.tagName === 'A' && typeof node.href === 'string' && node.href) { kind = 'link:' + node.href.slice(0, 4000); break; }
      if (/^(BUTTON|INPUT|SELECT|TEXTAREA|LABEL|SUMMARY)$/.test(node.tagName) || /^(button|link|menuitem|tab|option)$/.test(node.getAttribute('role') || '')) { kind = 'control'; break; }
    }
    window.ipc.postMessage('__tf_click:' + kind);
  };
  document.addEventListener('pointerdown', report, true);
  document.addEventListener('keydown', (event) => { if (event.key === 'Enter' || event.key === ' ') report(event); }, true);
})();"#;

/// Contenu d'un message de [`CLICK_SCRIPT`], sans son préfixe.
pub fn parse_click(body: &str) -> Click {
    match body.strip_prefix("link:") {
        Some(href) => Click::Link(href.to_owned()),
        None if body == "control" => Click::Control,
        None => Click::Other,
    }
}

/// Fenêtre demandée par une page, pour [`is_suspicious`].
#[derive(Clone, Debug)]
pub struct Opening<'a> {
    /// Adresse demandée (vide ou `about:blank` : connue plus tard).
    pub url: &'a str,
    /// La page, ou le cadre d'où vient la demande, est du même site.
    pub same_site: bool,
    /// La demande suit un geste de l'utilisateur, d'après le moteur.
    pub user_initiated: bool,
    /// Ce qu'il vient de toucher (inconnu dans le cadre d'un autre site).
    pub click: Option<&'a Click>,
}

fn same_address(a: &str, b: &str) -> bool {
    let clean = |url: &str| url.split('#').next().unwrap_or_default().trim_end_matches('/').to_ascii_lowercase();
    clean(a) == clean(b)
}

/// Le lien touché mène-t-il bien à cette fenêtre ?
pub fn follows_link(url: &str, click: Option<&Click>) -> bool {
    matches!(click, Some(Click::Link(href)) if same_address(href, url))
}

/// Fenêtre à refuser au niveau `level`, même si son domaine n'est pas dans
/// les listes. L'utilisateur est prévenu et peut toujours l'ouvrir.
pub fn is_suspicious(level: PopupLevel, opening: &Opening) -> bool {
    let link = opening.user_initiated && follows_link(opening.url, opening.click);
    match level {
        PopupLevel::Ads => false,
        PopupLevel::All => !link,
        PopupLevel::Suspicious => {
            if link {
                return false;
            }
            // Ouverte toute seule : aucun navigateur ne l'accepte.
            if !opening.user_initiated {
                return true;
            }
            if opening.same_site {
                return false;
            }
            // Un autre site : seulement depuis un bouton (connexion, partage,
            // paiement). Un clic sur la page, ou sur un lien qui mène
            // ailleurs, est le procédé des publicités.
            !matches!(opening.click, Some(Click::Control))
        },
    }
}

/// Place de la zone de contenu d'une popup, en pixels physiques.
///
/// `size` et `position` sont ceux demandés par la page (pixels CSS, position
/// à l'écran), `scale` le facteur d'échelle de l'écran, `page` la zone de
/// page du navigateur et `screen` l'écran qui la contient (pixels physiques).
/// La position demandée est suivie si la popup y tient entière à l'écran ;
/// sinon, la popup est centrée sur la page. Elle reste toujours à l'écran.
pub fn place(size: Option<Size>, position: Option<Position>, scale: f64, page: Rect, screen: Rect) -> Rect {
    let scale = if scale.is_finite() && scale > 0. { scale } else { 1. };
    let (width, height) = size.unwrap_or(DEFAULT_SIZE);
    let width = if width == 0 { DEFAULT_SIZE.0 } else { width.max(MIN_SIZE.0) };
    let height = if height == 0 { DEFAULT_SIZE.1 } else { height.max(MIN_SIZE.1) };
    let physical = |value: u32| (f64::from(value) * scale).round() as u32;
    let width = physical(width).min(screen.width.max(1));
    let height = physical(height).min(screen.height.max(1));
    let (right, bottom) = (screen.x + screen.width as i32, screen.y + screen.height as i32);

    let requested = position
        .map(|(left, top)| ((f64::from(left) * scale).round() as i32, (f64::from(top) * scale).round() as i32))
        .filter(|&(x, y)| x >= screen.x && y >= screen.y && x + width as i32 <= right && y + height as i32 <= bottom);
    let (x, y) = requested.unwrap_or((
        page.x + (page.width as i32 - width as i32) / 2,
        page.y + (page.height as i32 - height as i32) / 2,
    ));
    Rect {
        x: x.clamp(screen.x, (right - width as i32).max(screen.x)),
        y: y.clamp(screen.y, (bottom - height as i32).max(screen.y)),
        width,
        height,
    }
}

/// Titre d'une popup avant que sa page ne l'annonce : le domaine demandé.
pub fn initial_title(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "TitanFox".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0, y: 0, width: 1920, height: 1040 };
    const PAGE: Rect = Rect { x: 0, y: 120, width: 1920, height: 920 };

    #[test]
    fn a_size_or_a_position_makes_a_popup() {
        assert!(is_popup(Some((500, 600)), None));
        assert!(is_popup(None, Some((10, 10))));
        assert!(!is_popup(None, None), "lien target=_blank ou window.open(adresse) : un onglet");
    }

    #[test]
    fn advertising_windows_are_told_from_wanted_ones() {
        let link = Click::Link("https://autre.test/page#haut".into());
        let elsewhere = Click::Link("https://site.test/video".into());
        let open = |url, same_site, user_initiated, click| Opening { url, same_site, user_initiated, click };
        let refused = |opening: Opening| is_suspicious(PopupLevel::Suspicious, &opening);

        // Lien touché, bouton de connexion, fenêtre du même site : ouverts.
        assert!(!refused(open("https://autre.test/page", false, true, Some(&link))));
        assert!(!refused(open("https://accounts.google.com/o/oauth2", false, true, Some(&Click::Control))));
        assert!(!refused(open("https://site.test/aide", true, true, Some(&Click::Other))));
        // Ouverte seule, au clic sur la vidéo, ou en plus du lien touché : refusées.
        assert!(refused(open("https://site.test/aide", true, false, None)));
        assert!(refused(open("https://pub.test/", false, true, Some(&Click::Other))));
        assert!(refused(open("https://pub.test/", false, true, Some(&elsewhere))));
        assert!(refused(open("https://pub.test/", false, true, None)));
        // Fenêtre vide que la page remplira : jugée comme un autre site.
        assert!(refused(open("about:blank", false, true, Some(&Click::Other))));
        assert!(!refused(open("", false, true, Some(&Click::Control))));

        // Les autres niveaux.
        assert!(!is_suspicious(PopupLevel::Ads, &open("https://pub.test/", false, false, None)));
        assert!(is_suspicious(PopupLevel::All, &open("https://site.test/aide", true, true, Some(&Click::Control))));
        assert!(!is_suspicious(PopupLevel::All, &open("https://autre.test/page", false, true, Some(&link))));
    }

    #[test]
    fn click_messages_are_read() {
        assert_eq!(parse_click("link:https://a.test/x"), Click::Link("https://a.test/x".into()));
        assert_eq!(parse_click("control"), Click::Control);
        assert_eq!(parse_click("other"), Click::Other);
        assert!(CLICK_SCRIPT.contains(CLICK_MESSAGE));
    }

    #[test]
    fn extension_windows_are_left_to_webview2() {
        let unlock = "chrome-extension://nngceckbapebfimnlniiiahkandclblb/popup/index.html?uilocation=popout#/lock";
        assert!(is_extension_page(unlock));
        assert!(is_extension_page("CHROME-EXTENSION://abc/page.html"));
        assert!(!is_extension_page("https://accounts.google.com/o/oauth2/auth"));
        assert!(!is_extension_page("chrome-extension:"));
        assert!(!is_extension_page(""));
    }

    #[test]
    fn popups_are_centered_on_the_page_by_default() {
        let place = place(Some((500, 600)), None, 1., PAGE, SCREEN);
        assert_eq!(place, Rect { x: 710, y: 280, width: 500, height: 600 });
        // Sans taille demandée : la taille par défaut.
        let place = super::place(None, Some((-5000, 0)), 1., PAGE, SCREEN);
        assert_eq!((place.width, place.height), DEFAULT_SIZE);
    }

    #[test]
    fn sizes_follow_the_screen_scale() {
        let screen = Rect { x: 0, y: 0, width: 2880, height: 1560 };
        let page = Rect { x: 0, y: 180, width: 2880, height: 1380 };
        let place = place(Some((500, 600)), None, 1.5, page, screen);
        assert_eq!((place.width, place.height), (750, 900));
        assert_eq!((place.x, place.y), (1065, 420));
    }

    #[test]
    fn a_requested_position_is_kept_only_on_screen() {
        let kept = place(Some((400, 500)), Some((100, 50)), 1., PAGE, SCREEN);
        assert_eq!((kept.x, kept.y), (100, 50));
        // Hors de l'écran (ou sur un écran absent) : centrée sur la page.
        let moved = place(Some((400, 500)), Some((1800, 50)), 1., PAGE, SCREEN);
        assert_eq!((moved.x, moved.y), (760, 330));
    }

    #[test]
    fn popups_always_fit_on_the_screen() {
        // Plus grande que l'écran : réduite à l'écran.
        let huge = place(Some((5000, 4000)), None, 1., PAGE, SCREEN);
        assert_eq!(huge, SCREEN);
        // Page sur le bord de l'écran : la popup y est ramenée.
        let page = Rect { x: 1700, y: 900, width: 400, height: 300 };
        let edge = place(Some((500, 600)), None, 1., page, SCREEN);
        assert_eq!((edge.x, edge.y), (1420, 440));
        // Taille ridicule : la taille minimale.
        let tiny = place(Some((10, 10)), None, 1., PAGE, SCREEN);
        assert_eq!((tiny.width, tiny.height), MIN_SIZE);
    }

    #[test]
    fn the_first_title_is_the_requested_domain() {
        assert_eq!(initial_title("https://accounts.google.com/o/oauth2/auth?x=1"), "accounts.google.com");
        assert_eq!(initial_title(""), "TitanFox");
        assert_eq!(initial_title("about:blank"), "TitanFox");
    }
}
