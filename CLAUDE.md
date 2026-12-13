# TitanFox — consignes de travail

## Branches
- **`develop`** : branche de travail par défaut. Tous les commits vont ici et y sont poussés (le workflow `CI` teste et compile chaque poussée, sans rien publier).
- **`main`** : branche publiée. On n'y touche que sur demande explicite (« commit sur main », « mets en prod »…) : fusionner alors `develop` dans `main` et pousser `main`.
- Chaque poussée sur `main` lance le workflow `Release` : tests, compilation Windows et publication d'une Release GitHub. Les navigateurs installés la trouvent dans l'heure et proposent la mise à jour.

## Plateformes
- Par défaut, chaque Release ne construit que Windows (et le serveur de synchronisation, Windows et Linux).
- macOS (aperçu) seulement sur demande explicite (« build pour macOS ») : fusionner dans `main` avec `git merge --no-ff develop` et un message contenant `[macos]`. Le job s'ajoute à la Release sans la bloquer.
- Android (application dédiée, dossier `android/`) seulement sur demande explicite (« build pour Android ») : comme macOS, `git merge --no-ff develop` avec `[android]` dans le message (les deux peuvent se cumuler). L'APK s'ajoute à la Release sans la bloquer ; il faut les secrets `ANDROID_KEYSTORE` et `ANDROID_KEYSTORE_PASSWORD` (voir `android/README.md`).

## Versions
- Sans rien changer, chaque Release prend la dernière version publiée + 1 (`0.4.1` → `0.4.2`) et ses notes sont la liste des commits.
- Pour une version choisie : changer `version` dans `shell/Cargo.toml` et ajouter sa section `## X.Y.Z — AAAA-MM-JJ` en tête de `CHANGELOG.md` (un paragraphe de résumé, affiché dans la notification de mise à jour, puis les sections `###`).
- Détails : `README_TECHNICAL.md`, section « Publication automatique ».

## Langue
- Code commenté, messages de commit, interface et documentation en français.
