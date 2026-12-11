# TitanFox

Navigateur web léger : interface Material Design 3 dessinée avec [GPUI](https://gpui.rs),
pages rendues par [Servo](https://servo.org). Écrit en Rust.

État : prototype fonctionnel sous Windows. L'architecture vise aussi Linux,
macOS et Android, qui ne sont pas encore compilés ni testés.

## Ce qui fonctionne

- Onglets (en haut ou dans un rail latéral repliable), navigation, barre d'adresse et recherche.
- Thèmes Material 3 : clair, sombre ou système ; couleur dynamique (accentuation
  du système) ou choisie ; cinq styles de palette ; trois niveaux de contraste.
- Bloqueur de publicités (adblock-rust, listes EasyList et EasyPrivacy).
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

Deux exécutables, installés côte à côte :

| Dossier | Exécutable | Rôle |
| --- | --- | --- |
| `shell/` | `titanfox` | Fenêtres, onglets, réglages, stockage (GPUI) |
| `engine/` | `titanfox-engine` | Rendu des pages et bloqueur (Servo) |
| `shared/ipc/` | — | Messages échangés entre les deux |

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
cargo build -p titanfox                          # shell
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

Icônes : Material Symbols (Google, Apache 2.0). Le champ de texte dérive de
l'exemple `input.rs` de GPUI (Zed Industries, Apache 2.0).
