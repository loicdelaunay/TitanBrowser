# TitanFox

<p align="center"><img src="shell/assets/titanfox-256.png" width="160" alt="Logo de TitanFox"></p>

Navigateur web léger : interface Material Design 3 dessinée avec [GPUI](https://gpui.rs),
pages rendues au choix par [Servo](https://servo.org) ou par le WebView du système
(WebView2, le moteur Chromium d'Edge, sous Windows). Écrit en Rust.

État : prototype fonctionnel sous Windows. L'architecture vise aussi Linux,
macOS et Android, qui ne sont pas encore compilés ni testés.

## Ce qui fonctionne

- Deux moteurs de rendu au choix, bascule immédiate (Réglages › Moteur de rendu).
- Onglets (en haut ou dans un rail latéral repliable) réorganisables par glisser-déposer
  avec trait d'insertion, indicateur de son (clic pour couper/rétablir), option
  « Ne jamais mettre en veille », barre d'adresse avec autocomplétion (historique,
  favoris, onglets, suggestions du moteur de recherche).
- Barre de favoris configurable avec glisser-déposer, icônes des sites, menus contextuels.
- Recherche dans la page (`Ctrl+F`), plein écran (`F11` et vidéo), zoom par site
  (`Ctrl+molette`, zoom par défaut), impression (`Ctrl+P`) et lecteur PDF.
- Navigation privée (`Ctrl+Maj+N`) : fenêtre séparée, cookies et historique isolés.
- Gestionnaire de téléchargements (`titanfox://downloads`, `Ctrl+J`) : HTTP segmenté
  avec reprise, liens `magnet:` et fichiers `.torrent`.
- Extensions Chrome/Edge pour le WebView du système (`titanfox://extensions`) :
  installation depuis le Chrome Web Store, `.crx`/`.zip` ou dossier décompressé.
- Inspecteur de page (éléments, console, réseau, stockage, sources, performances) ;
  avec le WebView du système, les outils de développement d'Edge.
- Densité de l'interface (ultra compact à large), défilement fluide.
- Thèmes Material 3 : clair, sombre ou système ; couleur dynamique (accentuation
  du système) ou choisie ; cinq styles de palette ; trois niveaux de contraste.
- Bloqueur de publicités (adblock-rust) pour les deux moteurs : catalogue de 12 listes
  (EasyList, EasyPrivacy et Liste FR par défaut), listes personnelles par URL, panneau
  de détail et désactivation par site.
- Autorisations des sites (caméra, micro, position, notifications…) avec mémorisation
  et panneau du cadenas.
- Marque-pages (classés par dossier) et historique, avec recherche.
- Import des marque-pages de Chrome, Edge, Brave, Vivaldi, Opera et Firefox.
- Session restaurée au démarrage ; onglets inactifs mis en veille pour libérer la mémoire.
- Mode portable : tout dans le dossier de l'exécutable (voir plus bas).
- Lancement en arrière-plan avec Windows : la fenêtre s'ouvre instantanément.
- Applications web (PWA) : installation avec aperçu de l'icône, fenêtre dédiée,
  raccourci dans le menu Démarrer et GPU choisi par application.
- Mises à jour depuis les versions GitHub, avec journal des modifications
  (résumé puis détail).
- Choix du GPU (préférence Windows par exécutable, appliquée au redémarrage).
- Réglages par catégories, avec recherche et sections « Avancé » repliables.
- Serveur MCP local pour piloter le navigateur (voir plus bas).

## Architecture

Trois exécutables, installés côte à côte :

| Dossier | Exécutable | Rôle |
| --- | --- | --- |
| `shell/` | `titanfox` | Fenêtres, onglets, réglages, stockage (GPUI) |
| `engine/` | `titanfox-engine` | Moteur Servo |
| `webview/` | `titanfox-webview` | Moteur WebView du système (WebView2 via wry) |
| `shared/ipc/` | — | Messages échangés entre le shell et les moteurs |
| `shared/host/` | — | Code commun aux moteurs : fenêtre de rendu, bloqueur, raccourcis, classement de liens |
| `shared/downloads/` | — | Gestionnaire de téléchargements : HTTP segmenté avec reprise et torrents |

Les deux moteurs parlent le même protocole : le shell lance celui que
l'utilisateur a choisi, et le remplace à chaud quand il change de moteur.

Servo et GPUI exigent des versions incompatibles d'ICU4X : ils ne peuvent pas
partager un `Cargo.lock`, donc `engine/` est un workspace Cargo séparé. Le shell
lance un moteur par fenêtre et lui parle par une connexion TCP locale
authentifiée par un jeton (un message JSON par ligne). Sous Windows, le moteur
affiche les pages dans une fenêtre sans bordure possédée par celle du shell et
posée sur la zone de page.

## Données et mode portable

TitanFox est autonome : le dossier peut être déplacé ou copié sur une clé USB.

```text
TitanFox/
  titanfox.exe, titanfox-engine.exe
  titanfox.db   base SQLite : marque-pages, historique, session et onglets en veille,
                applications installées, cache HTTP de Servo, listes du bloqueur
  data/         réglages, stockage des sites, journaux, icônes des applications
```

Si le dossier de l'exécutable n'est pas modifiable (installation dans
`Program Files`), les données vont dans `%LOCALAPPDATA%\TitanFox`. La variable
`TITANFOX_PROFILE_DIR` impose un autre dossier (essais, profils séparés).

## Compiler

Prérequis sous Windows : Rust (la version est épinglée par `rust-toolchain.toml`)
et Visual Studio avec les outils C++, le SDK Windows et ATL.

```powershell
cargo build -p titanfox -p titanfox-webview      # shell et moteur WebView
cargo build --manifest-path engine/Cargo.toml    # moteur (≈ 15 min la première fois)
target\debug\titanfox.exe
```

Tests : `cargo test --workspace`, puis `cargo test` dans `engine/`.

Ligne de commande : `titanfox [adresses…]`, `--background` (démarrer masqué),
`--app=<id>` (ouvrir une application installée). Si TitanFox tourne déjà, la
demande lui est transmise.

## Publier une version

1. Mettre à jour `version` dans `shell/Cargo.toml`.
2. Ajouter en tête de `CHANGELOG.md` une section `## 0.3.0 — date` : un
   paragraphe de résumé, puis le détail par sections `###` et listes.
3. Pousser l'étiquette `v0.3.0` : le workflow `release.yml` compile, crée la
   version GitHub avec ces notes et l'archive `TitanFox-windows-x64.zip`.

TitanFox vérifie les versions une fois par jour. En mode portable, il
télécharge l'archive, vérifie son empreinte SHA-256 et remplace ses
exécutables ; un redémarrage suffit. `TITANFOX_UPDATE_FEED` désigne un fichier
JSON (format de l'API GitHub) à lire à la place de GitHub, pour les essais.

## Pilotage par MCP

Désactivé par défaut ; s'active dans Réglages › Développeurs (pris en compte
au démarrage suivant) ou, pour un essai, avec la variable `TITANFOX_MCP_PORT`.
Le serveur écoute sur `http://127.0.0.1:47800/mcp` (transport HTTP, JSON-RPC),
refuse les requêtes venues d'une page web et exige l'en-tête
`Authorization: Bearer <jeton>`, le jeton étant dans `data/mcp-token`.

Outils : `get_state`, `list_tabs`, `open_tab`, `close_tab`, `activate_tab`,
`navigate`, `reload`, `go_back`, `go_forward`, `hibernate_tab`, `eval_js`
(exécute du JavaScript dans la page et renvoie sa valeur), `screenshot` (image PNG).

## Feuille de route

- VPN WireGuard/OpenVPN limité au navigateur.
- Synchronisation entre appareils (onglets, marque-pages, historique).
- Android : GPUI n'a pas de backend Android ; il faudra une interface dédiée
  autour de Servo avant de pouvoir y compiler TitanFox (et d'ajouter le job CI).
- Linux et macOS : intégration de la zone de rendu dans la fenêtre.

## Crédits

Logo : illustration fournie par l'auteur du projet (source : `shell/assets/logo.webp`,
icônes produites par `tools/icongen`). Icônes de l'interface : Material Symbols (Google, Apache 2.0). Le champ de texte dérive de
l'exemple `input.rs` de GPUI (Zed Industries, Apache 2.0).
