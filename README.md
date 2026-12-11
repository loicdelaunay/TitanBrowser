# TitanFox

Navigateur web léger : interface Material Design 3 dessinée avec [GPUI](https://gpui.rs),
pages rendues par [Servo](https://servo.org). Écrit en Rust.

État : prototype fonctionnel sous Windows. L'architecture vise aussi Linux,
macOS et Android, qui ne sont pas encore compilés ni testés.

## Ce qui fonctionne

- Onglets (en haut ou dans un rail latéral repliable), navigation, barre d'adresse et recherche.
- Thèmes Material 3 : clair, sombre ou système ; couleur dynamique (accentuation
  du système) ou choisie ; cinq styles de palette ; trois niveaux de contraste.
- Bloqueur de publicités (adblock-rust, listes EasyList et EasyPrivacy mises en cache).
- Marque-pages et historique locaux (SQLite), avec recherche.
- Choix du GPU (préférence Windows par exécutable, appliquée au redémarrage).

## Architecture

Deux exécutables, installés côte à côte :

| Dossier | Exécutable | Rôle |
| --- | --- | --- |
| `shell/` | `titanfox` | Fenêtre, onglets, réglages, stockage (GPUI) |
| `engine/` | `titanfox-engine` | Rendu des pages et bloqueur (Servo) |
| `shared/ipc/` | — | Messages échangés entre les deux |

Servo et GPUI exigent des versions incompatibles d'ICU4X : ils ne peuvent pas
partager un `Cargo.lock`, donc `engine/` est un workspace Cargo séparé. Le shell
lance le moteur et lui parle par une connexion TCP locale authentifiée par un
jeton (un message JSON par ligne). Sous Windows, le moteur affiche les pages
dans une fenêtre sans bordure possédée par celle du shell et posée sur la zone
de page.

## Compiler

Prérequis sous Windows : Rust (la version est épinglée par `rust-toolchain.toml`)
et Visual Studio avec les outils C++, le SDK Windows et ATL.

```powershell
cargo build -p titanfox            # shell
cargo build --manifest-path engine/Cargo.toml   # moteur (≈ 15 min la première fois)
target\debug\titanfox.exe
```

Tests : `cargo test --workspace`, puis `cargo test` dans `engine/`.

Le profil utilisateur est dans `%LOCALAPPDATA%\TitanFox` ; la variable
`TITANFOX_PROFILE_DIR` permet d'en utiliser un autre.

## Feuille de route

- Serveur MCP pour piloter le navigateur.
- Mode portable : base SQLite à côté de l'exécutable (cache, onglets hibernés).
- Import des marque-pages de Chrome et de Firefox.
- CI (Windows, puis Android) et mise à jour automatique depuis les releases GitHub.
- Lancement en arrière-plan, applications web installables (PWA).
- VPN WireGuard/OpenVPN limité au navigateur.
- Synchronisation entre appareils (onglets, marque-pages, historique).

## Crédits

Icônes : Material Symbols (Google, Apache 2.0). Le champ de texte dérive de
l'exemple `input.rs` de GPUI (Zed Industries, Apache 2.0).
