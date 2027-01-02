# TitanFox — Documentation technique

> Ce document couvre l'architecture interne, les protocoles, le stockage, la compilation et les choix techniques de **TitanFox**.
> Pour une présentation utilisateur, les captures d'écran, le comparatif et les benchmarks, consultez le [README principal](README.md).

---

## 1. Architecture multi-processus

TitanFox sépare l'interface utilisateur du rendu web en **trois exécutables** installés côte à côte. Le shell GPUI lance un processus moteur par fenêtre et peut basculer à chaud entre **WebView2** (moteur par défaut depuis la v0.4.0) et **Servo** (moteur Rust embarqué).

```mermaid
flowchart LR
    Shell["titanfox.exe\nShell GPUI (Material Design 3)\nOnglets, réglages, SQLite, MCP, téléchargements"]
    WV2["titanfox-webview.exe\nMoteur WebView2 (défaut)\nChromium, extensions Chrome, Privacy Shields, Dark Mode"]
    Servo["titanfox-engine.exe\nMoteur Servo (Rust)\nRendu embarqué, cache SQLite, DevTools"]
    DB[("titanfox.db\nSQLite (schéma v5)")]
    DL["titanfox-downloads\nHTTP segmenté + librqbit"]

    Shell <-->|"TCP 127.0.0.1\nJSON-Lines + jeton"| WV2
    Shell <-->|"TCP 127.0.0.1\nJSON-Lines + jeton"| Servo
    Shell --- DB
    Servo --- DB
    WV2 --- DB
    Shell --- DL
```

### Découpage des crates

| Dossier | Crate / Binaire | Rôle |
| --- | --- | --- |
| `shell/` | `titanfox.exe` | Interface GPUI 0.3 (Material Design 3), gestion des fenêtres, onglets, groupes, panneau latéral, page d'accueil Bento Flow, favoris, historique, mises à jour, serveur MCP. |
| `webview/` | `titanfox-webview.exe` | Hôte **WebView2** (`webview2-com` + `windows`). Gère les onglets WebView2, les panneaux latéraux, les extensions Chrome (`.crx`/`.zip`/décompressées), les scripts de confidentialité et le mode sombre intégré. |
| `engine/` | `titanfox-engine.exe` | Hôte **Servo** (`servo 0.9`). Workspace Cargo séparé (voir ci-dessous), cache HTTP SQLite, défilement lissé, inspecteur DOM/console/réseau, serveur Firefox Remote DevTools. |
| `shared/ipc/` | `titanfox-ipc` | Protocole JSON-Lines sur TCP local (`ShellMsg` / `EngineMsg`), structures de configuration (`PrivacyConfig`, `PerformanceConfig`, `DarkModeConfig`) et variables d'environnement partagées. |
| `shared/host/` | `titanfox-host` | Code commun aux deux moteurs : fenêtre Win32 possédée, gestion des régions d'occlusion (`SetWindowRgn`), bloqueur `adblock-rust`, cache des listes de filtres dans SQLite, raccourcis clavier, classement des liens. |
| `shared/downloads/` | `titanfox-downloads` | Gestionnaire de téléchargements asynchrone (`tokio` + `reqwest` + `librqbit`) : téléchargements HTTP multi-segments avec reprise (`Range`/`Content-Range`), file d'attente, liens `magnet:` et `.torrent`. Sur ordinateur, vidéos et musiques des sites (`media.rs`) avec yt-dlp, ffmpeg et deno, installés à la première utilisation (`tools.rs`, empreintes vérifiées). Quand YouTube exige une connexion, l'utilisateur peut prêter sa session : question posée par le shell (`browser/media_session.rs`), cookies lus par le moteur (`ShellMsg::ReadCookies`), remis à yt-dlp dans un fichier réservé à l'utilisateur et aussitôt effacé (`session.rs`) ; essai complet : `cargo test -p titanfox-downloads --test media -- --ignored`. |
| `shared/passwords/` | `titanfox-passwords` | Gestionnaire de mots de passe : coffre chiffré, choix du site, proposition d'enregistrer, mots de passe forts, CSV. |
| `tools/captures/` | | Captures du README, prises dans la vraie application sous Windows (workflow `Captures`) : une scène par fonction. `version.txt` : exécution de la CI à photographier, vide pour la version publiée ; `scenes.txt` : scènes voulues, vide pour toutes. |
| `tools/icongen/` | `icongen` | Générateur d'icônes multi-résolutions (`.ico`, PNG) à partir de `shell/assets/logo.webp`. |

> **Pourquoi `engine/` est-il un workspace Cargo indépendant ?**
> `gpui 0.3` et `servo 0.9` requièrent des versions incompatibles de la pile ICU4X. Maintenir `engine/Cargo.toml` dans son propre `Cargo.lock` évite tout conflit de résolution tout en partageant `shared/ipc` et `shared/host`.

---

## 2. Protocole IPC & Intégration Windows

### Canal shell ↔ moteur (`shared/ipc`)
- Le shell ouvre un `TcpListener` éphémère sur `127.0.0.1:0` et génère un jeton cryptographique aléatoire (`TITANFOX_IPC_PORT`, `TITANFOX_IPC_TOKEN`).
- Le moteur se connecte immédiatement et s'authentifie avec `EngineMsg::Hello { token }`. Toute connexion sans jeton valide est immédiatement fermée.
- Les échanges suivent un flux NDJSON (un objet JSON sérialisé par ligne) bidirectionnel : création/fermeture/activation d'onglets, navigation, zoom, découpes d'occlusion, événements titre/URL/favicon/couleur de thème, requêtes de permissions, rapports du bloqueur et du mode sombre.
- Le shell transmet également des variables d'environnement dédiées : `TITANFOX_PARENT_WINDOW` (HWND décimal), `TITANFOX_PROFILE_DIR`, `TITANFOX_DATABASE`, `TITANFOX_GPU`, `TITANFOX_PRIVATE`, `TITANFOX_EXTENSIONS`, `TITANFOX_ENGINE_FLAGS`.

### Fenêtre possédée & occlusion (`SetWindowRgn`)
- Les fenêtres de rendu sont des fenêtres winit sans décoration : elles gardent le style d'une fenêtre à barre de titre (Aero Snap), la zone cliente couvrant tout le cadre. Une découpe `SetWindowRgn` coupe le rendu du cadre par DWM : la sous-classe `no_frame` (`shared/host/src/platform.rs`) empêche alors Windows d'y repeindre une barre de titre classique (`WM_NCACTIVATE` sans repeinte, `WM_NCPAINT` et `WM_NCUAHDRAW*` ignorés).
Sous Windows, le rendu web tourne dans une fenêtre sans bordure (`WS_POPUP`) possédée par le HWND du shell GPUI et synchronisée sur le rectangle physique de la zone de contenu (`to_physical` avec mise à l'échelle DPI).

Pour que les éléments flottants du shell GPUI (menus contextuels, panneau Bouclier, panneau Mode sombre, info-bulles, suggestions de la barre d'adresse, panneau latéral en mode *par-dessus*) s'affichent **au-dessus** du contenu WebView2/Servo sans être masqués par la fenêtre enfant native :
- Le shell collecte les rectangles physiques d'occlusion de chaque couche active et envoie `ShellMsg::SetOcclusion(Vec<OcclusionRect>)` au moteur.
- `shared/host/src/platform.rs` soustrait ces rectangles (arrondis via `CreateRoundRectRgn` pour les popups, rectangulaires nets `CreateRectRgn` pour le panneau latéral Overlay) de la région de la fenêtre moteur via `CombineRgn(RGN_DIFF)` + `SetWindowRgn`.

---

## 3. Moteur WebView2 : fiabilité, extensions & performances

### Démarrage à froid & fiabilité SPA (YouTube, etc.)
- L'interception `WebResourceRequested` est filtrée sur `COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT` plutôt que `ALL`, évitant le blocage des Service Workers WebView2 au démarrage à froid (notamment sur YouTube).
- La première navigation d'un onglet est mise en file d'attente jusqu'à l'achèvement asynchrone de `AddScriptToExecuteOnDocumentCreated`, garantissant que les scripts d'initialisation (confidentialité, mode sombre, extraction de couleur) soient actifs dès le premier document.
- Un garde-fou léger surveille les squelettes SPA incomplets au premier chargement après restauration et déclenche une récupération unique si nécessaire.

### Bloqueur intégré au moteur (`shared/pages/src/dnr.rs`, `webview/src/app/native_blocker.rs`)
- Problème : avec `WebResourceRequested`, WebView2 envoie chaque requête de chaque onglet au thread unique du processus moteur et attend la décision de TitanFox. Une page lourde (des centaines de ressources) fait patienter les requêtes des autres onglets, et même les changements d'onglet.
- Mode « Intégré au moteur » (par défaut, réglage *Bloqueur de publicités › Avancé › Moteur du bloqueur*, variable `TITANFOX_ADBLOCK_NATIVE`) : comme uBlock Origin Lite, TitanFox convertit ses listes (règles intégrées, listes actives, « Mes filtres ») en règles `declarativeNetRequest` et les écrit dans une extension Manifest V3 (`<profil>/bloqueur-integre/<empreinte>/`, une version par contenu), installée dans le profil WebView2 par `AddBrowserExtension`. Chromium bloque alors seul ; le moteur ne reçoit plus que les pages (filtre `COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT`), pour les sites bloqués (`$document`, « Bloquer ce site »). Les fenêtres publicitaires restent refusées par adblock-rust avant ouverture.
- Conversion : les règles `||domaine^` aux mêmes options sont regroupées (`requestDomains`) ; exceptions `@@` (priorité supérieure), `$important`, `$domain=`, `$third-party`, types de ressource, `$to=`, `$denyallow=`, `$method=`, `$badfilter`, `@@…$document` (`allowAllRequests`). Ignorés et comptés : expressions régulières, `$csp`, `$removeparam`, `$redirect-rule`, domaines génériques `exemple.*`… Listes par défaut : environ 16 800 règles DNR (limite garantie par Chromium : 30 000 ; au-delà, les dernières règles sont écartées, « Mes filtres » d'abord gardés).
- Règles dynamiques, appliquées par une page invisible de l'extension (`sync.html#réglages`) : sites autorisés (`allowAllRequests`), `Sec-GPC`, `DNT`, cookies tiers retirés, balises bloquées, scripts tiers (mode strict) et référent strict (en-tête `Referrer-Policy: strict-origin-when-cross-origin` imposé aux pages : une page peut encore l'assouplir elle-même par `<meta name="referrer">` ou `referrerpolicy`).
- Compteur du bouclier : `onRuleMatchedDebug` (extensions décompressées) → script de contenu de l'onglet → page → TitanFox (`__tf_blocked:`). Dépend des identifiants d'onglet fournis par WebView2 aux extensions ; sinon seules les pages et fenêtres refusées par TitanFox sont comptées.
- Installation de l'extension : seulement quand aucune page ne charge (`webview/src/loads.rs`). Pendant un chargement, WebView2 laisse la page sans réponse, pour toujours. Contrôlé avant chaque publication par `tools/bench/essai.mjs`.
- L'inspecteur réseau remet l'onglet inspecté en filtre `ALL`. Fenêtres privées, WebView2 sans extensions ou moindre échec (installation, synchronisation) : retour au mode « TitanFox » (chaque requête jugée par adblock-rust). La prise en charge des extensions est activée pour tous les moteurs d'un profil (WebView2 refuse deux options différentes sur un même dossier de données) ; si l'utilisateur a coupé les siennes, elles sont désactivées dans le profil.

### Fenêtres ouvertes par les pages : connexions OAuth (`webview/src/app.rs`, `webview/src/popup.rs`)
- `NewWindowRequested` est traité par le moteur (`watch_new_windows`) avec un report (`GetDeferral`) : la WebView de la nouvelle fenêtre est créée dans la boucle d'événements, hors du rappel COM, dans l'environnement de la page d'origine, puis remise à WebView2 par `SetNewWindow`. La page garde ainsi son lien avec la fenêtre (`window.opener`, `postMessage`), indispensable à « Se connecter avec Google » et aux autres connexions OAuth.
- Comme dans Chrome et Firefox, une fenêtre demandée avec une taille ou une position (`window.open(url, nom, "width=…,height=…")`) s'ouvre en **fenêtre popup** posée sur la page (centrée, ou à la position demandée si elle tient à l'écran), possédée par la fenêtre du moteur ; sinon (`target=_blank`, `window.open(url)`) en nouvel onglet à côté de la page d'origine. `window.close()` ferme la popup et rend la main à la page.
- Une page qui a ouvert un onglet ou une popup encore ouverts n'est jamais suspendue (`TrySuspend`) : une connexion ouvre souvent une fenêtre vide, puis la page d'origine y charge l'adresse de connexion et attend sa réponse.
- Les fenêtres ouvertes par une extension (adresse `chrome-extension://`, ex. la fenêtre « Déverrouiller » de Bitwarden via `chrome.windows.create`) sont confiées à WebView2 lui-même (`Handled = false`) : seule sa propre fenêtre gère les API de fenêtres des extensions. Il en va de même si `SetNewWindow` échoue.

- Avant d'ouvrir quoi que ce soit, `open_new_windows` juge la demande : listes (règles ordinaires et `$popup`, réécrites pour un second moteur dans `shared/pages/src/blocker.rs`), puis comportement (`popup::is_suspicious` : geste de l'utilisateur, ce qu'il a touché, site visé). Une fenêtre acceptée reste cachée (`held_windows`) jusqu'à sa première vraie adresse, 1,2 s au plus : une redirection vers une publicité n'affiche jamais d'onglet. Refus : `EngineMsg::WindowBlocked`, avis sous le bouclier (`shell/src/browser/blocked_windows.rs`).
- Un onglet quitté pendant son chargement n'est suspendu qu'une fois chargé (`loads::Loads::busy`), sinon il resterait figé. Contrôlé dans la CI par `tools/bench/onglets.mjs`, avec de vrais clics.

### Addons de TitanFox (`shared/addons`, `addons/`)
Un addon = `addon.json` et des fichiers JS/CSS, livré (`addons/`, inclus dans le programme) ou installé dans `<données>/addons/<id>/`. Référence : `addons/README-IA.md`.
- `titanfox-addons` fait tout ce qui est commun : lecture et contrôle, script de chaque document (`assets/runtime.js`, un script par addon), stockage (`<données>/addons-data/<id>.json`), requêtes, installation. Android l'utilise par `shared/core-ffi/src/addons.rs`.
- Shell → moteur : `ShellMsg::SetAddons { scripts, live }`. Page → shell : `EngineMsg::AddonMessage`, vérifié par `Registry::handle` (secret propre à l'addon, adresse de la page) ; réponse par `EvalJs`.
- Catalogue (`shared/addons/src/catalogue.rs`) : `addons/catalogue/v1/index.json` sur `main`, empreinte SHA-256 de chaque archive. `v1` est la version du format. Un addon du catalogue est scellé (`.catalogue`, empreinte de ses fichiers) : modifié, il n'est plus mis à jour. Un addon livré plus récent que sa copie du catalogue la remplace.
- Choix de l'utilisateur : `settings.json`, clé `addons`, partagée entre les fenêtres et synchronisée.
- Clé `browser` : superposée aux réglages (`effective_settings`), jamais enregistrée, limitée à la liste `OVERRIDABLE` de `shell/src/browser/addons.rs`.
- Scripts utilisateur (`.user.js`, `shared/addons/src/userscript.rs`) : changés en addons à l'installation. `prepare` lit les métadonnées, télécharge les `@require` et rend de quoi demander l'accord (`Draft`) ; `install` pose les fichiers, donc exactement ce qui a été montré. Les fonctions `GM_` sont dans `assets/userscript.js`, au-dessus de `titan`. Une adresse qui viserait plus que ce qu'elle montre (étoile au milieu d'un domaine, expression régulière) est refusée et signalée.
- Le code de chaque fichier est enfermé dans un bloc à l'étiquette aléatoire (`enclose`) : un fichier qui refermerait lui-même les accolades, pour agir hors des sites annoncés, devient une erreur de syntaxe.
- Essai : `shared/addons/tests/essai.mjs` (Chromium, vrai côté Rust, fausse page YouTube Music), lancé par la CI.

### Traduction des pages sur l'ordinateur (`shared/translate`, `shell/src/browser/translate.rs`)
- Moteur et modèles de Firefox (Bergamot, MPL-2.0). Le texte des pages ne quitte pas l'ordinateur ; seuls les modèles sont téléchargés (Remote Settings de Mozilla, collection `translations-models-v2`, ≈ 25 Mo par langue, empreintes SHA-256 vérifiées avant et après décompression), après accord, dans `<profil>/traduction/`. Le module WebAssembly est la version 1.1 de `translations-wasm` : la dernière qui va avec la colle JavaScript publiée sur npm.
- « Traduire automatiquement » (`translate.automatic`) : toute langue reconnue vers `translate.target`, modèles compris (un téléchargement à la fois ; pas de nouvel essai après un échec ou une annulation). Exceptions : `never`, `never_sites`, page qui refuse, original demandé, texte déjà dans la langue de l'utilisateur malgré l'annonce (`reads_as`).
- Tous les modèles ont l'anglais d'un côté : de l'allemand vers le français, deux modèles se suivent.
- `assets/page.js`, lancé dans la page à la demande : unités de texte (suites de nœuds en ligne), lots envoyés en approchant de l'écran, pose sans HTML (ni CSP ni Trusted Types ne gênent), nœuds de la page jamais retirés ni changés de parent, `MutationObserver` pour ce qui change, retour à l'original à l'identique. Les cadres (`iframe`) ne sont pas traduits.
- Le traducteur tourne dans un worker d'une page invisible (`webview/src/app/translator.rs`, `shell/src/webkit/translator.rs`), servie par le protocole `titanfox-traduction` ; le shell fait passer les lots de l'une à l'autre et la ferme après deux minutes et demie sans travail.
- `assets/gemm.wat` : produit de matrices avec les instructions « relaxed SIMD » (x86), deux à trois fois plus vite que le repli du module ; essayé au démarrage, écarté s'il ne compte pas juste.
- Essai avec les vrais modèles : `cargo build -p titanfox-translate --example pont && node shared/translate/tests/essai.mjs`.

### Extensions Chrome Web Store (`shell/src/extensions.rs` + `webview/`)
- Téléchargement direct depuis les serveurs de mise à jour Google (`clients2.google.com/service/update2/crx`) avec version Chromium déclarée à jour, extraction des en-têtes CRX2/CRX3 vers ZIP puis décompression dans `data/extensions/<id>/`.
- Chargement natif dans le profil WebView2 (`ICoreWebView2Profile7::AddBrowserExtension`) lorsque les extensions sont activées, épinglage dans la barre d'outils et ouverture des popups d'extensions (`action.default_popup`).

### Coloration dynamique des onglets
La couleur du site actif teinte légèrement, d'une couleur unie, le cadre de la fenêtre : onglet actif (relié à la barre d'outils par des courbes concaves en `PathBuilder::cubic_bezier_to`), barre d'outils et barre de favoris (`Browser::frame_color`, 16 % en thème sombre, 12 % en clair, pour garder le contraste du thème). Les onglets de fond colorés gardent une teinte unie à 15 %. Cette couleur suit une priorité à 3 niveaux :
1. **Couleur de la PWA** installée ou du manifeste web (`theme_color` du manifeste).
2. **Couleur dominante du favicon** calculée en Rust par analyse de l'image PNG (filtrage des pixels neutres/monochromes, sélection de la teinte de marque la plus saturée).
3. **Couleur de page** (`<meta name="theme-color">` ou couleur de l'en-tête détectée).

---

### Bord à bord sur Mac (`shell/src/browser/edge.rs`)
- macOS ne laisse ni une fenêtre ordinaire ni son plein écran occuper la bande de l'encoche : la fenêtre passe dans le « plein écran simple » de GPUI (sans bordure, à la taille de l'écran), et TitanFox cache la barre des menus et, au choix, le Dock (`NSApplicationPresentationOptions`) tant qu'il est devant.
- Dock gardé (`edge_keep_dock`, demandé une fois) : macOS refuse de cacher la barre des menus sans le Dock. Rien n'est donc caché : la fenêtre s'arrête au bord du Dock (`visibleFrame`) et passe devant la barre des menus (niveau de fenêtre) tant qu'elle a le clavier.
- Devant la barre des menus (24), la fenêtre couvrirait aussi le Dock et ⌘Tab (20) et la recherche (23). macOS ne les annonce pas : une ronde (100 ms, seulement dans ce mode) regarde la souris et les fenêtres à l'écran, et rend à la fenêtre son niveau ordinaire tant qu'ils servent.
- L'encoche vient de `NSScreen` (`safeAreaInsets`, `auxiliaryTopLeftArea`, `auxiliaryTopRightArea`) ; sans elle, la barre unique est d'un seul tenant.
- `TITANFOX_ENCOCHE=gauche,largeur,hauteur` simule une encoche, et active la mise en page sur tous les systèmes. Essai sur un vrai Mac : `tools/bench/mac-bord.sh`.

### Mots de passe (`shared/passwords/`, `shell/src/passwords/`, `android/…/passwords/`)

- `titanfox-passwords` (`shared/passwords`) : coffre, choix du site, proposition d'enregistrer, mots de passe forts, CSV ; commun à l'ordinateur et à Android. Chaque système apporte sa protection de la clé (`Protector`).
- Coffre : `<données>/passwords.db`, à part de `titanfox.db`. Chaque enregistrement est scellé seul et en entier (AES-256-GCM, nonce aléatoire, taille arrondie) ; les données authentifiées portent version, coffre, genre et numéro. Clé de 32 octets protégée par DPAPI (Windows) rangée dans le Trousseau (macOS) ou chiffrée par une clé du Keystore (Android) ; ailleurs, le coffre refuse de s'ouvrir. Un profil copié sur un autre ordinateur donne donc un coffre illisible : l'interface propose de le mettre de côté, sans l'effacer.
- Pages : script `shared/pages/assets/passwords.js` (cadre principal et cadres de même origine), messages `__tf_pw:` lus par `titanfox_pages::passwords::parse` (hostiles : taille et champs vérifiés). L'origine est l'adresse que le moteur joint au message ; elle doit être celle de l'onglet (`browser/passwords_ui.rs`).
- Remplissage : seulement au clic dans la liste dessinée par TitanFox (ignoré pendant 500 ms après son apparition), avec l'origine revérifiée trois fois : interface, moteur (`FillPassword`), page (`location.origin`, que la page ne peut pas redéfinir). `site.rs` : même schéma, hôte et port ; autres hôtes du même domaine enregistrable (liste des suffixes publics) à part, en https seulement.
- Le script tourne dans le monde de la page : la page peut l'imiter ou le lire, mais il ne reçoit rien avant un clic. Une page piratée (XSS) sur le bon site lit, comme dans tout navigateur, ce qu'on y remplit.
- Confirmation (afficher, copier, exporter) : Windows Hello, Touch ID ou mot de passe du Mac. Sans Windows Hello configuré, rien n'est demandé et la page le dit. Elle protège un ordinateur laissé ouvert, pas d'un programme lancé par l'utilisateur, qui peut demander la clé au système comme TitanFox.
- Une extension de mots de passe active (`managers.rs`) met TitanFox en retrait. Pas couverts : Servo, panneaux latéraux et fenêtres popup des pages (connexions OAuth).
- Android (`shared/core-ffi/src/passwords.rs`, `PasswordManager.kt`) : l'origine est celle que `addWebMessageListener` joint au message. La liste s'ouvre en bas de la page, à une place que la page ne choisit pas. Confirmation par `BiometricPrompt` (empreinte, visage ou code). `FLAG_SECURE` partout où un mot de passe s'affiche ; copie marquée `EXTRA_IS_SENSITIVE`, effacée après 30 secondes si TitanFox est encore devant. Un gestionnaire déjà choisi dans Android (Google, Bitwarden…) garde sa place tant que l'utilisateur n'a pas répondu à la question, posée sur la première page de connexion ; si TitanFox est choisi, `importantForAutofill` fait taire l'autre dans les pages seulement.
- Essais : `cargo test -p titanfox-passwords`, `cargo test -p titanfox passwords`, `cargo test -p titanfox-core-ffi passwords`, `cargo test -p titanfox-core password`, et `cargo build -p titanfox-pages --example pont_passwords && node shared/pages/tests/essai-mots-de-passe.mjs` (Chromium, faux sites).

### Adresses et cartes bancaires (`shell/src/browser/forms_ui.rs`, `forms_page.rs`, ordinateur)

- Rangement : le coffre des mots de passe (`shell/src/passwords/vault/wallet.rs`), même clé et même chiffrement, avec d'autres genres d'enregistrements (`address`, `card`, `never-address`, `never-card`). La forme de la base ne change pas : rien à migrer, et une version plus ancienne les ignore. Identifiants stables et dates, mais pas encore de synchronisation (la page le dit).
- Le cryptogramme n'a de place nulle part : le script le reconnaît seulement pour l'écarter, aucun type Rust ne le porte.
- Reconnaissance (`shared/pages/assets/forms.js`) : attribut `autocomplete`, puis libellé, nom, identifiant et exemple du champ, en français et en anglais. Les champs sont rangés par groupe (livraison, facturation) ; il en faut trois d'une adresse, ou deux déclarés par le site.
- Visibilité : un champ transparent, coupé, hors de la page, recouvert ou trop petit n'est ni annoncé ni rempli, et elle est revérifiée au remplissage. La liste dit tout ce qu'elle remplira. Non détecté : un champ visible mais trompeur (texte de la couleur du fond), ou recouvert plus bas dans la page, hors de l'écran.
- Cadre d'un autre site (Stripe, Adyen…) : le moteur donne son adresse avec chaque message (`ICoreWebView2Frame2`, `WKFrameInfo`), et la page principale sa place (`FormFrame`). La liste nomme alors le site du cadre. `ShellMsg::FillForm` désigne le cadre, et le script y revérifie `location.origin`. Une case par cadre : un clic par case. La carte saisie dans un cadre est annoncée au shell (`draft`), qui réunit les morceaux et attend l'envoi de la page.
- Cartes : page et cadre en https (ou cet ordinateur), confirmation du système avant de remplir ou de montrer un numéro (valable une minute) ; sans Windows Hello configuré, rien n'est demandé et la page le dit.
- Enregistrer : proposé quand la page change après l'envoi, ou que le formulaire disparaît ; jamais en navigation privée. Une adresse connue n'est que complétée, une carte connue que renouvelée (`forms::address::decide`, `forms::card::decide`).
- Pas couverts : Servo, panneaux latéraux et fenêtres popup des pages, comme les mots de passe ; listes déroulantes dessinées par le site (sans `<select>`).
- Essais : `cargo test -p titanfox-pages forms`, `cargo test -p titanfox wallet`, `cargo build -p titanfox-pages --example pont_forms && node shared/pages/tests/essai-formulaires.mjs` (Chromium), et la partie « formulaires » d'`onglets.mjs` sous Windows.

### Capturer la page (`shell/src/browser/page_capture.rs`)
- Le moteur rend la partie visible (`ShellMsg::Screenshot`). Au-delà : `Page.captureScreenshot` avec une zone sous WebView2 ; sous WebKit, la page défile écran par écran et les images sont assemblées, barres fixes cachées après la première. L'élément vient du sélecteur d'éléments (`__tfPickElement(true)`), qui rend sa zone.
- Menu du clic droit : celui du moteur, complété par TitanFox (`webview/src/app/page_menu.rs`, `shell/src/webkit/page_menu.rs`) ; le choix arrive par `EngineMsg::PageCommand`.
- Presse-papiers de Windows : PNG et DIB (`platform::copy_image`), GPUI n'écrivant que le PNG.
- Essais : `tools/bench/capture.mjs` (partie « capture » d'`onglets.mjs`) et `tools/bench/mac-capture.sh` relisent le presse-papiers.

- Android (`android/…/browser/PageCapture.kt`) : même méthode que sous WebKit, chaque écran copié par `PixelCopy`. Assemblage borné à 40 millions de pixels (12 sur un appareil à mémoire réduite) : l'image est réduite, 0,4 au plus, puis coupée. Image dans `cache/captures` (cinq au plus, un jour), donnée au presse-papiers et au partage par `FileProvider`.

### Notifications des sites sans l'API du moteur (`shared/pages/src/notifications.rs`)
- La WebView d'Android et WebKit dans une application n'ont pas `Notification`. `shared/pages/assets/notifications.js` la fournit (constructeur, `requestPermission`, `ServiceWorkerRegistration.showNotification` et `getNotifications` appelés par la page, `navigator.permissions`), par des messages `__tf_notify:` décrits en tête du fichier. La décision est prise dans le navigateur : origine donnée par le moteur, autorisation `notifications` relue à chaque message.
- Limites : seulement tant que la page est ouverte, pas de « push », pas d'événement `notificationclick` dans le service worker. Sur Android, le système arrête l'application quelque temps après qu'on l'a quittée. Navigation privée : toujours refusé.
- Android (`browser/SiteNotifications.kt`) : canal « Notifications des sites », dix par site et par demi-minute au plus, trois onglets autorisés gardés éveillés hors économie d'énergie.
- Essai : `cargo build -p titanfox-pages --example pont_notifications && node shared/pages/tests/essai-notifications.mjs` (Chromium privé de l'API d'origine).

### Ce que WebKit ne donne pas aux applications (macOS)
- **Certificats refusés** (`shell/src/webkit/certificates.rs`, `shell/src/site_certificates.rs`) : à chaque connexion chiffrée, macOS décide, sauf pour un certificat déjà accepté. Quand la page échoue pour cette raison, TitanFox affiche son avertissement ; « Continuer quand même » vaut pour ce serveur (hôte et port) et cette empreinte, 30 jours (`certificats.json`), ou le temps de la fenêtre en navigation privée. Le lien porte un nombre au hasard : une page ne peut pas l'imiter. Le cadenas devient « non sécurisé » (`EngineMsg::CertificateState`) et retire l'accord.
- **Notifications** (`webkit/notices.rs`) : le script commun `shared/pages/assets/notifications.js` fournit l'API, le centre de notifications de macOS les montre. L'origine vient de WebKit, l'autorisation est revérifiée à chaque notification ; les décisions du shell arrivent par `ShellMsg::SetNotificationDecisions`. Seulement tant que l'onglet est ouvert (pas de « push »).
- **Position** (`webkit/position.rs`, `shared/pages/assets/geolocation.js`) : `navigator.geolocation` par CoreLocation. WebKit ne le propose aux applications qu'à partir de macOS 27.
- **Passkeys** : réservées aux navigateurs qui ont l'autorisation `com.apple.developer.web-browser.public-key-credential`, donnée par Apple à un compte développeur.
- Essai : `tools/bench/mac-sites.sh`.

### Réseau : DNS chiffré et proxy (`shared/relay`, `shell/src/network.rs`)
- Ni WebView2 ni WebKit ne laissent une application choisir son DNS. Un relais local (proxy HTTP sur 127.0.0.1, port au hasard) reçoit le nom du site, le résout par DNS sur HTTPS (RFC 8484, A et AAAA, cache selon la durée de vie), ouvre la connexion et passe les octets, qui restent chiffrés entre la page et le site. Il ne démarre que si un réglage l'emploie.
- « Chiffré » se rabat sur le DNS du système en cas de panne ou de nom inconnu, « Chiffré, strict » jamais. Les noms et adresses du réseau local restent au système et vont en direct.
- Proxy de l'utilisateur : HTTP (sa demande de mot de passe est transmise au moteur, puis retenue en mémoire) ou SOCKS 5 ; c'est lui qui résout les noms. Avec le DNS chiffré seul, le proxy fixe du système est respecté ; un script de configuration (PAC) ne l'est pas.
- Moteurs : `--proxy-server` pour WebView2 (option `relay=<port>` de `ENV_ENGINE_FLAGS`), `proxyConfigurations` pour WebKit (macOS 14). Les requêtes de TitanFox et yt-dlp suivent par `HTTPS_PROXY`, posé au lancement ; les torrents non.
- Essais : `cargo test -p titanfox-relay` ; `cargo run -p titanfox-relay --example relais`, puis `curl -x` ; partie « reseau » d'`onglets.mjs`.

### Profils (`shell/src/profiles.rs`, `shell/src/browser/profiles_ui.rs`)
- Un profil est un dossier de données, et chaque profil ouvert est un TitanFox de plus (`--profile=<id>`) : fenêtres, connexions, coffre et extensions sont séparés sans rien changer au reste. Le principal garde l'emplacement d'origine ; les autres sont dans `profiles/<id>/`, leur liste dans `profiles.json`.
- WebKit range les données des sites par application : un profil secondaire a son propre `WKWebsiteDataStore` (macOS 14 ; avant, il partage celui du principal).
- Les mises à jour préparées sont communes (dossier du principal) et ne s'installent que si aucun autre profil n'est ouvert. Un lien venu d'une autre application va au principal, ou à un profil déjà ouvert si le principal ne l'est pas.

### Image dans l'image (`shared/pages/assets/pip.js`)
- Bouton au survol des vidéos, dans tous les cadres, dans une racine fermée que la page ne voit pas ; il n'agit que sur un vrai clic. La commande du menu prend la plus grande vidéo de la page (`Runtime.evaluate` avec `userGesture` sous WebView2).

### Raccourcis clavier (`shared/ipc/src/shortcuts.rs`)
- Une seule table (`ACTIONS`) : action, libellé, combinaisons d'origine sous Windows et sur Mac. Les réglages (`settings.json`, clé `shortcuts`, propre à l'appareil) n'en gardent que les changements ; `keymap` donne les combinaisons en vigueur.
- L'interface en tire ses `KeyBinding` (`shell/src/keys.rs`, une action GPUI unique, `RunShortcut`) ; les moteurs la reçoivent par `ShellMsg::SetShortcuts` : codes de touche pour WebView2 (`shared/host/src/shortcuts.rs`, `webview/src/app/keys.rs`), script de page pour WebKit (`shell/src/webkit/page_bridge.js`, table dans `window.__tfKeys`), touches de winit pour Servo.
- Une combinaison retirée à TitanFox va à la page, pas à la fonction d'Edge (`IsBrowserAcceleratorKeyEnabled`).
- Essai du script de page : `cargo run -q -p titanfox-ipc --example raccourcis > touches.json && node shared/ipc/tests/raccourcis.mjs touches.json`.

### Entrées de TitanFox dans le menu des pages
- Le menu est celui du moteur, complété par `webview/src/app/page_menu.rs` et `shell/src/webkit/page_menu.rs` ; le choix revient par `EngineMsg::PageCommand`. WebKit ne dit pas quel lien est visé : `page_bridge.js` l'annonce au clic droit (`__tf_menu:`), juste avant l'ouverture du menu.

### Essais des fonctions du quotidien
- `tools/bench/onglets.mjs <exe> outils` (Windows) et `tools/bench/mac-outils.sh` (Mac) : moteurs ajoutés, raccourcis changés, liste de lecture, enregistrement et voix, avec de vraies frappes et de vrais clics droits.

### Moteurs de recherche (`shell/src/search_engines.rs`)
- `search_engine` reste le dernier moteur intégré choisi ; les moteurs ajoutés, le choix de l'un d'eux par défaut et les mots-clés sont à part (`custom_search`), ignorés sans dommage par une version plus ancienne.
- `Engines::pick` lit « mot-clé texte » ; `omnibox::resolve` et les suggestions passent par lui. Adresse vérifiée à l'ajout et à chaque lecture : `https`, ou `http` sur le réseau local, et `%s` hors du nom du site.

### Enregistrer la page (`shell/src/browser/save_page.rs`)
- Page complète : MHTML de `Page.captureSnapshot` sous WebView2, `.webarchive` écrit par WebKit (`ShellMsg::SaveArchive`). HTML seul : l'arbre affiché, recopié dans un document inerte. Un PDF, une image ou un texte ouvert dans un onglet est téléchargé tel quel, par la page elle-même.
- Le fichier passe par le gestionnaire de téléchargements (`add_browser`) : dossier, « toujours demander », nom libre, liste.
- Ctrl+S va d'abord à la page (éditeurs en ligne) : sous WebView2, la touche lui est laissée sans la fonction d'Edge, et un script signale qu'elle n'en a rien fait (`keys::UNUSED_KEY_SCRIPT`) ; sous WebKit, `page_bridge.js` attend de même.

### Mode développeur (`shell/src/browser/dev_log.rs`)
- Journal des onglets en mémoire (messages du moteur, et erreurs des pages par un script ajouté à ceux des addons), seulement quand le mode est activé. Les rapports copiés passent tous par `mask` (paramètres des adresses, courriels, jetons, dossier personnel) et `plain_settings` (ni texte libre ni noms de sites).

### Synchronisation (`shell/src/sync/`, `server/`)
- Protocole et chiffrement : [server/PROTOCOLE.md](server/PROTOCOLE.md). Le serveur C# (`server/`, .NET 10, exécutable unique élagué) ne stocke que des enregistrements chiffrés par collection, avec une révision par compte ; il prévient les appareils par WebSocket.
- Navigateur : `crypto` (aws-lc-rs : PBKDF2, HKDF, AES-256-GCM, HMAC), `api` (ureq), `account` (compte, connexion conservée chiffrée par DPAPI dans `sync-account.bin`), `live` (WebSocket tungstenite sur rustls), `engine` (un cycle relire / appliquer / envoyer, bloquant, en arrière-plan sur sa propre connexion SQLite), `hub` (service GPUI unique : déclenchement, temps réel, compte, effets pour les fenêtres).
- Base locale (schéma 6) : `sync_state` (empreinte de ce qui est sur le serveur), `sync_remote` (onglets, instantanés et sessions des autres appareils), `sync_deleted` (suppressions d'historique à envoyer ; « * » efface partout).
- Essais de bout en bout contre un vrai serveur : `TITANFOX_SYNC_TEST_SERVER=http://127.0.0.1:8787 cargo test -p titanfox sync::server_tests` (inscription ouverte) ; `dotnet test server/TitanFoxSync.slnx` pour le serveur.

## 4. Boucliers de confidentialité, Mode sombre & Performances

### Confidentialité (`PrivacyConfig` + `adblock-rust` + `webview/src/scripts.rs`)
- **Filtrage réseau (`adblock-rust`)** : moteur Brave adblock compilé en Rust dans `shared/host`, alimenté par 3 listes par défaut (**EasyList**, **EasyPrivacy**, **Liste FR**) et un catalogue de 12 listes + URLs personnalisées stockées en SQLite et rechargées à chaud.
- **Prévention du pistage** : niveaux `Off`, `Basic`, `Balanced`, `Strict` mappés sur l'API native WebView2 (`COREWEBVIEW2_TRACKING_PREVENTION_LEVEL`).
- **Nettoyage des URLs** : suppression des paramètres de suivi (`utm_*`, `fbclid`, `gclid`, `mc_cid`, etc.) avant navigation.
- **Protection anti-empreinte** (`Standard` / `Strict`) : injection `document_start` protégeant `CanvasRenderingContext2D`, `WebGLRenderingContext`, `AudioBuffer`, `navigator.hardwareConcurrency` et `navigator.deviceMemory`.
- **Signaux & fuites** : `Sec-GPC: 1` (Global Privacy Control), `DNT: 1`, politique de référent stricte, neutralisation de `navigator.sendBeacon`, blocage optionnel des cookies tiers, scripts tiers et fuites IP locales WebRTC (`--force-webrtc-ip-handling-policy`).

### Mode sombre intégré & Anti-flashs blancs (`DarkModeConfig`)
Cinq modes mémorisés par nom d'hôte (`SiteDarkRule` dans `settings.json`) :
- **`Dynamic`** : analyse rapide des variables CSS et luminances pour assombrir les surfaces claires tout en préservant photos, vidéos et SVG.
- **`Filter` / `FilterPlus`** : filtres GPU (`invert` + `hue-rotate` + double inversion des médias) à coût CPU quasi nul.
- **`Static`** : feuille CSS sombre statique instantanée sans parcours DOM.
- **`Dim`** : atténuation douce de la luminosité sans inversion chromatique.
- **Anti-flashs blancs** : fond sombre appliqué dès le démarrage du document (`document_start`) avant le premier paint, empêchant l'éclair blanc lors de l'ouverture de pages claires.
- **Plage horaire automatique** : gère les créneaux diurnes comme nocturnes à cheval sur minuit (ex. `20:00 → 07:00`), vérifiée périodiquement dans le shell via `jiff::ZonedDateTime`.

### Mode lecture (`shared/pages/src/reader.rs`, `shell/src/browser/reader.rs`)
- Extraction par Readability, en un seul exemplaire dans les ressources d'Android (`android/app/src/main/assets/reader`). Ses trois écritures de `innerHTML` sont remplacées par des copies de nœuds : une page qui impose Trusted Types les refuserait.
- Vue (`shared/pages/assets/reader.js`) : un `<dialog>` modal par-dessus la page, contenu reconstruit par liste blanche dans un Shadow DOM, styles par `adoptedStyleSheets`. La page n'est ni rechargée ni modifiée. Une feuille ajoutée au document le temps de la lecture bloque son défilement, annule ses filtres (mode sombre « Filtre ») et réserve l'impression à l'article.
- Shell → page : `EvalJs` (contrôle léger après chaque chargement ou changement d'adresse, ouverture, réglages, sortie). Page → shell : `EngineMsg::ReaderMessage`, avec un jeton remis à la vue à son ouverture.
- Réglages : `settings.json`, clé `reader`, synchronisée entre ordinateurs. Android garde les siens (`reader…` de `AppSettings`), propres à l'appareil.
- Essai : `cargo run -q -p titanfox-pages --example lecture > scripts.json && node shared/pages/tests/lecture.mjs scripts.json` (Chromium, politique de sécurité stricte).

### Lecture à voix haute (`shared/pages/src/aloud.rs`, `shell/src/browser/aloud.rs`)
- `speechSynthesis` du moteur, une phrase à la fois (`aloud.js`), sur l'article extrait par le mode lecture ou, à défaut, sur le contenu visible de la page. La pause arrête la phrase et la reprend à son début : celle des moteurs est peu fiable avec les voix en ligne.
- La barre est dessinée par TitanFox ; la page répond par le canal du mode lecture (`EngineMsg::ReaderMessage`), avec un jeton propre à la lecture. Lancement par `Runtime.evaluate` et `userGesture` sous WebView2, qui ne laisse sinon parler qu'une page déjà cliquée.
- Phrase surlignée par `CSS.highlights` dans la vue de lecture (à défaut, son paragraphe). L'onglet lu reste éveillé.
- Essais : ceux du mode lecture (`lecture.mjs`), avec des voix simulées.

### Performances (`PerformanceConfig`)
- Mode basse mémoire WebView2 (`COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW`).
- Suspension native des onglets en arrière-plan (`TrySuspend` / `Resume`, jamais pour une page dont une fenêtre ouverte est encore affichée, qui joue du son ou à garder éveillé : `ShellMsg::SetKeepAwake`), redemandée chaque minute par le shell (`SuspendBackgroundTabs`) pour les onglets ouverts en arrière-plan ou dont le son s'est arrêté. macOS (WebKit, sans suspension) : vidéos et sons inaudibles des onglets d'arrière-plan mis en pause, repris au retour.
- Déchargement par le shell (`hibernate`, libère le processus de rendu en gardant l'onglet dans la barre et la session), règles dans `shell/src/browser/sleep.rs` : seulement quand la mémoire manque (`platform::memory_pressure` : moins de 1 000 Mo disponibles sous Windows, seuils de Chrome ; niveau de pression du noyau sur macOS), pour un onglet en arrière-plan depuis le délai réglé, le plus ancien d'abord, un toutes les 5 s ; en économie de mémoire automatique après 10 min ; sur macOS aussi après au moins 2 h. Jamais un onglet dont un champ de formulaire a été modifié : le script des pages le signale avec sa position de défilement (`__tf_page_state:x|y|0/1` → `EngineMsg::PageState`), rétablie au rechargement (`restore_scroll_script`).
- Drapeaux Chromium au lancement (`TITANFOX_ENGINE_FLAGS`) : accélération matérielle GPU, rasterisation GPU Zero-Copy, limitation des timers en arrière-plan, préchargement DNS, blocage de l'autoplay, `loading="lazy"` automatique et `prefers-reduced-motion`.

---

## 5. Stockage, Mode portable & Instance unique

### Mode portable (`shell/src/profile.rs`)
Par défaut, si le répertoire de l'exécutable est accessible en écriture, TitanFox fonctionne en mode **100 % portable** :

```text
TitanFox/
├── titanfox.exe            # Shell GPUI
├── titanfox-webview.exe    # Moteur WebView2 (défaut)
├── titanfox-engine.exe     # Moteur Servo
├── titanfox.db             # Base SQLite partagée (schéma v5)
└── data/
    ├── settings.json       # Préférences (thème, confidentialité, dark mode, panneau latéral, Bento Flow)
    ├── instance.json       # Port TCP + jeton de l'instance unique
    ├── mcp-token           # Clé de ce PC pour le serveur MCP
    ├── mcp-keys.json       # Clés d'accès des assistants (empreintes seulement)
    ├── downloads/          # État persistant des téléchargements et reprises
    ├── extensions/         # Extensions Chrome décompressées
    ├── webview/            # Données utilisateur WebView2 (cookies, IndexedDB, cache)
    ├── servo/              # Stockage sites Servo
    └── logs/               # Journaux shell.log / webview.log / engine.log
```

Si le dossier de l'exécutable est en lecture seule (ex. `C:\Program Files\TitanFox`), les données basculent automatiquement vers `%LOCALAPPDATA%\TitanFox`. La variable d'environnement `TITANFOX_PROFILE_DIR` permet d'isoler complètement un profil de test ou secondaire (y compris son verrou d'instance unique).

### Base SQLite (`titanfox.db`, schéma v5)
Partagée en mode WAL entre le shell et les moteurs :
- `history` : URLs, titres, horodatage et compteur de visites.
- `bookmarks` : favoris hiérarchiques par dossiers avec ordre personnalisé (`position`).
- `session_tabs` & `session_groups` : onglets restaurés (état actif, hiberné, zoom, `keep_awake`, groupe) et groupes d'onglets (titre, couleur, état replié).
- `permissions` : autorisations accordées ou refusées par origine (`camera`, `microphone`, `geolocation`, `notifications`, etc.).
- `installed_apps` : PWA installées (nom, URL de démarrage, icône PNG, couleur de thème, préférence GPU).
- `filter_lists` & `disk_cache` : listes de filtres en cache et cache HTTP de Servo.
- Schéma 9 : index `history_frequent` (sites les plus visités) et `history_fts`, index FTS5 à trigrammes de l'adresse et du titre tenu par déclencheurs, pour les recherches « contient » de la barre d'adresse et de la page Historique (`Store::search_history` : d'abord les 1 000 premières entrées par leur index, puis l'index de recherche dès 3 caractères, sinon toute la table).
- Schéma 10 : `reading_list` (liste de lecture, `shared/core/src/store/reading_list.rs`). Pas encore synchronisée ; `uid` (stable), `modified` et l'adresse unique sont là pour l'être.
- Purge de l'historique (*Réglages › Stockage › Conserver l'historique*, un an par défaut, réglage partagé entre appareils) : chaque jour, les pages plus anciennes sont oubliées ; celles déjà sur le serveur de synchronisation y sont effacées par `sync_deleted`.

Côté shell, le fil d'interface garde sa connexion pour les lectures et les écritures rares. Chaque fenêtre a deux fils de fond avec leur propre connexion (`shell/src/browser/db.rs`) : un fil d'écriture (visites, titres, icônes, session toutes les 5 s, purge), qui exécute tout dans l'ordre d'arrivée et qu'on attend (`flush_writes`) avant une écriture directe qui doit le suivre (fermeture de fenêtre, effacement de l'historique, sortie) ; un fil de recherche pour la barre d'adresse, qui ne traite que la dernière frappe.

### Instance unique (`shell/src/instance.rs`)
Chaque dossier de données maintient un écouteur TCP local enregistré dans `data/instance.json`. Relancer `titanfox.exe` avec des URLs, `--app=<id>` ou `--background` transmet la requête au processus principal. Sans argument alors qu'une fenêtre est déjà visible, une nouvelle fenêtre de navigateur est ouverte (comportement façon Firefox).

---

## 6. Serveur MCP (`shared/mcp`, `shell/src/mcp.rs`)

Un assistant (Claude, ou tout client MCP) pilote TitanFox avec les outils et les paramètres de [Chrome DevTools MCP](https://github.com/ChromeDevTools/chrome-devtools-mcp), plus quelques outils propres au navigateur. Désactivé par défaut ; **Réglages › Développeurs** l'allume et l'éteint tout de suite, `TITANFOX_MCP_PORT=<port>` l'impose au lancement.

**Se brancher**
- *Assistant sur ce PC* : il lance `titanfox --mcp`, un pont stdio qui ouvre TitanFox au besoin et emploie la clé de ce PC.
- *HTTP* : `POST http://127.0.0.1:47800/mcp`, en-tête `Authorization: Bearer <clé>`. Par exemple `claude mcp add --transport http titanfox http://127.0.0.1:47800/mcp --header "Authorization: Bearer tfx_…"`.
- *Autre appareil du réseau local* : « Ouvrir au réseau local », avec une clé qui a ce droit.

**Clés et sécurité**
- Une clé par assistant, montrée une seule fois : `data/mcp-keys.json` ne garde que son empreinte SHA-256. Droits : *Agir* (sinon lecture seule), *Fichiers du PC* (envois, captures, traces, adresses `file://`), *Réseau local*. Révocable à tout moment.
- `data/mcp-token` est la clé de ce PC : tous les droits, refusée depuis le réseau.
- Écoute sur `127.0.0.1`, ou sur toutes les interfaces si le réseau local est ouvert ; seules les adresses privées sont alors acceptées. Les échanges ne sont pas chiffrés : à réserver à un réseau de confiance. Les en-têtes `Origin` et `Host` d'un site web sont refusés.
- Les fenêtres privées de l'utilisateur ne sont pas montrées (seulement celles que l'assistant ouvre), ni les pages internes ni les mots de passe. Un message prévient quand un assistant arrive.

**Fonctionnement**
- `shared/mcp` ne connaît pas l'interface : un `Backend` lui donne les pages et le protocole DevTools. `shell/src/mcp.rs` le réalise pour toutes les fenêtres ; `src/chromium.rs` le réalise pour un Chromium sans fenêtre, où tous les outils sont essayés (`cargo test -p titanfox-mcp --features chromium`).
- Sous Windows, les outils passent par le protocole DevTools de WebView2 (`ShellMsg::Cdp`). WebKit et Servo ne le connaissent pas : un jeu d'outils réduit passe par du JavaScript (`src/tools/lite`).
- Les pages de la première fenêtre gardent leur numéro d'onglet ; celles des autres commencent à 1 000 000 × rang.
- *Débogage distant* ouvre le port DevTools de WebView2, pour Playwright ou le vrai `chrome-devtools-mcp --browserUrl http://127.0.0.1:<port>`. Ce port n'a pas de clé.

---

## 7. Compiler, tester et publier

### Prérequis (Windows x64)
- **Rust** (chaîne épinglée dans `rust-toolchain.toml`)
- **Visual Studio 2022** avec la charge de travail *Développement Desktop en C++*, le **SDK Windows** et **ATL**
- **WebView2 Runtime** (préinstallé sur Windows 11 et Windows 10 à jour)

### Compilation locale

```powershell
# Shell GPUI + moteur WebView2 (rapide)
cargo build --release -p titanfox -p titanfox-webview

# Moteur Servo embarqué (workspace séparé, ~15 min la première fois)
cargo build --release --manifest-path engine/Cargo.toml

# Lancement
.\target\release\titanfox.exe
```

### Ligne de commande
```powershell
titanfox.exe [adresses ou fichiers locaux...]
titanfox.exe --background     # Démarre masqué en arrière-plan
titanfox.exe --app=<id>       # Ouvre une PWA installée dans sa fenêtre dédiée
```

### Tests & qualité

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --manifest-path engine/Cargo.toml
```

### Publication automatique (`.github/workflows/release.yml`)
Chaque poussée sur `main` publie une version :
1. **Version** (`.github/scripts/release_info.py`) : celle de `shell/Cargo.toml` si elle dépasse la dernière étiquette `vX.Y.Z`, sinon la dernière version publiée + 1 (`0.4.1` → `0.4.2`, `0.5.0-beta.2` → `0.5.0-beta.3`). Pour une nouvelle version mineure ou majeure, il suffit de changer `version` dans `shell/Cargo.toml`.
2. **Notes** : la section `## X.Y.Z — AAAA-MM-JJ` de `CHANGELOG.md` si elle existe (un paragraphe de résumé, affiché dans la notification, puis les sections `###`), sinon la liste des commits depuis la version précédente. Le binaire publié embarque ces notes ; le dépôt n'est pas modifié.
3. **Tests, compilation et Release** : tests complets en `--release`, compilation des trois exécutables, archive `TitanFox-windows-x64.zip`, étiquette `vX.Y.Z` et Release GitHub (préversion si le numéro contient `-`). Les tests (Rust et serveur) ne sont pas rejoués si le workflow `CI` a déjà réussi sur un commit au même arbre Git, ce qui est le cas de la fusion de `develop` dans `main` (`.github/scripts/ci_status.py` ; en cas de doute, ils sont lancés). Les exécutables, eux, sont toujours compilés par la publication.

Le travail courant se fait sur `develop` (testée et compilée par le workflow `CI` à chaque poussée, sans publication) ; fusionner `develop` dans `main` publie la version. Pour pousser sur `main` sans publier, ajouter `[skip ci]` au message du commit.

Servo dans la CI : `titanfox-engine.exe` est gardé en cache sous l'empreinte de `engine/`, `shared/ipc`, `shared/host`, `shared/pages`, `rust-toolchain.toml` et `.cargo/config.toml`, après des tests et une compilation réussis. Tant que cette empreinte ne change pas, la CI ne reteste ni ne recompile Servo et reprend l'exécutable du cache. Lancement manuel de `CI` avec l'option `servo` : tests et compilation forcés.

### Mises à jour côté navigateur (`shell/src/update.rs`, `shell/src/browser/updates_page.rs`)
- **Recherche** au démarrage puis toutes les heures (*Réglages › Mises à jour › Fréquence* : 15 min à 24 h) via l'API Releases de GitHub.
- **Téléchargement en arrière-plan** (mode portable) : l'archive est vérifiée (SHA-256 fourni par GitHub) puis décompressée dans `data/update/` avec un fichier `version.txt`. Les exécutables en service ne sont pas touchés : une fenêtre ouverte entre-temps démarre toujours un moteur de la même version que le shell.
- **Installation** au clic sur *Redémarrer* ou, à défaut, au lancement suivant (avant toute fenêtre, seulement si aucune autre instance ne tourne) : les anciens exécutables deviennent `*.old` (supprimés au démarrage suivant), puis la nouvelle version est relancée.
- **macOS** (Apple Silicon) : archive `TitanFox-macos-arm64.zip`, installée quand `TitanFox.app` est dans un dossier modifiable (`/Applications` pour un administrateur ; pas une copie lancée en quarantaine depuis un dossier temporaire, voir `update::self_update_dir`). Le paquet entier est décompressé avec ses droits, puis remplace l'ancien, gardé en `.TitanFox.app.old` (caché) jusqu'au démarrage suivant. Les données ne sont jamais dans le paquet : `~/Library/Application Support/TitanFox` (`profile.rs`). macOS n'étant construit que sur demande, une version sans archive macOS est sautée : la proposition est la plus récente qui en a une, avec les notes des versions sautées (`keep_installable`).
- **Notification** en haut à droite de la page (découpée dans la fenêtre du moteur comme les menus) : résumé, *Voir plus* pour le détail de chaque version, *Plus tard* (elle ne revient plus pour cette version ; la puce de la barre d'outils la rouvre).
- **Essai sans GitHub** : la variable `TITANFOX_UPDATE_FEED` désigne un fichier JSON au format de l'API Releases.

---

### macOS : moteur WebKit (`shell/src/webkit.rs` et `shell/src/webkit/`)

- Une vue WebKit (WKWebView, par `wry`) par onglet, dans la fenêtre de
  TitanFox et dans le même processus : macOS ne permet pas d'afficher la
  vue d'un autre processus. Le moteur reçoit les mêmes `ShellMsg` et envoie
  les mêmes `EngineMsg` que les moteurs à part (`engine.rs`, `Inner::WebKit`).
- Chaque page est confiée à GPUI (`gpui::NativeView`, `Engine::adopt_native_pages`
  à chaque rendu) puis affichée comme un élément dans la zone de contenu
  (`Browser::active_native_page`). GPUI la dessine sous son interface (menus,
  suggestions et bulles la recouvrent d'eux-mêmes, `SetOcclusion` est
  ignoré), lui donne les clics qui lui reviennent, et le clavier seulement
  quand son `FocusHandle` a le focus : `focus_content` le lui donne, un clic
  dans la page aussi. wry crée la page dans une vue masquée, d'où elle est
  retirée pour GPUI.
- Barre de titre : les boutons de la fenêtre sont centrés sur la barre qui
  en tient lieu (`place_mac_window_buttons`) et le contenu de cette barre
  commence après eux (`title_bar_start`), sauf en plein écran. Double-clic
  (agrandir ou réduire, selon les réglages du système) et glisser pour
  déplacer la fenêtre : `title_bar_gestures` (`titlebar_double_click`,
  `start_window_move`), seulement sur la barre elle-même, pas sur les
  onglets ni les boutons (`occlude`).
- Icône : `shell/assets/macos/TitanFox-1024.png`, convertie en
  `TitanFox.icns` par `.github/scripts/macos_app.sh` (`sips`, `iconutil`).
- Vérifier la compilation sans Mac : `tools/check-macos.sh -p titanfox`
  (`cargo check --target aarch64-apple-darwin` avec un faux compilateur C,
  un faux `xcrun` et des shaders Metal vides : seul le Rust est vérifié).
- Script des pages de `titanfox-pages` (mode sombre, confidentialité,
  couleur de thème, éléments masqués, publicités YouTube) ; remplacé dans
  chaque page à chaque changement de réglage, comme avec WebView2 ;
  raccourcis ⌘ renvoyés au shell par la page ; menu Édition natif pour
  copier-coller.
- Délégués de TitanFox posés devant ceux de wry (`webkit/delegates.rs`),
  qui leur transmettent tout ce qu'ils ne traitent pas
  (`forwardingTargetForSelector:`) : décisions de navigation (sites
  bloqués, fenêtres publicitaires, Cmd+clic et clic molette en onglet
  d'arrière-plan, liens magnet), début et échec des chargements (page
  d'erreur de TitanFox), `alert()` / `confirm()` / `prompt()` et caméra /
  micro confiés aux dialogues du shell. Menus contextuels, listes
  `<select>`, sélecteur de fichiers et inspecteur web (F12) : ceux de
  WebKit (`native_ui`). Adresse des sites à une seule page suivie par
  observation (KVO) de `URL`.
- Énergie : `IOPSGetTimeRemainingEstimate` (batterie) et
  `isLowPowerModeEnabled` ; `TITANFOX_ENERGIE=batterie|economie|secteur` les
  simule sur tous les systèmes.
- Sites protégés par mot de passe (HTTP Basic, Digest, NTLM, proxy) :
  `didReceiveAuthenticationChallenge` ouvre un dialogue `DialogKind::Login`,
  seulement pour le serveur de la page. WebKit retient les identifiants ;
  TitanFox ne les a pas, d'où des téléchargements confiés à la page.
- Icônes des sites (`webkit/icons.rs`, `site_icon.rs`) : WebKit ne les donne
  pas ; la page annonce ses liens (`PAGE_BRIDGE_JS`), TitanFox télécharge la
  meilleure sans cookies (PNG, ICO, SVG…) et, s'il n'obtient rien, la demande
  à la page elle-même.
- Bloqueur (`webkit/rules.rs`) : WebKit n'intercepte pas les requêtes ; les
  listes (même cache `filter_lists` que les autres moteurs) sont converties
  en listes de règles de blocage de contenu (`titanfox_pages::content_rules`,
  50 000 règles par liste au plus), compilées par `WKContentRuleListStore`
  (gardées d'un lancement à l'autre : identifiant d'après le contenu) et
  ajoutées au `WKUserContentController` de chaque page. adblock-rust juge
  toujours les pages entières (« Bloquer ce site ») et les fenêtres
  publicitaires. Sites autorisés : listes retirées des pages de ces sites à
  chaque navigation, sans recompilation. Bouclier : fenêtres refusées par
  TitanFox, et ressources bloquées par WebKit quand il les signale (message
  privé `_webView:contentRuleListWithIdentifier:performedAction:forURL:`).
- Carte au survol, son, mesures (`webkit/capture.rs`) : aperçu par
  `takeSnapshotWithConfiguration`, mémoire et processeur du processus de la
  page (`_webProcessIdentifier`, `proc_pid_rusage`), son par
  `_isPlayingAudio` / `_setPageMuted:` ; propriétés privées vérifiées avant
  chaque appel (sans elles, rien n'est rapporté).
- Extensions (`webkit/extensions.rs`, macOS 15.4 et suivants, classes
  vérifiées à l'exécution) : les dossiers de `<profil>/extensions/` (ceux de
  WebView2) sont chargés par un `WKWebExtensionController` commun aux
  fenêtres, persistant (données par profil). Identifiant stable par
  extension (`extensions::runtime_id`) ; pages à `chrome-extension://<id>/`
  comme dans Chrome (des extensions le vérifient). `extensions_compat.js`
  passe avant leur code et comble ce qui manque à WebKit ; `tools/bench/
  mac-extensions.sh` essaie le tout avec le vrai Bitwarden.
  Permissions et sites du manifeste accordés à l'installation. Chaque page
  est créée avec le contrôleur (scripts de contenu) ; une page d'extension
  avec la configuration de son contexte (l'onglet change de page en
  passant de l'une à l'autre). Onglets et fenêtres présentés aux extensions
  (`ExtTab`, `ExtWindow`), popup de la barre d'outils dans le `NSPopover` de
  WebKit, raccourcis des extensions par la page, messages « natifs » de
  Bitwarden pour Safari (presse-papiers, export). Pages des extensions avec
  l'agent utilisateur de Safari. Réglages synchronisés (`storage.sync`) non
  lisibles.
- Pas encore : panneaux latéraux, inspecteur réseau, lien entre une fenêtre
  ouverte par une page et celle-ci (`window.opener`, connexions OAuth en
  fenêtre), éléments des extensions dans le menu contextuel.
- `gpui_platform` avec `font-kit` : sans lui, GPUI n'affiche aucun texte sur macOS.

### Application Android (`android/`, `shared/core-ffi/`)

- Application native Kotlin + Jetpack Compose (Material 3), une seule
  activité ; moteur : la WebView d'Android (Chromium mis à jour par le
  Play Store). GPUI n'ayant pas de version Android, l'interface est
  propre à Android mais suit la même direction artistique : palette
  calculée par `material-colors` dans le cœur Rust (fonction `palette`),
  icônes Material Symbols de `shell/assets/icons` converties en vecteurs,
  cadre teinté de la couleur du site (12 % en clair, 16 % en sombre).
- `shared/core-ffi` expose `titanfox-core` à Kotlin avec UniFFI 0.33
  (JNA) : base locale (historique, favoris, session), cycles de
  synchronisation en JSON (`sync_cycle`), comptes, temps réel
  (`LiveConnection` avec rappel Kotlin). Gradle compile la bibliothèque
  avec `cargo-ndk` (profil `android` : symboles gardés pour que UniFFI y
  lise ses métadonnées, retirés à l'empaquetage) et génère les liaisons.
- Dispositions : largeur ≥ 600 dp = écran large ; position du pliable lue
  par Jetpack WindowManager (`FoldingFeature`) : mode table si la
  charnière est horizontale et à moitié ouverte, mode livre si elle est
  verticale.
- Pages : une WebView par onglet, six au plus en mémoire (les autres
  s'endorment avec `saveState`) ; onglets privés dans un profil WebView
  séparé (`MULTI_PROFILE`) ; agent utilisateur sans les marques de
  WebView pour que les connexions Google acceptent l'application.
- Bloqueur et script des pages : `shared/pages` (`titanfox-pages`), le
  code de l'ordinateur. Le bloqueur filtre dans `shouldInterceptRequest`
  (type de ressource d'après `Sec-Fetch-Dest`, `Accept` ou l'extension) ;
  le script (mode sombre, anti-flash, confidentialité, couleur de thème) est
  enregistré par `addDocumentStartJavaScript` et répond par
  `addWebMessageListener` (`window.ipc.postMessage`, comme `wry`).
- Optimisation réseau (`browser/NetworkOptimizer.kt`, client partagé
  `shared/optimize`) : après le bloqueur, `shouldInterceptRequest` rend
  aussitôt un flux pour les images, et c'est la première lecture qui attend
  le serveur, puis à défaut charge en direct (`HttpURLConnection`, cookies
  de la WebView). Une image qui attend occupe un des six à huit fils avec
  lesquels la WebView lit et interroge l'application : vingt-quatre attentes
  au plus, et le direct si plus rien n'arrive pendant quinze secondes. Le type est annoncé avant d'avoir l'image : sans effet sur
  une image matricielle, mais un SVG découvert trop tard est redemandé par
  la page, sans interception. Les pages restent en direct
  (`WebResourceResponse` interdit les redirections), les onglets privés aussi.
- Compte chiffré par une clé AES-GCM du Keystore d'Android ; coffre des mots
  de passe, captures et notifications des sites : voir ces sections.
- Pas d'extensions Chrome (la WebView ne sait pas en charger) : addons et
  scripts utilisateur à la place. Une adresse en `.user.js` ouvre l'écran
  d'installation (`Browser.offerUserScript`), sauf si c'est une page web.
- Mises à jour : dernière Release contenant `TitanFox-android.apk`,
  installée par `PackageInstaller` (même clé de signature obligatoire).
- Construction, signature et publication : `android/README.md`.

## 8. Dépendances clés & feuille de route technique

### Principales crates utilisées
- **Interface** : `gpui 0.3`, `gpui-platform`, `resvg 0.49` / `0.50`, `image 0.25` (avec `moxcms 0.8.2` SIMD)
- **Moteurs** : `webview2-com 0.39` / `wry` (WebView2), `servo 0.9` + `mozjs 0.28` + `stylo 0.25` (Servo)
- **Réseau, TLS & Téléchargements** : `tokio 1.54.2`, `reqwest 0.13`, `rustls 0.23.49`, `aws-lc-rs 1.20`, `librqbit 9.1`
- **Confidentialité & Données** : `adblock 0.13`, `rusqlite 0.38` (bundled SQLite), `jiff 1.1`, `base64 0.23`, `windows-sys 0.101`

### Feuille de route technique
- **Linux & macOS** : intégration de la fenêtre de rendu (X11/Wayland, NSView) pour les deux moteurs.
- **Synchronisation chiffrée de bout en bout** entre appareils (favoris, onglets, historique, réglages).
- **VPN intégré** (WireGuard / OpenVPN) scopé au processus navigateur.
- **Android** : interface native dédiée autour de Servo (GPUI ne disposant pas encore de backend Android).

---

## Crédits
- **Logo** : illustration TitanFox (`shell/assets/logo.webp`, icônes générées par `tools/icongen`).
- **Icônes d'interface** : Material Symbols (Google, Apache 2.0).
- **Champ de texte** : adapté de l'exemple `input.rs` de GPUI (Zed Industries, Apache 2.0).
