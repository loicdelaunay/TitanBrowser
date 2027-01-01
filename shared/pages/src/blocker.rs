//! Bloqueur de publicités : filtrage réseau avec adblock-rust (le moteur de
//! Brave), alimenté par des listes au format Adblock Plus.
//!
//! Chaque moteur conserve les listes téléchargées dans la base de TitanFox
//! (table `filter_lists`) par sa propre implémentation de [`ListStore`] :
//! Servo impose sa version de SQLite au moteur qui l'embarque.

use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adblock::lists::{FilterSet, ParseOptions, RuleTypes};
use adblock::request::Request;

pub(crate) const BUILTIN_FILTERS: &str = include_str!("../assets/builtin-filters.txt");
/// Durée pendant laquelle une liste en cache est considérée à jour.
const LIST_MAX_AGE: Duration = Duration::from_secs(4 * 24 * 3600);
const LIST_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// Règles compilées : celles des requêtes, et celles des fenêtres (`$popup`),
/// qu'adblock-rust ne connaît pas et qu'il juge donc à part.
pub struct Engine {
    network: adblock::Engine,
    popups: adblock::Engine,
}

/// Cache des listes de filtres téléchargées.
pub trait ListStore {
    /// Texte de la liste et date du téléchargement (secondes Unix).
    fn get(&self, url: &str) -> Option<(String, i64)>;
    fn put(&self, url: &str, body: &str, fetched_at: i64) -> Result<(), String>;
}

/// État du bloqueur, côté thread principal.
#[derive(Default)]
pub struct Blocker {
    enabled: bool,
    engine: Option<Engine>,
    /// Sites où rien n'est bloqué (noms d'hôte, sans « www. »).
    exceptions: Vec<String>,
    /// Incrémenté à chaque changement de configuration : un moteur construit
    /// pour une configuration dépassée est ignoré.
    generation: u64,
}

impl Blocker {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Applique une nouvelle configuration et renvoie sa génération.
    pub fn configure(&mut self, enabled: bool) -> u64 {
        self.enabled = enabled;
        self.generation += 1;
        if !enabled {
            self.engine = None;
        }
        self.generation
    }

    /// Installe un moteur construit par [`spawn_loader`]. Renvoie `false` s'il
    /// correspond à une configuration dépassée.
    pub fn install(&mut self, engine: Engine, generation: u64) -> bool {
        if generation != self.generation || !self.enabled {
            return false;
        }
        self.engine = Some(engine);
        true
    }

    pub fn set_exceptions(&mut self, hosts: Vec<String>) {
        self.exceptions = hosts.into_iter().map(|h| h.trim().trim_start_matches("www.").to_lowercase()).collect();
    }

    /// La page `source_url` est-elle sur un site en exception (le site
    /// lui-même ou un de ses sous-domaines) ?
    pub fn is_excepted(&self, source_url: &str) -> bool {
        let Some(host) = url::Url::parse(source_url).ok().and_then(|u| u.host_str().map(str::to_lowercase)) else {
            return false;
        };
        self.exceptions
            .iter()
            .any(|exception| host == *exception || host.ends_with(&format!(".{exception}")))
    }

    /// Fenêtre demandée par la page `opener` (`window.open`, lien
    /// `target=_blank`) vers `url` : à refuser avant même d'ouvrir un onglet
    /// si elle mène à un domaine publicitaire ou de pistage des listes
    /// (règles `$popup` ou ordinaires), ou à un site bloqué (`$document`).
    pub fn should_block_popup(&self, url: &str, opener: &str) -> bool {
        if !(url.starts_with("http://") || url.starts_with("https://")) || self.is_excepted(opener) {
            return false;
        }
        self.matches_popup_rule(url, opener)
            || self.should_block(url, opener, "other", "GET")
            || self.should_block_document(url)
    }

    fn matches_popup_rule(&self, url: &str, opener: &str) -> bool {
        let Some(engine) = self.engine.as_ref().filter(|_| self.enabled) else { return false };
        Request::new(url, opener, "other", "GET")
            .is_ok_and(|request| engine.popups.check_network_request(&request).should_block())
    }

    /// Page bloquée en entier (règle `$document`, comme « Bloquer ce site »
    /// ou les listes de sites dangereux).
    pub fn should_block_document(&self, url: &str) -> bool {
        (url.starts_with("http://") || url.starts_with("https://"))
            && !self.is_excepted(url)
            && self.should_block(url, url, "document", "GET")
    }

    /// `source_url` : URL de la page qui émet la requête ; `kind` : type de
    /// ressource au sens des listes de filtres (voir [`request_type`]).
    pub fn should_block(&self, url: &str, source_url: &str, kind: &str, method: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(engine) = &self.engine else { return false };
        match Request::new(url, source_url, kind, method) {
            Ok(request) => engine.network.check_network_request(&request).should_block(),
            Err(_) => false,
        }
    }
}

/// Nombre de règles réseau d'une liste (hors commentaires, en-têtes et règles
/// cosmétiques).
pub fn count_network_rules(list: &str) -> u32 {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('!') && !line.starts_with('['))
        .filter(|line| !["##", "#@#", "#?#", "#$#", "#%#"].iter().any(|m| line.contains(m)))
        .count() as u32
}

/// Construit le moteur de filtrage hors du thread principal et le confie à
/// `on_ready`, avec son nombre de règles.
///
/// Deux passes : d'abord les règles intégrées et les listes déjà en cache
/// (résultat immédiat), puis, si des listes manquent ou sont périmées, un
/// téléchargement suivi d'une reconstruction. Sans cache (`open_store`
/// renvoie `None`), les listes sont téléchargées à chaque démarrage.
pub fn spawn_loader<S: ListStore>(
    open_store: impl FnOnce() -> Option<S> + Send + 'static,
    list_urls: Vec<String>,
    user_filters: String,
    on_ready: impl Fn(Engine, u32) + Send + 'static,
) {
    spawn_loader_with_lists(open_store, list_urls, user_filters, move |engine, rules, _| on_ready(engine, rules));
}

/// Comme [`spawn_loader`], mais `on_ready` reçoit aussi, sur le même thread,
/// le texte des listes chargées suivi des filtres de l'utilisateur (le
/// bloqueur intégré au moteur de WebView2 les convertit à son tour).
pub fn spawn_loader_with_lists<S: ListStore>(
    open_store: impl FnOnce() -> Option<S> + Send + 'static,
    list_urls: Vec<String>,
    user_filters: String,
    on_ready: impl Fn(Engine, u32, &[&str]) + Send + 'static,
) {
    let spawned = thread::Builder::new().name("titanfox-adblock".into()).spawn(move || {
        let cache = open_store();
        let send = |lists: &[Option<String>]| {
            let texts: Vec<&str> = lists.iter().flatten().map(String::as_str).chain([user_filters.as_str()]).collect();
            let (engine, rules) = build(texts.iter().copied());
            on_ready(engine, rules, &texts);
        };

        let now = unix_now();
        let mut lists: Vec<Option<String>> = Vec::new();
        let mut stale: Vec<usize> = Vec::new();
        for (index, url) in list_urls.iter().enumerate() {
            let cached = cache.as_ref().and_then(|cache| cache.get(url));
            let fresh = cached.as_ref().is_some_and(|(_, fetched_at)| {
                now.saturating_sub(*fetched_at) < LIST_MAX_AGE.as_secs() as i64
            });
            if !fresh {
                stale.push(index);
            }
            lists.push(cached.map(|(body, _)| body));
        }
        send(&lists);

        if stale.is_empty() {
            return;
        }
        let mut changed = false;
        for index in stale {
            let url = &list_urls[index];
            match download(url) {
                Ok(text) => {
                    if let Some(cache) = &cache
                        && let Err(error) = cache.put(url, &text, unix_now())
                    {
                        eprintln!("titanfox : liste {url} non mise en cache : {error}");
                    }
                    lists[index] = Some(text);
                    changed = true;
                },
                Err(error) => eprintln!("titanfox : liste {url} non téléchargée : {error}"),
            }
        }
        if changed {
            send(&lists);
        }
    });
    if let Err(error) = spawned {
        eprintln!("titanfox : thread du bloqueur non démarré : {error}");
    }
}

/// Page affichée à la place d'un site bloqué (règle `$document` : « Bloquer
/// ce site » ou liste de sites dangereux).
pub fn blocked_page_html(url: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
    let host: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).collect();
    format!(
        r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Site bloqué</title><style>
:root{{color-scheme:light dark;font-family:system-ui,sans-serif}}
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:Canvas;color:CanvasText}}
main{{max-width:520px;padding:32px;text-align:center}}
h1{{font-size:24px;margin:16px 0 8px}}p{{opacity:.75;line-height:1.5}}
.icon{{font-size:48px}}button{{margin-top:16px;padding:10px 22px;border-radius:20px;border:0;font:inherit;background:#6750a4;color:#fff;cursor:pointer}}
</style></head><body><main><div class="icon">🛡️</div><h1>{host} est bloqué</h1>
<p>Ce site est dans vos filtres (« Bloquer ce site ») ou dans une liste de sites dangereux du bloqueur de TitanFox.
Pour le débloquer : Réglages › Confidentialité › Bloqueur de publicités.</p>
<button onclick="history.length>1?history.back():window.close()">Retour</button></main></body></html>"#
    )
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Compile les règles intégrées et les listes données.
pub fn build<'a>(lists: impl Iterator<Item = &'a str>) -> (Engine, u32) {
    let options = ParseOptions { rule_types: RuleTypes::NetworkOnly, ..ParseOptions::default() };
    let mut set = FilterSet::new(false);
    let mut popups = FilterSet::new(false);
    let mut rules = count_network_rules(BUILTIN_FILTERS);
    set.add_filter_list(BUILTIN_FILTERS.to_owned(), options);
    for list in lists {
        rules += count_network_rules(list);
        set.add_filter_list(list.to_owned(), options);
        popups.add_filter_list(list.lines().filter_map(popup_rule).collect::<Vec<_>>().join("\n"), options);
    }
    let engine = Engine {
        network: adblock::Engine::new_with_filter_set(set),
        popups: adblock::Engine::new_with_filter_set(popups),
    };
    (engine, rules)
}

/// Règle de fenêtre (`$popup`, ou `$all`) réécrite en règle ordinaire, pour le
/// moteur qui ne juge que les fenêtres ; `None` pour toute autre règle.
fn popup_rule(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with('!') || line.contains("##") || line.contains("#@#") {
        return None;
    }
    let (pattern, options) = line.rsplit_once('$')?;
    let mut popup = false;
    let mut kept = Vec::new();
    for option in options.split(',') {
        match option {
            "popup" | "all" => popup = true,
            // Autres types visés par la même règle : sans objet ici.
            "document" | "doc" | "subdocument" | "frame" | "script" | "image" | "xmlhttprequest" | "xhr" | "other"
            | "media" | "stylesheet" | "css" | "font" | "object" | "ping" | "websocket" => {},
            "third-party" | "3p" | "~third-party" | "first-party" | "1p" | "important" | "match-case" => kept.push(option),
            _ if option.starts_with("domain=") || option.starts_with("from=") => kept.push(option),
            // Option inconnue : la règle ferait autre chose que prévu.
            _ => return None,
        }
    }
    // Un motif vide viserait toutes les fenêtres du web.
    if !popup || (pattern.trim_start_matches("@@").trim_matches('*').is_empty() && !options.contains("domain=")) {
        return None;
    }
    Some(if kept.is_empty() { pattern.to_owned() } else { format!("{pattern}${}", kept.join(",")) })
}

fn download(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("seules les URL https sont acceptées".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(45)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let text = response
        .body_mut()
        .with_config()
        .limit(LIST_MAX_BYTES)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    // Une page d'erreur HTML ou un fichier vide ne doit pas remplacer le cache.
    if count_network_rules(&text) == 0 || text.trim_start().starts_with('<') {
        return Err("la réponse n'est pas une liste de filtres".into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocker(lists: &[&str]) -> Blocker {
        let mut blocker = Blocker::default();
        let generation = blocker.configure(true);
        let (engine, _) = build(lists.iter().copied());
        assert!(blocker.install(engine, generation));
        blocker
    }

    #[test]
    fn builtin_rules_block_known_ad_hosts() {
        let b = blocker(&[]);
        assert!(b.should_block(
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://example.org/",
            "script",
            "GET",
        ));
        assert!(!b.should_block(
            "https://example.org/app.js",
            "https://example.org/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn third_party_option_is_respected() {
        let b = blocker(&[]);
        let url = "https://www.taboola.com/widget.js";
        assert!(b.should_block(url, "https://news.example/", "script", "GET"));
        assert!(!b.should_block(url, "https://www.taboola.com/", "script", "GET"));
    }

    #[test]
    fn extra_lists_and_exceptions() {
        let b = blocker(&["||ads.example^\n@@||ads.example/allowed.js\nexample.org##.banner\n"]);
        assert!(b.should_block("https://ads.example/a.js", "https://site.test/", "script", "GET"));
        assert!(!b.should_block(
            "https://ads.example/allowed.js",
            "https://site.test/",
            "script",
            "GET"
        ));
    }

    #[test]
    fn disabled_or_outdated_engine_blocks_nothing() {
        let mut b = blocker(&[]);
        let url = "https://doubleclick.net/x.js";
        b.configure(false);
        assert!(!b.should_block(url, "https://example.org/", "script", "GET"));

        let stale_generation = b.configure(true);
        b.configure(true);
        let (engine, _) = build(std::iter::empty());
        assert!(!b.install(engine, stale_generation));
        assert!(!b.should_block(url, "https://example.org/", "script", "GET"));
    }

    #[test]
    fn exceptions_cover_the_site_and_its_subdomains() {
        let mut b = blocker(&[]);
        b.set_exceptions(vec!["www.Example.org".into()]);
        assert!(b.is_excepted("https://example.org/page"));
        assert!(b.is_excepted("https://news.example.org/"));
        assert!(!b.is_excepted("https://badexample.org/"));
        assert!(!b.is_excepted("about:blank"));
    }

    #[test]
    fn popups_to_ad_domains_and_blocked_sites_are_refused() {
        let mut b = blocker(&["||popunder.example^\n||bloque.example^$document\n"]);
        let opener = "https://site.test/article";
        assert!(b.should_block_popup("https://popunder.example/go?id=1", opener));
        assert!(b.should_block_popup("https://www.bloque.example/", opener));
        assert!(!b.should_block_popup("https://accounts.google.com/o/oauth2/auth", opener));
        // Fenêtre vide, écrite par la page : on ne peut pas juger.
        assert!(!b.should_block_popup("about:blank", opener));
        // Site sans blocage : ses fenêtres passent.
        b.set_exceptions(vec!["site.test".into()]);
        assert!(!b.should_block_popup("https://popunder.example/go", opener));
    }

    #[test]
    fn popup_rules_of_the_lists_only_judge_windows() {
        let b = blocker(&["||fenetre.example^$popup\n||tierce.example^$popup,third-party\n||ici.example^$popup,domain=site.test\n\
                           ||large.example^$popup\n@@||large.example/ok$popup\n||inconnue.example^$popup,removeparam=x\n"]);
        let opener = "https://site.test/";
        assert!(b.should_block_popup("https://www.fenetre.example/go", opener));
        assert!(b.should_block_popup("https://tierce.example/", opener));
        assert!(!b.should_block_popup("https://tierce.example/", "https://tierce.example/accueil"));
        assert!(b.should_block_popup("https://ici.example/", opener));
        assert!(!b.should_block_popup("https://ici.example/", "https://autre.test/"));
        assert!(b.should_block_popup("https://large.example/pub", opener));
        assert!(!b.should_block_popup("https://large.example/ok", opener));
        assert!(!b.should_block_popup("https://inconnue.example/", opener));
        // Ni les requêtes, ni les pages visitées directement.
        assert!(!b.should_block("https://fenetre.example/a.js", opener, "script", "GET"));
        assert!(!b.should_block_document("https://fenetre.example/"));
    }

    #[test]
    fn popup_rules_without_a_target_are_ignored() {
        assert_eq!(popup_rule("$popup,third-party"), None);
        assert_eq!(popup_rule("*$popup"), None);
        assert_eq!(popup_rule("||a.test^$script"), None);
        assert_eq!(popup_rule("$popup,domain=a.test").as_deref(), Some("$domain=a.test"));
        assert_eq!(popup_rule("||a.test^$document,popup").as_deref(), Some("||a.test^"));
    }

    #[test]
    fn one_page_can_be_blocked_without_its_site() {
        let b = blocker(&["|https://site.test/a?b=1|$document\n"]);
        assert!(b.should_block_document("https://site.test/a?b=1"));
        assert!(!b.should_block_document("https://site.test/a?b=12"));
        assert!(!b.should_block_document("https://site.test/"));
    }

    #[test]
    fn blocked_sites_are_refused_as_pages_only() {
        let b = blocker(&["||bloque.example^$document\n"]);
        assert!(b.should_block_document("https://bloque.example/page"));
        assert!(!b.should_block_document("https://autre.example/"));
        // La règle `$document` ne vise pas les ressources du site.
        assert!(!b.should_block("https://bloque.example/a.js", "https://autre.example/", "script", "GET"));
    }

    #[test]
    fn counts_only_network_rules() {
        let list = "[Adblock Plus 2.0]\n! comment\n\n||a.test^\nexample.org##.ad\n@@||b.test^\n";
        assert_eq!(count_network_rules(list), 2);
    }

}
