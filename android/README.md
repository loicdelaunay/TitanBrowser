# TitanFox pour Android

Application Android native de TitanFox : interface Jetpack Compose
(Material 3) aux couleurs du navigateur pour ordinateur, moteur WebView
d'Android, et le même cœur Rust pour la synchronisation et la base locale.

- Android 12 (API 31) et plus ; ARM 64 bits (téléphones). Les versions de
  test contiennent aussi x86_64 (émulateurs, Chromebook) ; la version
  publiée, non, pour un APK deux fois plus léger.
- Paquet : `io.github.loicdelaunay.titanfox` (`.debug` pour les versions de test).
- Version : celle de `shell/Cargo.toml` (la même que sur ordinateur).

## Organisation

| Dossier | Rôle |
| --- | --- |
| `app/src/main/java/.../browser/` | Onglets, WebView, fenêtres surgissantes, téléchargements, autorisations, captures de page, notifications des sites |
| `app/src/main/java/.../passwords/` | Mots de passe : clé du coffre dans le Keystore, état des panneaux, presse-papiers |
| `app/src/main/java/.../ui/` | Interface : barre d'outils, onglets (grille, barre, côté), dispositions pliables, réglages |
| `app/src/main/java/.../sync/` | Synchronisation : appels au cœur Rust, compte chiffré par le Keystore |
| `app/src/main/java/.../update/` | Mises à jour depuis les Releases GitHub |
| `app/src/test/` | Captures d'écran de l'interface (Robolectric + Roborazzi) |
| `../shared/core-ffi/` | Pont Rust ↔ Kotlin (UniFFI) vers `shared/core` |

La construction compile le cœur Rust avec `cargo-ndk` (profil `android`
du `Cargo.toml` racine, orienté taille : `opt-level = "s"`, LTO complète,
une seule unité de génération) puis génère ses liaisons Kotlin avec
UniFFI : rien n'est copié à la main.

## Compiler

Prérequis : JDK 21, SDK Android (plateforme 37.2, NDK 29.0.14206865),
Rust (`rust-toolchain.toml`) avec les cibles Android, et `cargo-ndk` :

```bash
rustup target add aarch64-linux-android x86_64-linux-android
```

```bash
cargo install cargo-ndk
```

APK de test (clé de débogage) :

```bash
cd android && ./gradlew :app:assembleDebug
```

ABI compilés : `arm64-v8a` et `x86_64` pour les tâches de test, `arm64-v8a`
seul pour les tâches `…Release`. Pour imposer la liste (par exemple un seul
ABI, pour aller plus vite) : `-Ptitanfox.abis=arm64-v8a`.

Captures d'écran (téléphone, pliable déplié, modes table et livre, livre à deux pages) dans
`app/src/test/snapshots/` :

```bash
cd android && ./gradlew :app:testDebugUnitTest -Proborazzi.test.record=true
```

## Signature

Android n'installe une mise à jour que si elle est signée avec **la même
clé** que la version installée. La clé de TitanFox est donc fixe ; la
perdre oblige chaque utilisateur à désinstaller puis réinstaller
l'application. Gardez-en une copie hors de GitHub.

Dans GitHub : *Settings › Secrets and variables › Actions › New repository secret* :

- `ANDROID_KEYSTORE` : le fichier `.jks` encodé en Base64 (sur une seule ligne) ;
- `ANDROID_KEYSTORE_PASSWORD` : son mot de passe (le même pour la clé, alias `titanfox`).

Pour signer une version locale, créer `android/keystore.properties` (ignoré
par git) :

```properties
storeFile=/chemin/vers/titanfox-release.jks
storePassword=…
keyAlias=titanfox
keyPassword=…
```

puis `./gradlew :app:assembleRelease`.

## Publier

Comme macOS, l'APK n'est construit que sur demande : le message du commit
poussé sur `main` doit contenir `[android]` (ou cocher l'option du
lancement manuel du workflow *Release*). L'APK `TitanFox-android.apk` est
ajouté à la Release une fois la version Windows publiée. Les téléphones
le trouvent ensuite d'eux-mêmes (*Réglages › Mises à jour*).

Le workflow *CI* vérifie aussi l'application sur demande (`[android]`
dans le message d'un commit poussé sur `develop`) : APK de test et
captures d'écran en artefacts.

## Première installation

Télécharger `TitanFox-android.apk` depuis la page des Releases avec le
téléphone, l'ouvrir et autoriser l'installation depuis le navigateur
utilisé. Les mises à jour suivantes se font depuis TitanFox (Android
demande une fois l'autorisation d'installer des applications).

## Essai sur un appareil ou un émulateur

Les tests ordinaires remplacent la WebView. `android/essai/essai.py` installe
l'APK de test (adb) et ouvre de vraies pages : réseau local en http, site
public en http, certificat refusé, adresse introuvable, mot de passe enregistré
puis rempli, page capturée, notification d'un site, script utilisateur installé. La CI le lance sur un
téléphone émulé quand Android est demandé (`[android]`).
