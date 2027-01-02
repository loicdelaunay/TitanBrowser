<p align="center">
  <img src="shell/assets/titanfox-256.png" width="120" alt="Logo de TitanFox">
</p>

<h1 align="center">TitanFox</h1>

<p align="center">
  <strong>Le navigateur qui a déjà tout ce que vous ajoutez aux autres.</strong><br>
  Bloqueur de publicités, mode sombre partout, torrents, téléphone dans un panneau, synchronisation chez vous :<br>
  intégrés, réglables, sans compte et sans rien à installer.
</p>

<p align="center">
  <a href="https://github.com/loicdelaunay/TitanBrowser/releases/latest"><img src="https://img.shields.io/github/v/release/loicdelaunay/TitanBrowser?style=for-the-badge&label=T%C3%A9l%C3%A9charger&color=FF7A1A" alt="Télécharger la dernière version"></a>
  <img src="https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Android-2563EB?style=for-the-badge" alt="Windows, macOS et Android">
  <a href="README_TECHNICAL.md"><img src="https://img.shields.io/badge/Documentation-technique-475569?style=for-the-badge&logo=rust" alt="Documentation technique"></a>
</p>

<p align="center">
  <img src="docs/screenshots/barre-unique.webp" alt="TitanFox avec l'adresse, les outils et les onglets sur une seule ligne" width="96%">
</p>

- **Tous vos sites marchent** : les pages s'affichent avec Chromium sous Windows, WebKit sur Mac, la WebView d'Android sur téléphone.
- **Rien à installer** sous Windows : dézippez, lancez. Tout tient dans un dossier, même sur une clé USB.
- **Une interface légère**, écrite en Rust, distincte des pages.

<details>
<summary><b>Sommaire</b></summary>

[Une seule ligne](#1-une-seule-ligne-pour-ladresse-et-les-onglets) · [Onglets](#2-des-onglets-qui-se-rangent-et-se-retrouvent) · [Publicités](#3-les-publicités-et-les-onglets-quelles-ouvrent) · [Mode sombre](#4-le-mode-sombre-sur-tous-les-sites) · [Téléphone](#5-un-téléphone-dans-un-panneau) · [Téléchargements](#6-des-téléchargements-en-morceaux-et-les-torrents) · [Addons](#7-des-addons-qui-changent-les-sites) · [Accueil](#8-un-accueil-utile-une-recherche-qui-trouve) · [Synchronisation](#9-la-synchronisation-chez-vous) · [Lire et traduire](#10-lire-traduire-se-connecter) · [Android](#11-sur-android-même-pliable) · [Tout le reste](#tout-le-reste) · [Comparatif](#comparatif) · [Performances](#performances) · [Installer](#installer)

</details>

---

## 1. Une seule ligne pour l'adresse et les onglets

Adresse, outils et onglets partagent la même ligne : la page gagne toute une barre de hauteur. Les onglets vont à droite ou à gauche, et la séparation se glisse pour partager la largeur.

<p align="center">
  <img src="docs/screenshots/barre-unique-gauche.webp" alt="Barre unique avec les onglets à gauche" width="92%">
</p>

> **Ailleurs** : Chrome, Edge, Firefox et Brave proposent des onglets en haut ou sur le côté, pas sur la ligne de l'adresse. TitanFox fait les trois.

**Sur Mac**, le mode *bord à bord* va plus loin : la barre prend la place de celle des menus, l'adresse d'un côté de l'encoche et les onglets de l'autre, avec l'heure et la batterie.

## 2. Des onglets qui se rangent et se retrouvent

<p align="center">
  <img src="docs/screenshots/onglets-carte.webp" alt="Groupes d'onglets et carte au survol avec aperçu, mémoire et processeur" width="92%">
</p>

- **Survol** : aperçu de la page, mémoire et processeur utilisés, sans attendre.
- **Groupes** en neuf couleurs, sélection de plusieurs onglets, glisser d'une fenêtre à l'autre.
- **Couleur du site** sur l'onglet et la barre d'outils, au choix.
- **Colonne sur le côté**, complète ou réduite aux icônes.
- **Fenêtres fermées** : la flèche à gauche des onglets garde les vingt dernières, avec tous leurs onglets.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/onglets-cote.webp" alt="Onglets en colonne sur le côté"></td>
    <td width="50%"><img src="docs/screenshots/fenetres-fermees.webp" alt="Menu des fenêtres ouvertes et fermées"></td>
  </tr>
  <tr>
    <td align="center"><sub>Onglets sur le côté</sub></td>
    <td align="center"><sub>Fenêtres ouvertes et fermées</sub></td>
  </tr>
</table>

> **Ailleurs** : les groupes et les onglets sur le côté existent partout. Les fenêtres fermées, elles, se cherchent dans l'historique ; ici, elles s'échangent d'un clic avec les onglets en cours, qui restent dans la liste.

## 3. Les publicités, et les onglets qu'elles ouvrent

<p align="center">
  <img src="docs/screenshots/bouclier.webp" alt="Panneau du bouclier : domaines bloqués et onglet publicitaire arrêté" width="92%">
</p>

- **Environ 127 000 règles actives** dès le premier lancement (EasyList, EasyPrivacy, Liste FR), neuf autres listes au choix et vos propres règles.
- **Onglets publicitaires arrêtés avant de s'ouvrir**, même quand leur adresse n'est dans aucune liste. Vous ne changez pas de page ; un avis permet de les ouvrir quand même.
- **Masquer un élément** : pointez, élargissez au besoin, masquez. Il reste caché à chaque visite.
- **Bloquer une page ou un site** d'un clic.
- **Vie privée** : liens débarrassés de leurs mouchards (`utm_*`, `fbclid`…), HTTPS d'office, protection contre l'empreinte et les fuites d'adresse IP, cookies tiers au choix.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/onglet-bloque.webp" alt="Avis « Onglet bloqué » sous le bouclier"></td>
    <td width="50%"><img src="docs/screenshots/masquer-un-element.webp" alt="Choix d'un élément de la page à masquer"></td>
  </tr>
  <tr>
    <td align="center"><sub>Un clic piégé : l'onglet n'apparaît jamais</sub></td>
    <td align="center"><sub>Masquer un élément de la page</sub></td>
  </tr>
</table>

> **Ailleurs** : Brave a aussi un bloqueur complet. Chrome et Edge n'en ont pas ; Firefox sur ordinateur bloque les traqueurs, pas les publicités. Il faut une extension.

## 4. Le mode sombre sur tous les sites

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/sombre-avant.webp" alt="Une page claire"></td>
    <td width="50%"><img src="docs/screenshots/sombre-apres.webp" alt="La même page assombrie, avec le panneau de réglage"></td>
  </tr>
  <tr>
    <td align="center"><sub>Avant</sub></td>
    <td align="center"><sub>Après, et son panneau</sub></td>
  </tr>
</table>

- **Cinq méthodes** au choix, luminosité, contraste et sépia ; les images gardent leurs couleurs.
- **Par site**, et **par horaire** : de 20 h à 7 h, par exemple.
- **Plus d'éclair blanc** entre deux pages.

> **Ailleurs** : Chromium garde ce réglage dans ses options expérimentales, sans choix par site ; Firefox demande une extension.

## 5. Un téléphone dans un panneau

<p align="center">
  <img src="docs/screenshots/panneau-telephone.webp" alt="Un site en version mobile dans un téléphone, à côté d'une carte" width="92%">
</p>

Gardez une messagerie, des notes ou une encyclopédie à portée de main, en version ordinateur ou **dans un téléphone** (quatre tailles, avec ou sans cadre). Le panneau pousse la page ou passe par-dessus, reste actif, et signale ses notifications.

> **Ailleurs** : Edge a retiré son panneau latéral en juin 2026. Chrome, Firefox et Brave n'affichent pas de site en format téléphone à côté de la page.

## 6. Des téléchargements en morceaux, et les torrents

<p align="center">
  <img src="docs/screenshots/telechargements.webp" alt="Téléchargements en huit morceaux avec pause et reprise" width="92%">
</p>

- **Jusqu'à seize connexions par fichier**, avec pause et reprise, même après un redémarrage.
- **Liens `magnet:` et fichiers `.torrent`** ouverts directement.
- **Dossier fixe**, ou demande à chaque fichier.

> **Ailleurs** : Edge télécharge aussi en plusieurs connexions ; Chrome cache l'option. Aucun n'ouvre les torrents : Brave a retiré cette fonction en 2025.

## 7. Des addons qui changent les sites

De petits modules propres à TitanFox, à installer depuis *Réglages › Extensions et addons*. Ils se mettent à jour seuls et marchent aussi dans les applications web.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/addon-youtube.webp" alt="Panneau de téléchargement de l'addon YouTube"></td>
    <td width="50%"><img src="docs/screenshots/addon-youtube-music.webp" alt="Grand lecteur de l'addon YouTube Music, avec paroles"></td>
  </tr>
  <tr>
    <td align="center"><sub>YouTube : MP4 et MP3, toutes qualités</sub></td>
    <td align="center"><sub>YouTube Music : paroles au mot près</sub></td>
  </tr>
</table>

| Addon | Ce qu'il apporte |
|---|---|
| [**YouTube**](addons/youtube/README.md) | Téléchargement en MP4 (compression au choix, ou taille précise) et en MP3 ; Shorts masqués ; passages sponsorisés sautés ; qualité et vitesse par défaut |
| [**YouTube Music**](addons/youtube-music/README.md) | Grand lecteur, paroles synchronisées, fenêtre aux couleurs du morceau |
| [**Twitch**](addons/twitch/README.md) | Direct affiché au survol d'une chaîne, points de chaîne récupérés, emotes 7TV, BTTV et FFZ, chat réglable, son des publicités coupé |
| [**GitHub**](addons/github/README.md) | État des compilations dans l'onglet, gros fichiers repliés, pages larges |

Écrire le sien prend quelques lignes : [guide](addons/README.md), et [référence à donner à une IA](addons/README-IA.md). Les **extensions du Chrome Web Store** s'installent aussi (Bitwarden, uBlock Origin Lite…), sous Windows et sur Mac ; les **scripts utilisateur** de Greasemonkey et Tampermonkey, partout.

<sub>Captures prises sur des pages d'essai. Le téléchargement demande yt-dlp et ffmpeg, que TitanFox installe à la première utilisation, sur ordinateur. Ne téléchargez que ce que vous avez le droit de garder.</sub>

## 8. Un accueil utile, une recherche qui trouve

<p align="center">
  <img src="docs/screenshots/accueil.webp" alt="Page d'accueil : applications, météo, accès rapides, horloge, tâches" width="92%">
</p>

- **Accueil** : applications, météo, accès rapides, horloge, tâches. Chaque carte se retire.
- **Applications web** : un site devient une application, avec son icône dans la barre des tâches, le bloqueur et vos extensions. Elle s'ouvre depuis l'accueil ou la barre d'adresse.
- **Barre d'adresse** : historique, favoris, onglets ouverts, applications et fichiers de l'ordinateur (collez un chemin).

<p align="center">
  <img src="docs/screenshots/recherche.webp" alt="Barre d'adresse proposant un site, une application installée et une recherche" width="92%">
</p>

> **Ailleurs** : Edge, Firefox et Brave affichent d'office des actualités, des raccourcis ou des images sponsorisés. L'accueil de TitanFox n'en a aucun.

## 9. La synchronisation, chez vous

<p align="center">
  <img src="docs/screenshots/synchronisation.webp" alt="Réglages de synchronisation avec son propre serveur" width="92%">
</p>

- **Votre serveur** : [un seul programme](server/README.md), pour Windows ou Linux, joint à chaque version.
- **Chiffré de bout en bout** : même le serveur ne peut rien lire.
- **À la carte** : onglets, historique, favoris, réglages, autorisations, applications, extensions.
- **Onglets** des autres appareils à ouvrir, fermer ou recevoir ; mode miroir ; sessions nommées et sauvegardes automatiques.

> **Ailleurs** : les autres passent par leurs propres serveurs. Héberger soi-même celui de Firefox est possible, mais demande un compte Mozilla et des réglages cachés.

## 10. Lire, traduire, se connecter

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/traduction.webp" alt="Une page de Wikipédia traduite, à côté de l'originale"></td>
    <td width="50%"><img src="docs/screenshots/lecture.webp" alt="Un article en mode lecture"></td>
  </tr>
  <tr>
    <td align="center"><sub>Traduite à gauche, l'originale à droite</sub></td>
    <td align="center"><sub>Mode lecture</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/cote-a-cote.webp" alt="Deux sites côte à côte"></td>
    <td width="50%"><img src="docs/screenshots/mots-de-passe.webp" alt="Identifiant proposé sous le champ de connexion"></td>
  </tr>
  <tr>
    <td align="center"><sub>Deux pages côte à côte</sub></td>
    <td align="center"><sub>Mots de passe, remplis au clic</sub></td>
  </tr>
</table>

- **Traduction sur votre ordinateur**, vers le français ou une cinquantaine d'autres langues, à la demande ou automatique pour toutes les pages. Le moteur et les modèles sont ceux de Firefox, téléchargés une fois (environ 25 Mo par langue) : le texte des pages ne part nulle part.
- **Mode lecture** (F9) : l'article seul, thème, police et largeur au choix, lecture à voix haute, impression, et « toujours » pour un site.
- **Deux pages côte à côte** : la séparation se glisse, les pages s'inversent, la paire revient au lancement suivant.
- **Adresses et cartes bancaires** : dans le même coffre chiffré, proposées au clic dans les formulaires (cartes en https seulement, après confirmation par le système) ; le cryptogramme n'est jamais enregistré. Pas encore synchronisées.
- **Mots de passe** : coffre chiffré, clé gardée par Windows ou le Trousseau du Mac, remplissage au clic seulement, import depuis Chrome, Edge, Firefox et Bitwarden. Si une extension comme Bitwarden est active, TitanFox lui laisse la place.

> **Ailleurs** : ces quatre fonctions existent partout. Pour traduire, Chrome, Edge et Brave envoient le texte à des serveurs ; Firefox et TitanFox le font sur place.

## 11. Sur Android, même pliable

<table>
  <tr>
    <td width="25%"><img src="docs/screenshots/android-accueil.webp" alt="Accueil sur téléphone"></td>
    <td width="25%"><img src="docs/screenshots/android-groupes.webp" alt="Grille d'onglets avec groupes"></td>
    <td width="25%"><img src="docs/screenshots/android-bouclier.webp" alt="Bouclier et mode sombre du site"></td>
    <td width="25%"><img src="docs/screenshots/android-prive.webp" alt="Navigation privée"></td>
  </tr>
  <tr>
    <td align="center"><sub>Accueil</sub></td>
    <td align="center"><sub>Groupes</sub></td>
    <td align="center"><sub>Bloqueur et mode sombre</sub></td>
    <td align="center"><sub>Navigation privée</sub></td>
  </tr>
</table>
<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/android-livre.webp" alt="Mode livre : deux pages de part et d'autre de la charnière"></td>
    <td width="50%"><img src="docs/screenshots/android-pupitre.webp" alt="Mode pupitre : la page en haut, les commandes en bas"></td>
  </tr>
  <tr>
    <td align="center"><sub>Ouvert comme un livre : une page de chaque côté</sub></td>
    <td align="center"><sub>Posé à moitié plié : la page en haut, les commandes en bas</sub></td>
  </tr>
</table>

- **Pliables** : une disposition par posture, avec des réglages distincts en navigation privée.
- **À portée de pouce** : adresse et onglets en bas, à gauche ou à droite.
- **Comme sur ordinateur** : même bloqueur, même mode sombre, mêmes addons, torrents et synchronisation.
- **Mots de passe** : enregistrés avec votre accord, remplis au toucher, chiffrés par le téléphone et, si vous le voulez, partagés avec vos ordinateurs.
- **Capturer la page** entière, visible, ou un seul élément ; **notifications des sites**, tant que leur onglet est ouvert ; **scripts utilisateur** (`.user.js`).
- **Mode lecture**, par article ou pour tout un site.

<sub>Écrans des tests de l'application : les pages y sont fictives. Android 12 et plus.</sub>

---

## Tout le reste

<details open>
<summary><b>Les petites choses qui comptent</b></summary>

| | |
|---|---|
| **Onglets** | Croix au survol seulement · son coupé par onglet · « Ne jamais mettre en veille » · onglets rouverts au démarrage, fenêtre par fenêtre · molette et flèches quand ils débordent |
| **Profils** | Travail, personnel… chacun ses connexions, favoris, mots de passe et réglages, dans ses propres fenêtres, avec une pastille de couleur |
| **Fenêtres** | Taille et position retrouvées · plein écran avec barres au survol · navigation privée dans un dossier jetable |
| **Pages** | Capture de la page entière, visible ou d'un élément · enregistrement en un seul fichier · vidéo dans une fenêtre flottante · liste de lecture · lecture à voix haute · zoom retenu par site · recherche dans la page · lecteur PDF et impression · « Cette page a planté », avec sa cause |
| **Apparence** | Clair, sombre ou système · couleur au choix ou celle de Windows · quatre densités · largeur de la barre d'adresse · favoris avec ou sans noms |
| **Compatibilité** | Navigateur annoncé aux sites : Chrome, Edge, Firefox, Safari ou le vôtre · connexions Google, Apple et Microsoft dans une vraie fenêtre · clés d'accès (Windows et Android) · certificats de votre box ou de votre NAS, acceptés un par un |
| **Mémoire** | Onglets inactifs suspendus, puis déchargés si la mémoire manque, jamais avec un formulaire en cours · économie automatique sur batterie |
| **Réseau** | DNS chiffré : Cloudflare, Quad9, FDN, AdGuard, Google ou le vôtre · proxy HTTP ou SOCKS 5, avec exceptions |
| **Clavier et recherche** | Raccourcis à votre goût · moteurs de recherche ajoutés, appelés d'un mot-clé |
| **Autorisations** | Caméra, micro, position et notifications par site · oubli en un clic · fenêtres autorisées par site |
| **Reprise** | Favoris de Chrome, Edge, Brave, Firefox, Opera et Vivaldi |
| **Mises à jour** | Cherchées toutes les heures, annoncées avec leurs nouveautés, installées au redémarrage |
| **Curieux** | Moteur Servo, écrit en Rust, à essayer d'un clic · pilotage par une IA avec les outils de Chrome DevTools MCP, une clé par assistant, sur ce PC ou le réseau local (coupé par défaut) |

</details>

<p align="center">
  <img src="docs/screenshots/reglages.webp" alt="Réglages de l'apparence" width="80%">
</p>

---

## Comparatif

Fonctions **intégrées** à la version ordinateur, sans extension, en décembre 2026.

| | **TitanFox** | Chrome | Edge | Firefox | Brave |
|---|:---:|:---:|:---:|:---:|:---:|
| Bloqueur de publicités | ✅ | ❌ | ❌ | ❌ ¹ | ✅ |
| Mode sombre imposé aux sites, réglable par site | ✅ | ❌ ² | ❌ ² | ❌ | ❌ ² |
| Adresse et onglets sur une seule ligne | ✅ | ❌ | ❌ | ❌ | ❌ |
| Site en format téléphone à côté de la page | ✅ | ❌ | ❌ | ❌ | ❌ |
| Torrents | ✅ | ❌ | ❌ | ❌ | ❌ ³ |
| Téléchargement en plusieurs connexions | ✅ | ❌ ² | ✅ | ❌ | ❌ ² |
| Synchronisation sur son serveur, depuis les réglages | ✅ | ❌ | ❌ | ❌ | ❌ |
| Traduction sans envoyer le texte des pages | ✅ | ❌ | ❌ | ✅ | ❌ ⁵ |
| Extensions du Chrome Web Store | ✅ ⁴ | ✅ | ✅ | ❌ | ✅ |
| Onglets sur le côté, groupes d'onglets | ✅ | ✅ | ✅ | ✅ | ✅ |
| Deux pages côte à côte | ✅ | ✅ | ✅ | ✅ | ✅ |
| Mode lecture | ✅ | ✅ | ✅ | ✅ | ✅ |
| Traduction des pages | ✅ | ✅ | ✅ | ✅ | ✅ |
| Gestionnaire de mots de passe | ✅ | ✅ | ✅ | ✅ | ✅ |
| iPhone et Linux | ❌ | ✅ | ✅ | ✅ | ✅ |

<sub>
¹ Traqueurs seulement ; un moteur de blocage est présent mais désactivé (<a href="https://itsfoss.com/news/firefox-ships-brave-adblock-engine.md">It's FOSS</a>).
² Option expérimentale cachée (<a href="https://windowsreport.com/chrome-scraps-plans-to-ship-auto-dark-mode-for-pages-flag-will-remain-indefinitely/">mode sombre</a>, <a href="https://textslashplain.com/2024/11/22/parallel-downloading/">téléchargements</a>).
³ <a href="https://community.brave.app/t/why-would-you-remove-webtorrent-from-this-browswer/639990">Retirés en 2025</a>.
⁴ Windows et macOS 15.4 ou plus récent, à activer dans les réglages.
⁵ Sur les serveurs de Brave, qui dit <a href="https://support.brave.app/hc/en-us/articles/8963107404813-How-do-I-use-Brave-Translate">ne rien garder</a> ; Chrome, Edge et Firefox comparés par <a href="https://support.mozilla.org/en-US/kb/website-translation">Mozilla</a>.
Autres sources : <a href="https://www.ghacks.net/2026/04/08/google-chrome-rolls-out-vertical-tabs-and-full-page-reading-mode-to-all-users/">Chrome</a>, <a href="https://betanews.com/article/microsoft-edge-explained/">Edge</a>, <a href="https://firefox.com/firefox/149.0/releasenotes">Firefox</a>, <a href="https://brave.com/whats-new/tab-split-view">Brave</a>. Une erreur ? <a href="https://github.com/loicdelaunay/TitanBrowser/issues">Dites-le</a>.
</sub>

## Performances

Mesuré le 21 décembre 2026 sur les machines Windows de GitHub, avec le [banc d'essai du dépôt](tools/bench) : médianes, TitanFox 0.5.13, bloqueur actif. **En gras, le meilleur.**

| | TitanFox | Chromium | Edge |
|---|---:|---:|---:|
| Mémoire, 1 onglet | 123 Mo | 162 Mo | **110 Mo** |
| Mémoire, 10 onglets | **340 Mo** | 409 Mo | 352 Mo |
| Six vrais sites, chargement | **6,5 s** | 11,7 s | 8,9 s |
| Six vrais sites, données reçues | **19,1 Mo** | 26,7 Mo | 27,7 Mo |
| Speedometer 3.1 (plus haut = mieux) | 17,1 | **18,1** | 17,5 |
| Démarrage jusqu'à la première page ⁷ | 744 ms | **505 ms** | 536 ms |
| 600 petites requêtes ⁷ | 1 002 ms | **454 ms** | 506 ms |

TitanFox gagne sur la mémoire et sur les sites chargés de publicités. Il reste plus lent à démarrer et sur les pages faites de centaines de petits fichiers.

<sub>⁷ Mesures suivantes, avec la 0.5.15. Machines virtuelles sans vraie carte graphique : comparez les écarts, pas les temps. Les temps des vrais sites reposent sur trois passages.</sub>

---

## Installer

| | |
|---|---|
| **Windows 10 et 11** | [`TitanFox-windows-x64.zip`](https://github.com/loicdelaunay/TitanBrowser/releases/latest) : dézippez où vous voulez, lancez `titanfox.exe`. |
| **macOS** (puce Apple, aperçu) | `TitanFox-macos-arm64.zip` : mettez l'application dans Applications, puis lancez une fois `xattr -dr com.apple.quarantine /Applications/TitanFox.app`, car elle n'est pas signée par Apple. |
| **Android 12 et plus** | `TitanFox-android.apk` : ouvrez-le et acceptez l'installation. |
| **Serveur de synchronisation** | `titanfox-sync-windows-x64.exe` ou `titanfox-sync-linux-x64` : [mode d'emploi](server/README.md). |

macOS et Android ne sont pas construits à chaque version : s'ils manquent à la dernière, prenez-les dans la [précédente qui les contient](https://github.com/loicdelaunay/TitanBrowser/releases).

**Ensuite** : *Réglages › Apparence › Marque-pages* reprend vos favoris, *Réglages › Général › Démarrage* fait de TitanFox le navigateur par défaut.

## Aller plus loin

- [Documentation technique](README_TECHNICAL.md) : architecture, compilation, contribution.
- [Journal des modifications](CHANGELOG.md)
- [Écrire un addon](addons/README.md)
- [Héberger la synchronisation](server/README.md)
