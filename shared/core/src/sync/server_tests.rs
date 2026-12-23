//! Essais de bout en bout contre un vrai serveur `titanfox-sync`, lancés
//! seulement si `TITANFOX_SYNC_TEST_SERVER` donne son adresse (inscription
//! ouverte), par exemple :
//!
//! ```text
//! TITANFOX_SYNC_TEST_SERVER=http://127.0.0.1:8787 cargo test -p titanfox sync::server_tests
//! ```

use std::time::Duration;

use futures::StreamExt;

use super::account;
use super::api::{self, RecordWrite};
use super::crypto::RecordKeys;
use super::live::{Live, LiveEvent};

fn server() -> Option<String> {
    std::env::var("TITANFOX_SYNC_TEST_SERVER").ok()
}

fn unique_login() -> String {
    format!("essai-{}@exemple.fr", super::crypto::random::<6>().iter().map(|b| format!("{b:02x}")).collect::<String>())
}

#[test]
fn accounts_records_and_live_against_a_real_server() {
    let Some(server) = server() else {
        eprintln!("TITANFOX_SYNC_TEST_SERVER absent : essai ignoré");
        return;
    };
    let login = unique_login();

    // Création, puis connexion d'un second appareil : même clé maîtresse.
    let (desktop, recovery) = account::register(&server, &login, "mot de passe solide", None, "PC du bureau").unwrap();
    let laptop = account::login(&server, &login, "mot de passe solide", "Portable", None).unwrap();
    assert_eq!(desktop.master, laptop.master);
    assert_ne!(desktop.device_id, laptop.device_id);
    let wrong = account::login(&server, &login, "mauvais mot de passe", "Tablette", None).unwrap_err();
    assert_eq!(api::error_code(&wrong), Some("unauthorized"));

    // Temps réel : le portable entend l'écriture du PC.
    let (sender, mut receiver) = futures::channel::mpsc::unbounded();
    let live = Live::start(laptop.api().unwrap().live_url(), laptop.token.clone(), sender);
    let first = futures::executor::block_on(async { receiver.next().await }).unwrap();
    assert_eq!(first, LiveEvent::Connected(0));

    let keys = RecordKeys::new(&desktop.master_key().unwrap());
    let id = keys.record_id("history", "https://exemple.fr/");
    let payload = keys.seal("history", &id, br#"{"url":"https://exemple.fr/","title":"Exemple"}"#);
    let written = desktop
        .api()
        .unwrap()
        .write(&[RecordWrite { collection: "history".into(), id: id.clone(), payload: Some(payload), if_revision: None }])
        .unwrap();
    assert_eq!(written.results[0].status, "ok");

    let changed = futures::executor::block_on(async { receiver.next().await }).unwrap();
    assert_eq!(changed, LiveEvent::Changed { revision: written.revision, device: Some(desktop.device_id.clone()) });
    drop(live);

    // Le portable relit et déchiffre avec sa propre copie de la clé.
    let page = laptop.api().unwrap().records(0, 100).unwrap();
    let record = page.records.iter().find(|r| r.id == id).unwrap();
    let laptop_keys = RecordKeys::new(&laptop.master_key().unwrap());
    let plain = laptop_keys.open("history", &id, record.payload.as_deref().unwrap()).unwrap();
    assert!(String::from_utf8(plain).unwrap().contains("Exemple"));

    // Mot de passe oublié : la clé de secours garde les données.
    let recovered = account::recover(&server, &login, &recovery.display(), "nouveau mot de passe", "Nouveau PC").unwrap();
    assert_eq!(recovered.master, desktop.master);
    assert!(desktop.api().unwrap().account().is_err(), "les autres appareils sont déconnectés");
    assert!(recovered.api().unwrap().records(0, 10).unwrap().records.iter().any(|r| r.id == id));

    account::delete_account(&recovered, "nouveau mot de passe").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert!(account::login(&server, &login, "nouveau mot de passe", "PC", None).is_err());
}

mod devices {
    use std::path::PathBuf;

    use super::*;
    use std::sync::{Arc, Mutex};

    use crate::store::Store;
    use crate::sync::account::Credentials;
    use crate::sync::data::{self, PasswordItem, SharedSettings, TabEntry, TabSet};
    use crate::sync::{SyncSettings, TabsSync};

    /// Réglages partagés d'un appareil simulé.
    #[derive(Default)]
    struct Settings(Mutex<serde_json::Value>);

    impl SharedSettings for Settings {
        fn read(&self) -> anyhow::Result<serde_json::Value> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn write(&self, shared: &serde_json::Value) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = shared.clone();
            Ok(())
        }
    }
    use crate::sync::engine::{self, Effect, Input, LocalTab, MirrorState, Outgoing, Output};

    /// Un appareil simulé : son profil, sa base et sa connexion.
    struct Device {
        dir: PathBuf,
        shared: Arc<Settings>,
        credentials: Credentials,
        settings: SyncSettings,
        mirror: MirrorState,
        tabs: Option<TabSet>,
        mirror_tabs: Option<Vec<LocalTab>>,
        extensions: Option<Arc<Extensions>>,
        passwords: Option<Arc<Passwords>>,
    }

    /// Extensions simulées d'un ordinateur.
    #[derive(Default)]
    struct Extensions(std::sync::Mutex<Vec<crate::sync::data::ExtensionItem>>);

    impl crate::sync::data::ExtensionHost for Extensions {
        fn list(&self) -> anyhow::Result<Vec<crate::sync::data::ExtensionItem>> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn apply(&self, item: &crate::sync::data::ExtensionItem) -> anyhow::Result<crate::sync::data::ExtensionItem> {
            let mut list = self.0.lock().unwrap();
            // Sans réglages reçus, ceux d'ici restent (comme sur ordinateur).
            let mut item = item.clone();
            if item.settings.is_none() {
                item.settings = list.iter().find(|e| e.id == item.id).and_then(|e| e.settings.clone());
            }
            list.retain(|e| e.id != item.id);
            list.push(item.clone());
            Ok(item)
        }

        fn remove(&self, id: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().retain(|e| e.id != id);
            Ok(())
        }
    }

    /// Coffre de mots de passe simulé : identifiants et dates de suppression.
    #[derive(Default)]
    struct Passwords(Mutex<Vec<PasswordItem>>, Mutex<Vec<(String, i64)>>, String);

    impl crate::sync::data::PasswordHost for Passwords {
        fn name(&self) -> String {
            format!("coffre {}", self.2)
        }

        fn list(&self) -> anyhow::Result<Vec<PasswordItem>> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn apply(&self, item: &PasswordItem) -> anyhow::Result<()> {
            let mut list = self.0.lock().unwrap();
            let local = list.iter().find(|p| p.natural() == item.natural()).map(|p| p.modified);
            let deleted = self.1.lock().unwrap().iter().find(|(natural, _)| *natural == item.natural()).map(|(_, at)| *at);
            if data::takes_incoming(item.modified, local, deleted) {
                list.retain(|p| p.natural() != item.natural());
                list.push(item.clone());
            }
            Ok(())
        }

        fn remove(&self, item: &PasswordItem) -> anyhow::Result<()> {
            self.0.lock().unwrap().retain(|p| p.natural() != item.natural());
            Ok(())
        }
    }

    impl Device {
        fn new(name: &str, credentials: Credentials) -> Self {
            let dir = std::env::temp_dir().join(format!("titanfox-sync-device-{name}-{}", super::unique_login()));
            std::fs::create_dir_all(&dir).unwrap();
            Self {
                dir,
                shared: Arc::new(Settings::default()),
                credentials,
                settings: SyncSettings::default(),
                mirror: MirrorState::default(),
                tabs: None,
                mirror_tabs: None,
                extensions: None,
                passwords: None,
            }
        }

        fn store(&self) -> Store {
            Store::open(&self.dir.join("titanfox.db")).unwrap()
        }

        fn sync(&mut self, pending: Vec<Outgoing>) -> Output {
            let output = engine::run(Input {
                database: self.dir.join("titanfox.db"),
                shared_settings: self.shared.clone(),
                extensions: self.extensions.clone().map(|e| e as Arc<dyn crate::sync::data::ExtensionHost>),
                passwords: self.passwords.clone().map(|p| p as Arc<dyn crate::sync::data::PasswordHost>),
                credentials: self.credentials.clone(),
                settings: self.settings.clone(),
                device_name: "Essai".into(),
                tabs: self.tabs.clone(),
                mirror_tabs: self.mirror_tabs.clone(),
                mirror: self.mirror.clone(),
                pending,
                full: false,
                now: 1_700_000_000_000,
            })
            .unwrap();
            self.mirror = output.mirror.clone();
            output
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn tabs(urls: &[&str]) -> TabSet {
        TabSet {
            tabs: urls.iter().map(|url| TabEntry { url: (*url).into(), title: (*url).into(), ..TabEntry::default() }).collect(),
            ..TabSet::default()
        }
    }

    #[test]
    fn two_devices_converge() {
        let Some(server) = server() else {
            eprintln!("TITANFOX_SYNC_TEST_SERVER absent : essai ignoré");
            return;
        };
        let login = unique_login();
        let (first, _) = account::register(&server, &login, "mot de passe solide", None, "A").unwrap();
        let second = account::login(&server, &login, "mot de passe solide", "B", None).unwrap();
        let mut a = Device::new("a", first);
        let mut b = Device::new("b", second);

        // A : favori, visite, zoom et onglets ouverts.
        {
            let store = a.store();
            store.add_bookmark("https://exemple.fr/", "Exemple", "Barre de favoris", 1).unwrap();
            store.record_visit("https://exemple.fr/article", "Article", 1_700_000_000).unwrap();
            store.set_site_zoom("exemple.fr", Some(1.5)).unwrap();
        }
        a.tabs = Some(tabs(&["https://exemple.fr/a", "https://exemple.fr/b"]));
        assert!(a.sync(vec![]).pushed >= 4);

        // B reçoit tout, et voit les onglets de A.
        let output = b.sync(vec![]);
        assert!(output.effects.contains(&Effect::DataChanged), "{:?}", output.effects);
        {
            let store = b.store();
            assert_eq!(store.all_bookmarks().unwrap()[0].folder, "Barre de favoris");
            assert_eq!(store.history_entry("https://exemple.fr/article").unwrap().unwrap().title, "Article");
            assert_eq!(store.site_zoom("exemple.fr").unwrap(), Some(1.5));
            let remote = store.sync_remotes(data::TABS).unwrap();
            assert_eq!(remote.len(), 1);
            let set: TabSet = serde_json::from_str(&remote[0].3).unwrap();
            assert_eq!(set.tabs.len(), 2);
            assert_eq!(set.device_id, a.credentials.device_id);
            // L'instantané automatique de A est arrivé aussi.
            assert_eq!(store.sync_remotes(data::SNAPSHOTS).unwrap().len(), 1);
        }
        // Rien de neuf : rien à renvoyer.
        assert_eq!(a.sync(vec![]).pushed, 0);

        // A range ses favoris : un dossier entier et un favori changent de
        // place, B retrouve les mêmes dossiers dans le même ordre.
        let order = |device: &Device| -> Vec<String> {
            device.store().all_bookmarks().unwrap().into_iter().map(|b| format!("{}:{}", b.folder, b.title)).collect()
        };
        for (title, folder) in [("Bbox", "Serveurs"), ("NAS 1", "Serveurs/NAS"), ("NAS 2", "Serveurs/NAS"), ("VPS", "Serveurs/VPS")] {
            a.store().add_bookmark(&format!("https://exemple.fr/{}", title.replace(' ', "")), title, folder, 2).unwrap();
        }
        a.sync(vec![]);
        b.sync(vec![]);
        assert_eq!(order(&a), order(&b));
        let id = |title: &str| a.store().all_bookmarks().unwrap().into_iter().find(|b| b.title == title).unwrap().id;
        a.store().move_bookmark_folder("Serveurs/VPS", "Serveurs", Some(id("Bbox"))).unwrap();
        a.store().move_bookmark(id("Bbox"), "Serveurs/NAS", Some(id("NAS 2"))).unwrap();
        a.sync(vec![]);
        assert!(b.sync(vec![]).effects.contains(&Effect::DataChanged));
        assert_eq!(order(&b)[1..], ["Serveurs/VPS:VPS", "Serveurs/NAS:NAS 1", "Serveurs/NAS:Bbox", "Serveurs/NAS:NAS 2"]);
        assert_eq!(order(&a), order(&b));
        // Ce qui vient d'être reçu n'est pas renvoyé.
        assert_eq!(b.sync(vec![]).pushed, 0);
        for title in ["VPS", "NAS 1", "Bbox", "NAS 2"] {
            a.store().remove_bookmark(&format!("https://exemple.fr/{}", title.replace(' ', ""))).unwrap();
        }
        a.sync(vec![]);
        b.sync(vec![]);

        // B retire le favori et envoie un onglet à A.
        b.store().remove_bookmark("https://exemple.fr/").unwrap();
        let command = data::Command {
            target: a.credentials.device_id.clone(),
            action: "open".into(),
            url: "https://exemple.fr/envoye".into(),
            from: b.credentials.device_id.clone(),
            created: 1,
        };
        b.sync(vec![Outgoing {
            collection: data::COMMANDS.into(),
            id: "commande1".into(),
            natural: String::new(),
            json: Some(serde_json::to_string(&command).unwrap()),
        }]);
        let output = a.sync(vec![]);
        assert!(output.effects.contains(&Effect::Open("https://exemple.fr/envoye".into())), "{:?}", output.effects);
        assert!(a.store().all_bookmarks().unwrap().is_empty(), "suppression reçue");
        // La commande exécutée a été retirée : elle ne revient pas.
        assert!(!a.sync(vec![]).effects.iter().any(|e| matches!(e, Effect::Open(_))));

        // Effacer l'historique sur A l'efface sur B.
        a.store().clear_history().unwrap();
        a.sync(vec![]);
        b.sync(vec![]);
        assert!(b.store().history_entry("https://exemple.fr/article").unwrap().is_none());

        // Mode miroir : l'onglet de A s'ouvre sur B, la navigation suit.
        a.settings.tabs = TabsSync::Mirror;
        b.settings.tabs = TabsSync::Mirror;
        a.mirror_tabs = Some(vec![LocalTab { tab_id: 1, url: "https://exemple.fr/miroir".into(), title: "Miroir".into() }]);
        b.mirror_tabs = Some(vec![]);
        a.sync(vec![]);
        let output = b.sync(vec![]);
        let key = output
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::MirrorOpen { key, url } if url == "https://exemple.fr/miroir" => Some(key.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("onglet miroir attendu : {:?}", output.effects));
        b.mirror.keys.insert(key, 50);
        b.mirror_tabs = Some(vec![LocalTab { tab_id: 50, url: "https://exemple.fr/ailleurs".into(), title: "Ailleurs".into() }]);
        b.sync(vec![]);
        let output = a.sync(vec![]);
        assert!(
            output.effects.contains(&Effect::MirrorNavigate { tab_id: 1, url: "https://exemple.fr/ailleurs".into() }),
            "{:?}",
            output.effects
        );
    }

    #[test]
    fn extensions_and_their_settings_travel() {
        let Some(server) = server() else {
            eprintln!("TITANFOX_SYNC_TEST_SERVER absent : essai ignoré");
            return;
        };
        use crate::sync::data::{ExtensionHost, ExtensionItem};
        let login = unique_login();
        let (first, _) = account::register(&server, &login, "mot de passe solide", None, "A").unwrap();
        let second = account::login(&server, &login, "mot de passe solide", "B", None).unwrap();
        let mut a = Device::new("ext-a", first);
        let mut b = Device::new("ext-b", second);
        a.extensions = Some(Arc::new(Extensions::default()));
        b.extensions = Some(Arc::new(Extensions::default()));
        let dark_reader = ExtensionItem {
            id: "eimadpbcbfnmbkopoojfekhnkhdbieeh".into(),
            name: "Dark Reader".into(),
            enabled: true,
            settings: Some(serde_json::json!({ "theme": { "brightness": 90 } })),
        };
        a.extensions.as_ref().unwrap().0.lock().unwrap().push(dark_reader.clone());
        assert!(a.sync(vec![]).pushed >= 1);

        // B l'installe, avec ses réglages.
        let output = b.sync(vec![]);
        assert!(output.effects.contains(&Effect::ExtensionsChanged), "{:?}", output.effects);
        assert_eq!(b.extensions.as_ref().unwrap().list().unwrap(), vec![dark_reader.clone()]);
        // Rien à renvoyer : B a le même état.
        assert_eq!(b.sync(vec![]).pushed, 0);

        // Réglages des extensions désactivés sur B : seule l'extension voyage.
        b.settings.extension_settings = false;
        let changed = ExtensionItem { settings: Some(serde_json::json!({ "theme": { "brightness": 70 } })), ..dark_reader.clone() };
        *a.extensions.as_ref().unwrap().0.lock().unwrap() = vec![changed];
        a.sync(vec![]);
        b.sync(vec![]);
        assert_eq!(b.extensions.as_ref().unwrap().list().unwrap()[0].settings, dark_reader.settings);

        // Désinstallée sur A : retirée sur B.
        a.extensions.as_ref().unwrap().0.lock().unwrap().clear();
        a.sync(vec![]);
        b.sync(vec![]);
        assert!(b.extensions.as_ref().unwrap().list().unwrap().is_empty());
    }

    #[test]
    fn passwords_travel_only_when_asked() {
        let Some(server) = server() else {
            eprintln!("TITANFOX_SYNC_TEST_SERVER absent : essai ignoré");
            return;
        };
        let login = unique_login();
        let (first, _) = account::register(&server, &login, "mot de passe solide", None, "A").unwrap();
        let second = account::login(&server, &login, "mot de passe solide", "B", None).unwrap();
        let mut a = Device::new("mdp-a", first);
        let mut b = Device::new("mdp-b", second);
        a.passwords = Some(Arc::new(Passwords::default()));
        b.passwords = Some(Arc::new(Passwords::default()));
        let vault = |device: &Device| device.passwords.as_ref().unwrap().0.lock().unwrap().clone();
        let item = |password: &str, modified: i64| PasswordItem {
            origin: "https://exemple.fr".into(),
            username: "camille".into(),
            password: password.into(),
            created: 1,
            modified,
            ..PasswordItem::default()
        };
        a.passwords.as_ref().unwrap().0.lock().unwrap().push(item("un", 10));

        // Désactivée par défaut : rien ne part.
        a.sync(vec![]);
        let on_server = |device: &Device| {
            let page = device.credentials.api().unwrap().records(0, 500).unwrap();
            page.records.into_iter().filter(|r| r.collection == data::PASSWORDS).collect::<Vec<_>>()
        };
        assert!(on_server(&a).is_empty());

        // Activée sur A : le serveur n'en voit que du chiffré. B, qui ne l'a
        // pas activée, ne reçoit rien (comme Android).
        a.settings.passwords = true;
        assert!(a.sync(vec![]).pushed >= 1);
        let records = on_server(&a);
        assert_eq!(records.len(), 1);
        let sealed = String::from_utf8_lossy(records[0].payload.as_deref().unwrap()).into_owned();
        assert!(!sealed.contains("camille") && !sealed.contains("exemple.fr"));
        assert_eq!(a.sync(vec![]).pushed, 0, "rien de neuf");
        b.sync(vec![]);
        assert!(vault(&b).is_empty());

        // Activée sur B : tout est relu.
        b.settings.passwords = true;
        let output = b.sync(vec![]);
        assert!(output.effects.contains(&Effect::PasswordsChanged), "{:?}", output.effects);
        assert_eq!(vault(&b), vec![item("un", 10)]);

        // Changé des deux côtés : le plus récent gagne partout.
        *a.passwords.as_ref().unwrap().0.lock().unwrap() = vec![item("ancien", 20)];
        *b.passwords.as_ref().unwrap().0.lock().unwrap() = vec![item("récent", 30)];
        a.sync(vec![]);
        b.sync(vec![]);
        a.sync(vec![]);
        assert_eq!((vault(&a), vault(&b)), (vec![item("récent", 30)], vec![item("récent", 30)]));

        // Supprimé sur B : supprimé sur A.
        b.passwords.as_ref().unwrap().0.lock().unwrap().clear();
        b.sync(vec![]);
        a.sync(vec![]);
        assert!(vault(&a).is_empty());
        assert_eq!(a.sync(vec![]).pushed, 0);

        // Coffre de B recréé vide : A garde les siens, et B les retrouve.
        a.passwords.as_ref().unwrap().0.lock().unwrap().push(item("gardé", 40));
        a.sync(vec![]);
        b.sync(vec![]);
        assert_eq!(vault(&b), vec![item("gardé", 40)]);
        b.passwords = Some(Arc::new(Passwords(Mutex::default(), Mutex::default(), "neuf".into())));
        b.sync(vec![]);
        a.sync(vec![]);
        assert_eq!((vault(&a), vault(&b)), (vec![item("gardé", 40)], vec![item("gardé", 40)]));
    }
}
