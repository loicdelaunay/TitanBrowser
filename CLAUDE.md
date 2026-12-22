# TitanFox — consignes de travail

## Branches
- **`develop`** : branche de travail par défaut. Tous les commits vont ici et y sont poussés (le workflow `CI` teste et compile chaque poussée, sans rien publier).
- **`main`** : branche publiée. On n'y touche que sur demande explicite (« commit sur main », « mets en prod »…) : fusionner alors `develop` dans `main` et pousser `main`.
- Chaque poussée sur `main` lance le workflow `Release` : tests, compilation Windows et publication d'une Release GitHub. Les navigateurs installés la trouvent dans l'heure et proposent la mise à jour.

## Plateformes
- Par défaut, chaque Release ne construit que Windows (et le serveur de synchronisation, Windows et Linux).
- macOS (aperçu) seulement sur demande explicite (« build pour macOS ») : fusionner dans `main` avec `git merge --no-ff develop` et un message contenant `[macos]`. Le job s'ajoute à la Release sans la bloquer.
- macOS pour une version déjà publiée (rien de nouveau à publier) : lancer à la main le workflow `Release` sur `develop` avec `macos=true` et `existing_tag=vX.Y.Z` ; l'application est compilée depuis le code de cette étiquette et ajoutée à sa Release.
- Android (application dédiée, dossier `android/`) seulement sur demande explicite (« build pour Android ») : comme macOS, `git merge --no-ff develop` avec `[android]` dans le message (les deux peuvent se cumuler). L'APK s'ajoute à la Release sans la bloquer ; il faut les secrets `ANDROID_KEYSTORE` et `ANDROID_KEYSTORE_PASSWORD` (voir `android/README.md`).

## Addons
- Sources dans `addons/<id>/`, publiées dans `addons/catalogue/v1/` : `cargo run -p titanfox-addons --example catalogue` après chaque changement. Une version publiée ne change plus : augmenter `version` dans son `addon.json`.
- Les navigateurs lisent le catalogue sur `main` (au démarrage, puis toutes les six heures) et mettent à jour les addons livrés ou venus du catalogue.
- « publie les addons » : sur `main`, `git checkout develop -- addons`, commit et poussée, puis ramener `main` dans `develop` (`git merge main`) pour éviter un conflit à la prochaine publication. Une poussée qui ne touche que `addons/` ne crée pas de version du navigateur.

## Versions
- Sans rien changer, chaque Release prend la dernière version publiée + 1 (`0.4.1` → `0.4.2`) et ses notes sont la liste des commits.
- Pour une version choisie : changer `version` dans `shell/Cargo.toml` et ajouter sa section `## X.Y.Z — AAAA-MM-JJ` en tête de `CHANGELOG.md` (un paragraphe de résumé, affiché dans la notification de mise à jour, puis les sections `###`).
- Détails : `README_TECHNICAL.md`, section « Publication automatique ».

## Compte rendu
- Après toute modification, terminer la réponse en disant quelles plateformes sont touchées : Windows, macOS, Android, serveur de synchronisation (Windows et Linux) ; « aucune » pour la seule documentation.
- Pour chacune, dire si c'est déjà publié ou seulement sur `develop` (publication : « commit sur main » ; macOS et Android : seulement si demandés).
- Repères : `shell/`, `webview/` → ordinateur (Windows ; macOS pour `shell/src/webkit.rs` et le code commun du shell) ; `engine/` → moteur Servo (Windows, macOS) ; `android/` → Android ; `server/` → serveur ; `shared/core`, `shared/core-ffi`, `shared/pages`, `shared/addons`, `addons/` → ordinateur et Android ; `shared/ipc`, `shared/host` → ordinateur.

## Langue
- Code commenté, messages de commit, interface et documentation en français.
