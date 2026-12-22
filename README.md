<p align="center">
  <img src="shell/assets/titanfox-256.png" width="140" alt="Logo TitanFox">
</p>

<h1 align="center">TitanFox</h1>

<p align="center">
  <strong>Le navigateur web rapide, élégant et respectueux de votre vie privée — pensé pour le confort au quotidien.</strong>
</p>

<p align="center">
  <a href="https://github.com/loicdelaunay/TitanBrowser/releases/latest">
    <img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger-v0.4.0%20(Windows%20x64)-FF7A1A?style=for-the-badge&logo=windows" alt="Télécharger TitanFox v0.4.0">
  </a>
  <a href="README_TECHNICAL.md">
    <img src="https://img.shields.io/badge/Documentation-Technique-2563EB?style=for-the-badge&logo=rust" alt="Documentation technique">
  </a>
  <img src="https://img.shields.io/badge/Mode-100%25%20Portable-10B981?style=for-the-badge" alt="100% Portable">
</p>

---

**TitanFox** réunit dans une interface **Material Design 3** ultra-fluide (écrite en Rust) tout ce qui manque aux navigateurs classiques — **sans compte obligatoire, sans publicité, sans crypto-gadgets et sans ralentir votre PC**.

- **Prêt en une seconde** : dézippez et lancez, rien à installer (100 % portable, emportable sur clé USB).
- **100 % compatible avec tous vos sites et vos extensions Chrome** grâce au moteur **WebView2 (Chromium)** activé par défaut — et vous pouvez même basculer sur le moteur Rust **Servo** en un clic.
- **Zéro éblouissement la nuit** grâce au **Mode sombre automatique** intégré (façon Dark Reader) et à la protection **anti-flashs blancs**.
- **Vie privée protégée par défaut** : bloqueur de publicités et traqueurs natif (**126 244 règles actives**), nettoyage des liens espions et protection anti-empreinte.

> **Vous êtes développeur ou curieux de l'architecture ?** Consultez la [**Documentation technique (`README_TECHNICAL.md`)**](README_TECHNICAL.md) (architecture multi-processus GPUI / WebView2 / Servo, IPC, SQLite, serveur MCP et compilation).

---

## Aperçu des fonctionnalités

### 1. Une page d'accueil utile et modulable (« Bento Flow »)
Dès l'ouverture d'un nouvel onglet, retrouvez l'essentiel sur un tableau de bord clair et entièrement configurable : **météo locale en direct avec prévisions sur 4 jours**, **accès rapides épinglables**, **horloge & rappel**, **tâches rapides** et **statistiques de protection**.

<p align="center">
  <img src="docs/screenshots/01-home-bento-flow.png" alt="Page d'accueil Bento Flow de TitanFox" width="95%">
</p>

---

### 2. Onglets colorés & Panneau latéral (PC ou Smartphone)
- **Onglets connectés intelligents** : l'onglet actif se fond dans la barre d'outils, et tous deux prennent avec la barre de favoris une teinte légère de la couleur du site (PWA, favicon ou thème de page).
- **Groupes d'onglets & sélection multiple** : regroupez vos onglets par couleurs comme dans Chrome, sélectionnez plusieurs onglets avec `Ctrl` ou `Maj` et glissez-déposez vos onglets d'une fenêtre à l'autre.
- **Panneau latéral à 3 états** *(masqué → barre d'icônes → panneau ouvert)* : gardez vos messageries, notes ou docs à portée de clic à gauche — en **affichage PC** ou en **mode Mobile avec cadre smartphone** (4 tailles d'écran), en poussant la page ou par-dessus, avec maintien actif et mise en avant des notifications.

<p align="center">
  <img src="docs/screenshots/02-colored-tabs-sidepanel.png" alt="Onglet coloré connecté et panneau latéral en mode smartphone" width="95%">
</p>

---

### 3. Mode sombre automatique (façon Dark Reader) & Anti-flashs blancs
Fini les sites tout blancs qui éblouissent le soir : TitanFox détecte automatiquement les pages claires et les convertit à la volée en thème sombre confortable — tout en préservant les photos, les vidéos et les couleurs importantes.

- **5 algorithmes rapides** : *Dynamique* (intelligent), *Filtre GPU*, *Filtre+*, *Statique* et *Atténué*.
- **Protection anti-flashs blancs** : supprime l'éclair blanc au chargement des pages.
- **Mémorisation par site & plage horaire automatique** : activez le mode sombre uniquement le soir (ex. `20:00 → 07:00`) et ajustez chaque site en un clic depuis l'icône lune à côté du bouclier.

<p align="center">
  <img src="docs/screenshots/03-dark-mode-reader.png" alt="Mode sombre intégré sur Wikipédia en mode Clair" width="95%">
</p>

---

### 4. Interface sur mesure, Vie privée blindée & Téléchargements turbo
Tout est centralisé dans des **Réglages** clairs avec barre de recherche : thèmes Material Design 3 (clair, sombre, couleur d'accentuation Windows, 5 styles de palette, densité d'affichage, onglets horizontaux ou verticaux, largeur de la barre d'adresse).

<p align="center">
  <img src="docs/screenshots/04-settings-appearance.png" alt="Réglages Material Design 3 de TitanFox" width="95%">
</p>

Et bien plus encore, **directement intégré sans extension à ajouter** :
- **Bouclier de confidentialité (façon Brave Shields)** : bloqueur de publicités & traqueurs natif (**EasyList**, **EasyPrivacy**, **Liste FR** + 9 autres listes au choix), suppression des paramètres espions (`utm_*`, `fbclid`, `gclid`), HTTPS automatique, anti-empreinte (Canvas/WebGL/Audio), Global Privacy Control, blocage `sendBeacon` et protection fuites IP WebRTC.
- **Extensions du Chrome Web Store** : installez Bitwarden, uBlock ou vos extensions favorites en un clic, épinglez-les dans la barre d'outils et ouvrez leurs popups directement.
- **Gestionnaire de téléchargements avancé (`Ctrl+J`)** : accélération **multi-segments** avec pause/reprise et prise en charge native des **liens `magnet:` et fichiers `.torrent`**.
- **Économiseur de mémoire intégré** : les onglets d'arrière-plan sont suspendus (page intacte ; sur Mac, leurs vidéos et sons muets sont mis en pause) et ne sont déchargés que si la mémoire manque, les plus anciens d'abord, jamais avec un formulaire en cours, et rouverts à la même position (option *« Ne jamais mettre en veille »* par onglet) ; mode basse mémoire.
- **Confort complet** : navigation privée (`Ctrl+Maj+N`), applications web (PWA) avec raccourci Démarrer, lecteur PDF & impression (`Ctrl+P`), zoom mémorisé par site, contrôle du son par onglet, import des favoris depuis Chrome/Edge/Brave/Firefox/Opera/Vivaldi, et définition comme navigateur par défaut Windows.

---

### 5. Synchronisation sur votre propre serveur

- **Votre serveur, vos données** : un serveur de synchronisation auto-hébergé (`titanfox-sync`, un exécutable Windows ou Linux, une configuration JSON, une base SQLite), joint à chaque version. Voir [server/README.md](server/README.md).
- **Chiffrement de bout en bout** : onglets, historique et favoris sont chiffrés dans le navigateur ; le serveur ne peut pas les lire.
- **Onglets** : retrouvez ceux de vos autres appareils (ouvrir, fermer à distance, « Envoyer vers… »), ou gardez les mêmes partout en mode miroir ; instantanés automatiques et sessions nommées à rouvrir où vous voulez.
- **Au choix, en détail** : historique (et son ancienneté), favoris, réglages, zoom et autorisations des sites, applications installées.
- **Compte créé depuis le navigateur** (inscription libre, sur invitation ou fermée), clé de secours en cas d'oubli du mot de passe.

### 6. Sur Android aussi

L'application Android (Android 12 et plus) reprend l'esprit de Chrome sur
téléphone avec les couleurs de TitanFox : barre d'outils teintée de la
couleur du site, onglets en grille, en barre ou sur le côté, barre
d'adresse en haut ou en bas.

- **Téléphones pliables** : une disposition propre à l'écran déplié, le
  mode table (page en haut, commandes en bas quand le téléphone est posé à
  moitié plié) et le mode livre : les onglets d'un côté de la charnière et
  la page de l'autre, ou deux onglets côte à côte ; il se déclenche à
  moitié plié, déplié, ou sur tout écran large, au choix. Posé à moitié
  plié, le bas de l'écran devient un pupitre : commandes de la vidéo de la
  page, actions et onglets.
- **Téléchargements** en plusieurs segments avec reprise et **torrents**,
  comme sur ordinateur ; **mode lecture** ; autorisations des sites
  mémorisées et synchronisées.
- **Groupes d'onglets et appui long** comme Chrome (afficher à côté,
  grouper, fermer) ; deux onglets côte à côte sur écran large ; onglets à
  gauche ou à droite, ou barre « à portée de pouce » tout en bas.
- **Bloqueur de publicités et mode sombre des pages** identiques à
  l'ordinateur (même code, mêmes listes, mêmes cinq algorithmes), réglables
  site par site depuis le bouclier de la barre d'adresse ; publicités des
  vidéos YouTube retirées.
- **Navigation privée** avec ses propres réglages au choix (moteur,
  bloqueur, mode sombre, cookies, lecture automatique) ; lecture
  automatique des vidéos « sans son seulement » comme Chrome.
- **Synchronisation** avec votre serveur, comme sur ordinateur : onglets
  des autres appareils, sessions, historique, favoris et réglages.
- **Mises à jour intégrées** depuis GitHub.

L'APK `TitanFox-android.apk` est joint aux versions construites pour
Android (page des Releases).

## Comparatif : TitanFox vs Chrome vs Firefox vs Brave

| Fonctionnalité | **TitanFox 0.4** | **Google Chrome** | **Mozilla Firefox** | **Brave** |
| --- | :---: | :---: | :---: | :---: |
| **Bloqueur de pubs & traqueurs natif** | ✅ Natif (`adblock-rust`, 12 listes) | ❌ Aucun | ⚠️ Traqueurs seuls (pas de pubs) | ✅ Natif (Brave Shields) |
| **Mode sombre auto (façon Dark Reader) + Anti-flash** | ✅ Natif (5 modes + horaire + par site) | ❌ Extension requise | ❌ Extension requise | ❌ Basique / expérimental |
| **Panneau latéral multi-sites + mode Smartphone** | ✅ Natif (PC, 4 tailles mobile, cadre) | ❌ Limité (favoris/lecture) | ⚠️ Basique (sans mode mobile) | ⚠️ Basique (sans mode mobile) |
| **Onglets colorés selon la page** | ✅ Natif (PWA → Favicon → Site) | ❌ Non | ❌ Extension requise | ❌ Non |
| **Groupes d'onglets & sélection multiple** | ✅ Natif (9 couleurs + inter-fenêtres) | ✅ Natif | ⚠️ En déploiement | ✅ Natif |
| **Page d'accueil widgets (Météo, Tâches, Accès)** | ✅ Natif (Bento Flow) | ❌ Minimale | ⚠️ Basique | ⚠️ Sponsorisée / Actualités |
| **Téléchargements multi-segments + Torrents** | ✅ Natif (`magnet:` & `.torrent`) | ❌ Simple HTTP | ❌ Simple HTTP | ⚠️ WebTorrent uniquement |
| **Extensions Chrome Web Store** | ✅ Natif (via WebView2) | ✅ Natif | ❌ Store Firefox uniquement | ✅ Natif |
| **Double moteur de rendu (Chromium + Servo)** | ✅ Bascule en 1 clic | ❌ Chromium seul | ❌ Gecko seul | ❌ Chromium seul |
| **Mode 100 % portable (clé USB)** | ✅ Par défaut | ❌ Installation système | ❌ Version tierce requise | ❌ Installation système |
| **Sans compte, sans pub, sans crypto/bloat** | ✅ 100 % épuré | ❌ Compte Google / suivi | ⚠️ Pocket / sponsors | ❌ Crypto Wallet / Rewards / IA |
| **Mise en veille des onglets (Hibernation)** | ✅ Natif + par onglet | ✅ Memory Saver | ✅ Automatique | ✅ Memory Saver |

---

## Benchmarks

### Protocole & Machine de test
Les mesures locales ci-dessous ont été réalisées le **12 décembre 2026** sur la même machine avec des **profils vierges et isolés** (zéro extension, zéro cache préalable, somme complète de l'arbre de processus incluant tous les sous-processus moteurs) :
- **Machine** : Intel Core i7-14700K · 64 Go RAM · Windows 11 Pro (x64)
- **Pages des tests** :
  - *1 onglet* : `example.com` (mesuré après stabilisation)
  - *5 onglets* : `example.com`, `en.wikipedia.org/wiki/Rust_(programming_language)`, `github.com/loicdelaunay/TitanBrowser`, `rust-lang.org`, `news.ycombinator.com`
- **Transparence** : **TitanFox (WebView2)**, **TitanFox (Servo)** et **Google Chrome 159.0.8154.58** ont été mesurés **directement sur cette machine**. Firefox et Brave n'étant pas installés sur ce poste de test, leurs colonnes indiquent des **ordres de grandeur de référence** issus de leurs architectures Windows x64 (identifiés par `*`).

### Résultats mesurés

| Métrique | **TitanFox 0.4 (WebView2)** *(mesuré)* | **TitanFox 0.4 (Servo)** *(mesuré)* | **Google Chrome 159** *(mesuré)* | **Firefox*** *(référence)* | **Brave*** *(référence)* |
| --- | :---: | :---: | :---: | :---: | :---: |
| **Taille sur disque** | **49,5 Mo** *(170,8 Mo pack double moteur)* | **158,1 Mo** *(moteur Rust inclus)* | 531,5 Mo | ~260 Mo* | ~490 Mo* |
| **Démarrage à froid** *(médiane, 3 essais)* | **74 ms** *(81 / 74 / 73)* | **74 ms** *(79 / 74 / 73)* | 169 ms *(196 / 169 / 168)* | ~220–350 ms* | ~180–260 ms* |
| **RAM — 1 onglet** *(Working Set / Privée)* | **449,5 Mo** / **243,5 Mo** *(8 proc.)* | **297,8 Mo** / **223,0 Mo** *(2 proc.)* | 717,9 Mo / 362,1 Mo *(13 proc.)* | ~380–520 Mo* | ~550–700 Mo* |
| **RAM — 5 onglets actifs** *(Working Set / Privée)* | **915,2 Mo** / **515,9 Mo** *(12 proc.)* | **631,7 Mo** / **531,5 Mo** *(2 proc.)* | 1 048,7 Mo / 521,1 Mo *(17 proc.)* | ~750–980 Mo* | ~950–1 150 Mo* |
| **RAM — 5 onglets (4 en veille)** *(Working Set / Privée)* | **531,8 Mo** / **304,2 Mo** *(-42 %)* | **485,1 Mo** / **366,9 Mo** *(-23 %)* | — *(non déclenché)* | — | — |
| **Règles anti-pubs/traqueurs actives d'office** | **126 244** | **126 244** | 0 | Liste Disconnect | ~120 000+ |

> **En résumé sur les mesures directes face à Chrome 159 :**
> - **2,3× plus rapide** à ouvrir sa fenêtre à froid (`74 ms` contre `169 ms`) grâce à son interface native GPUI compilée en Rust.
> - **37 % à 58 % de RAM en moins** sur un onglet (`449 Mo` WebView2 / `298 Mo` Servo contre `718 Mo` pour Chrome).
> - **-42 % de mémoire libérée instantanément** lorsque les onglets d'arrière-plan passent en veille (`915 Mo → 532 Mo`).
> - **10,7× plus léger sur disque** en configuration WebView2 (`49,5 Mo` contre `531,5 Mo` pour Chrome).

---

## Télécharger et installer (Windows 10 / 11)

1. Téléchargez **`TitanFox-windows-x64.zip`** depuis la [**dernière Release GitHub**](https://github.com/loicdelaunay/TitanBrowser/releases/latest).
2. Extrayez l'archive dans le dossier de votre choix (par exemple `C:\Apps\TitanFox` ou une clé USB).
3. Lancez **`titanfox.exe`** — c'est prêt !

- **Personnaliser les sites avec des addons** : *Réglages › Addons*. Un premier est livré, pour YouTube Music (sans publicité, paroles synchronisées). Pour en écrire : [`addons/README.md`](addons/README.md).
- **Ouvrir un fichier de l'ordinateur** : collez son chemin dans la barre d'adresse, ou Ctrl+O.
- **Importer vos favoris** : allez dans *Réglages › Marque-pages* pour récupérer vos favoris Chrome, Edge, Brave, Firefox, Opera ou Vivaldi en un clic.
- **Définir comme navigateur par défaut** : un bouton dédié est disponible dans *Réglages › Démarrage*.
- **Mises à jour automatiques** : TitanFox cherche les nouvelles versions sur GitHub toutes les heures (fréquence réglable), les télécharge en arrière-plan et les annonce par une notification en haut à droite (*Voir plus* pour le détail des changements) ; un clic sur *Redémarrer* les installe.

---

## Aller plus loin

- [**Documentation technique (`README_TECHNICAL.md`)**](README_TECHNICAL.md) — architecture multi-processus, protocole IPC, occlusion Windows, SQLite, serveur MCP, compilation Rust et contribution.
- [**Journal des modifications (`CHANGELOG.md`)**](CHANGELOG.md) — historique complet des versions.
