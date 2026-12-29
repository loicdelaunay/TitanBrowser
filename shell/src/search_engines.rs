//! Moteurs de recherche : les cinq livrés avec TitanFox et ceux que
//! l'utilisateur ajoute, avec leur mot-clé (« @ddg gpui » cherche « gpui »
//! avec DuckDuckGo, quel que soit le moteur par défaut).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::settings::{SearchEngine, Settings};

/// Ce que l'adresse d'un moteur remplace par la recherche.
pub const PLACEHOLDER: &str = "%s";

/// Moteur ajouté par l'utilisateur.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CustomEngine {
    pub id: u64,
    pub name: String,
    /// Adresse, où « %s » est la recherche.
    pub url: String,
    pub keyword: String,
}

/// Réglages des moteurs, à part de `search_engine` : une version plus ancienne
/// les ignore et garde le dernier moteur intégré choisi.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SearchSettings {
    pub engines: Vec<CustomEngine>,
    /// Moteur ajouté utilisé par défaut (`None` : `Settings::search_engine`).
    pub default: Option<u64>,
    /// Mots-clés changés des moteurs intégrés, par nom (vide : aucun).
    pub keywords: BTreeMap<String, String>,
}

/// Un moteur, intégré ou ajouté.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EngineId {
    BuiltIn(SearchEngine),
    Custom(u64),
}

/// Moteur prêt à servir.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Engine {
    pub id: EngineId,
    pub name: String,
    pub url: String,
    /// En minuscules ; vide : aucun.
    pub keyword: String,
    /// Adresse des suggestions, pour les moteurs qui en ont.
    pub suggest: Option<&'static str>,
}

impl Engine {
    /// Adresse de la recherche de `text`.
    pub fn search_url(&self, text: &str) -> String {
        let query: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
        // Dans le chemin d'une adresse, « + » est un vrai plus.
        let path = query.replace('+', "%20");
        let start_of_query = self.url.find('?').unwrap_or(self.url.len());
        let (before, after) = self.url.split_at(start_of_query);
        format!("{}{}", before.replace(PLACEHOLDER, &path), after.replace(PLACEHOLDER, &query))
    }
}

/// Mot-clé d'origine des moteurs intégrés. Le « @ » évite qu'une recherche
/// ordinaire en commence par un (« brave new world »).
fn default_keyword(engine: SearchEngine) -> &'static str {
    match engine {
        SearchEngine::DuckDuckGo => "@ddg",
        SearchEngine::Qwant => "@qwant",
        SearchEngine::Brave => "@brave",
        SearchEngine::Google => "@google",
        SearchEngine::Bing => "@bing",
    }
}

/// Les moteurs à disposition ; toujours au moins les intégrés.
#[derive(Clone, Debug, PartialEq)]
pub struct Engines {
    list: Vec<Engine>,
    default: usize,
}

/// Recherche demandée : le moteur, le texte, et si un mot-clé l'a choisi.
pub struct Picked<'a> {
    pub engine: &'a Engine,
    pub text: &'a str,
    pub by_keyword: bool,
}

impl Engines {
    pub fn new(chosen: SearchEngine, custom: &SearchSettings) -> Self {
        let mut list: Vec<Engine> = SearchEngine::ALL
            .iter()
            .map(|&(engine, name)| Engine {
                id: EngineId::BuiltIn(engine),
                name: name.to_owned(),
                url: format!("{}{PLACEHOLDER}", engine.query_prefix()),
                keyword: custom.keywords.get(name).map_or(default_keyword(engine), String::as_str).to_lowercase(),
                suggest: Some(engine.suggest_prefix()),
            })
            .collect();
        // Adresse revérifiée : le fichier a pu être modifié à la main, ou reçu.
        list.extend(custom.engines.iter().filter(|engine| check_url(&engine.url).is_ok()).map(|engine| Engine {
            id: EngineId::Custom(engine.id),
            name: engine.name.clone(),
            url: engine.url.clone(),
            keyword: engine.keyword.to_lowercase(),
            suggest: None,
        }));
        let position = |id| list.iter().position(|engine| engine.id == id);
        let default = custom
            .default
            .and_then(|id| position(EngineId::Custom(id)))
            .or_else(|| position(EngineId::BuiltIn(chosen)))
            .unwrap_or(0);
        Self { list, default }
    }

    pub fn default(&self) -> &Engine {
        &self.list[self.default]
    }

    pub fn iter(&self) -> impl Iterator<Item = &Engine> {
        self.list.iter()
    }

    /// « mot-clé texte » : le moteur de ce mot-clé ; sinon, celui par défaut.
    pub fn pick<'a>(&'a self, input: &'a str) -> Picked<'a> {
        let input = input.trim();
        if let Some((word, rest)) = input.split_once(char::is_whitespace)
            && let Some(engine) = self.with_keyword(word)
        {
            return Picked { engine, text: rest.trim_start(), by_keyword: true };
        }
        Picked { engine: self.default(), text: input, by_keyword: false }
    }

    fn with_keyword(&self, word: &str) -> Option<&Engine> {
        let word = word.to_lowercase();
        self.list.iter().find(|engine| !engine.keyword.is_empty() && engine.keyword == word)
    }
}

impl Settings {
    pub fn engines(&self) -> Engines {
        Engines::new(self.search_engine, &self.custom_search)
    }

    /// Choisit le moteur par défaut.
    pub fn set_default_engine(&mut self, id: EngineId) {
        match id {
            EngineId::BuiltIn(engine) => {
                self.search_engine = engine;
                self.custom_search.default = None;
            },
            EngineId::Custom(id) => self.custom_search.default = Some(id),
        }
    }

    pub fn remove_engine(&mut self, id: u64) {
        self.custom_search.engines.retain(|engine| engine.id != id);
        if self.custom_search.default == Some(id) {
            self.custom_search.default = None;
        }
    }

    /// Ajoute (`id` absent) ou modifie un moteur, après vérification. Pour un
    /// moteur intégré, seul le mot-clé compte.
    pub fn save_engine(&mut self, id: Option<EngineId>, name: &str, url: &str, keyword: &str) -> Result<(), &'static str> {
        let keyword = keyword.trim().to_lowercase();
        if keyword.contains(char::is_whitespace) {
            return Err("Le mot-clé ne peut pas contenir d'espace.");
        }
        if !keyword.is_empty() && self.engines().iter().any(|engine| Some(engine.id) != id && engine.keyword == keyword) {
            return Err("Ce mot-clé sert déjà à un autre moteur.");
        }
        let custom = &mut self.custom_search;
        if let Some(EngineId::BuiltIn(engine)) = id {
            if keyword == default_keyword(engine) {
                custom.keywords.remove(engine.name());
            } else {
                custom.keywords.insert(engine.name().to_owned(), keyword);
            }
            return Ok(());
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("Donnez un nom à ce moteur.");
        }
        let url = check_url(url)?;
        let edited = match id {
            Some(EngineId::Custom(id)) => id,
            _ => custom.engines.iter().map(|engine| engine.id).max().unwrap_or(0) + 1,
        };
        let engine = CustomEngine { id: edited, name: name.to_owned(), url, keyword };
        match custom.engines.iter_mut().find(|known| known.id == edited) {
            Some(known) => *known = engine,
            None => custom.engines.push(engine),
        }
        Ok(())
    }
}

/// Adresse d'un moteur, vérifiée : « https:// » (ajouté s'il manque), ou
/// « http:// » sur le réseau local seulement, et « %s » après le nom du site.
pub fn check_url(input: &str) -> Result<String, &'static str> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Donnez l'adresse de recherche du moteur.");
    }
    if !input.contains(PLACEHOLDER) {
        return Err("L'adresse doit contenir %s, à la place de la recherche.");
    }
    let address = if input.contains("://") { input.to_owned() } else { format!("https://{input}") };
    if address.contains(char::is_whitespace) {
        return Err("Cette adresse n'est pas valable.");
    }
    // Les deux essais diffèrent si la recherche entre dans le nom du site :
    // elle serait alors envoyée au serveur de noms, en clair.
    let parse = |text: &str| Url::parse(&address.replace(PLACEHOLDER, text)).map_err(|_| "Cette adresse n'est pas valable.");
    let (first, second) = (parse("a")?, parse("b")?);
    if first.host() != second.host() || first.port() != second.port() || !first.username().is_empty() || first.password().is_some() {
        return Err("%s doit venir après le nom du site.");
    }
    match first.scheme() {
        "https" if first.host().is_some() => Ok(address),
        "http" if is_local(&first) => Ok(address),
        "http" => Err("Seul un moteur du réseau local peut se passer de https."),
        _ => Err("L'adresse doit commencer par https://."),
    }
}

/// Machine de l'utilisateur ou de son réseau.
fn is_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        // Un nom sans point n'existe pas sur Internet.
        Some(Host::Domain(name)) => {
            !name.contains('.') || [".localhost", ".local", ".lan", ".home.arpa", ".internal"].iter().any(|end| name.ends_with(end))
        },
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(name: &str, url: &str, keyword: &str) -> Settings {
        let mut settings = Settings::default();
        settings.save_engine(None, name, url, keyword).unwrap();
        settings
    }

    #[test]
    fn addresses_are_checked() {
        for good in [
            "https://fr.wikipedia.org/w/index.php?search=%s",
            "https://exemple.fr/chercher/%s",
            "http://localhost:8080/search?q=%s",
            "http://192.168.1.4/?q=%s",
            "http://searx.local/?q=%s",
            "http://nas/?q=%s",
            "https://exemple.fr/#q=%s",
        ] {
            assert_eq!(check_url(good).as_deref(), Ok(good));
        }
        assert_eq!(check_url(" exemple.fr/?q=%s ").as_deref(), Ok("https://exemple.fr/?q=%s"));
        for bad in [
            "",
            "https://exemple.fr/",
            "http://exemple.fr/?q=%s",
            "https://%s.exemple.fr/",
            "https://exemple.fr:%s/",
            "https://moi:secret@exemple.fr/?q=%s",
            "javascript:alert('%s')",
            "file:///C:/%s",
            "ftp://exemple.fr/%s",
            "https://exemple.fr/a b?q=%s",
            "%s",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn searches_are_encoded_for_their_place_in_the_address() {
        let settings = with("Test", "https://exemple.fr/a/%s?q=%s&x=1", "t");
        let engines = settings.engines();
        let picked = engines.pick("t café & thé");
        assert_eq!(picked.engine.search_url(picked.text), "https://exemple.fr/a/caf%C3%A9%20%26%20th%C3%A9?q=caf%C3%A9+%26+th%C3%A9&x=1");
    }

    #[test]
    fn keywords_choose_the_engine() {
        let settings = with("Wikipédia", "https://fr.wikipedia.org/w/index.php?search=%s", "W");
        let engines = settings.engines();
        let name = |input| {
            let picked = engines.pick(input);
            (picked.engine.name.clone(), picked.text.to_owned(), picked.by_keyword)
        };
        assert_eq!(name("w  rust"), ("Wikipédia".into(), "rust".into(), true));
        assert_eq!(name("@Google  météo"), ("Google".into(), "météo".into(), true));
        assert_eq!(name("w"), ("DuckDuckGo".into(), "w".into(), false), "mot-clé seul : une recherche");
        assert_eq!(name("google maps"), ("DuckDuckGo".into(), "google maps".into(), false));
    }

    #[test]
    fn engines_are_added_edited_and_removed() {
        let mut settings = with("Un", "https://un.fr/?q=%s", "u");
        settings.save_engine(None, "Deux", "deux.fr/?q=%s", "").unwrap();
        assert!(settings.save_engine(None, "Trois", "https://trois.fr/?q=%s", "U").is_err(), "mot-clé déjà pris");
        assert!(settings.save_engine(None, " ", "https://trois.fr/?q=%s", "").is_err());
        assert!(settings.save_engine(None, "Trois", "https://trois.fr/?q=%s", "a b").is_err());
        settings.save_engine(Some(EngineId::Custom(1)), "Un bis", "https://un.fr/?q=%s", "u").unwrap();
        settings.set_default_engine(EngineId::Custom(1));
        assert_eq!(settings.engines().default().name, "Un bis");
        settings.remove_engine(1);
        assert_eq!(settings.engines().default().name, "DuckDuckGo", "retour au moteur intégré");
        assert_eq!(settings.custom_search.engines.len(), 1);
    }

    #[test]
    fn built_in_engines_only_change_their_keyword() {
        let mut settings = Settings::default();
        let google = EngineId::BuiltIn(SearchEngine::Google);
        settings.save_engine(Some(google), "ignoré", "ignoré", "g").unwrap();
        assert_eq!(settings.engines().pick("g chat").engine.id, google);
        assert!(!settings.engines().pick("@google chat").by_keyword);
        settings.save_engine(Some(google), "", "", "@google").unwrap();
        assert!(settings.custom_search.keywords.is_empty(), "mot-clé d'origine : rien à retenir");
        settings.save_engine(Some(google), "", "", "").unwrap();
        assert!(!settings.engines().pick("@google chat").by_keyword, "mot-clé retiré");
    }

    #[test]
    fn broken_or_missing_settings_leave_the_built_in_engines() {
        let settings: Settings = serde_json::from_str(r#"{"search_engine":"qwant","custom_search":{"default":7,"engines":[{"id":7,"name":"X","url":"javascript:%s"}]}}"#).unwrap();
        assert_eq!(settings.engines().default().name, "Qwant");
        assert_eq!(settings.engines().iter().count(), 5);
        // Une version plus ancienne lit toujours le moteur intégré choisi en dernier.
        let mut settings = with("Un", "https://un.fr/?q=%s", "u");
        settings.search_engine = SearchEngine::Qwant;
        settings.set_default_engine(EngineId::Custom(1));
        assert_eq!(serde_json::to_value(&settings).unwrap()["search_engine"], "qwant");
    }
}
