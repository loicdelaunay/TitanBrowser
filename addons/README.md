# Addons de TitanFox

Un addon est un petit dossier qui modifie des sites, et au besoin le navigateur :
changer l'apparence d'une page, lui ajouter des boutons, retirer ce qui gêne,
corriger ses données, bloquer des requêtes, ajouter des raccourcis.

Les mêmes fichiers marchent sur **Windows, macOS et Android**, dans les onglets
comme dans les applications web installées (PWA).

> Vous voulez faire écrire un addon par une IA ? Donnez-lui
> [`README-IA.md`](README-IA.md) : c'est la référence complète.

## Se servir des addons

- **Ordinateur** : *Réglages › Extensions et addons › Addons*. On y active, règle, installe et retire les addons.
- **Android** : *Réglages › Addons*.
- Sur un site où un addon agit, le menu **⋮** montre ses commandes et ses réglages.

Un addon installé peut lire et modifier les pages qu'il vise, y compris ce que
vous y tapez. **N'installez que ceux en qui vous avez confiance.**

### Catalogue et mises à jour

TitanFox lit le [catalogue](catalogue/v1/index.json) de ce dépôt : *Réglages ›
Addons* montre les addons à installer. Ceux qui en viennent, et ceux livrés
avec TitanFox, se mettent à jour tout seuls (au démarrage, puis toutes les six
heures) ; ça se coupe au même endroit. L'archive téléchargée est comparée à
l'empreinte du catalogue avant d'être installée.

Un addon installé à la main, ou que vous avez modifié, n'est jamais remplacé.

Chaque version a son archive dans `catalogue/v1/<addon>/<version>.zip` et n'est
plus modifiée ensuite : pour revenir en arrière, installez l'ancienne archive.
Vous pouvez aussi héberger votre propre catalogue et donner son adresse dans
les réglages.

### Installer à la main

Un addon se partage aussi en archive `.zip` : *Installer un fichier…* (ordinateur) ou
*Installer un addon* (Android). Sur ordinateur, on peut aussi choisir directement son
dossier. Rechargez ensuite les pages concernées.

### Scripts utilisateur (`.user.js`)

Les scripts de Greasemonkey et Tampermonkey s'installent aussi : depuis un fichier, et
sur Android en touchant un lien qui finit par `.user.js` ou en donnant son adresse. Avant
d'installer, TitanFox montre le nom, l'auteur, les sites visés, les domaines joints, les
bibliothèques et ce qui ne marchera pas.

| Pris en charge | Limites |
|---|---|
| `@match`, `@exclude`, `@include` simple | Ni expression régulière, ni étoile au milieu d'un domaine, ni port ; une adresse non comprise est signalée |
| `@run-at` `document-start`, `-body`, `-end`, `-idle` | Les trois derniers : page lue |
| `@require` en https (20 au plus) | Téléchargées à l'installation et figées, empreinte gardée ; `#sha256=…` vérifié |
| `GM_addStyle`, `GM_getValue`, `GM_setValue`, `GM_deleteValue`, `GM_listValues`, `GM_info`, `GM_log`, `unsafeWindow` et les versions `GM.*` | Avec les fonctions `GM_…Value`, le script démarre un peu après la page, le temps de lire ses données |
| `GM_xmlhttpRequest` vers les domaines de `@connect` | https, réponse en texte ou JSON, sans les cookies ; ni `@connect *`, ni adresse IP |

Pas pris en charge : les autres fonctions `GM_`, `@resource`, les mises à jour
automatiques (réinstallez le script), et la navigation privée. Un script garde ses
données quand on le réinstalle. Le script tourne dans la page, comme tout addon : le
site peut voir ce qu'il fait.

### Addons disponibles

| Addon | Ce qu'il fait | |
|---|---|---|
| [YouTube Music](youtube-music/README.md) | Sans publicité, grand lecteur, paroles synchronisées, couleurs de la pochette | livré avec TitanFox |
| [Twitch V2](twitch/README.md) | Multistream, mini-lecteur, drops, alertes, qualité, emotes et chat | catalogue |
| [YouTube](youtube/README.md) | Téléchargement en MP3 et MP4, sans Shorts, SponsorBlock, qualité et vitesse par défaut, mode concentration | catalogue |
| [GitHub V2](github/README.md) | Actions, favoris, explorateur et téléchargement de dossiers publics | catalogue |
| [Amazon+](amazon-plus/README.md) | Historique, alertes et contrôle des remises | catalogue |
| [Anime+](anime-plus/README.md) | Reprise de lecture, épisodes vus et calendrier | catalogue |
| [Suivi de colis](colis/README.md) | Étapes de livraison dans la capsule | catalogue |
| [Gmail+ 2](gmail-plus/README.md) | Non-lus, alertes filtrées et aperçu de plusieurs comptes sans onglet | catalogue |
| [Leboncoin+](leboncoin-plus/README.md) | Recherches suivies, nouveaux résultats et baisses | catalogue |
| [Netflix+](netflix-plus/README.md) | Génériques, vitesse, raccourcis et notes IMDb | catalogue |
| [Anti-spoiler](anti-spoiler/README.md) | Floutage des publications et des images | tous les sites |
| [Auto Refresh intelligent](auto-refresh/README.md) | Actualisation limitée jusqu’au texte recherché | tous les sites |
| [Custom Website](custom-website/README.md) | Masquage et déplacement à la souris | tous les sites |
| [Price Tracker](price-tracker/README.md) | Surveillance d’un montant choisi sur un site | tous les sites |
| [Site Watcher](site-watcher/README.md) | Alerte de changement sur une zone | tous les sites |
| [Uber Eats](uber-eats/README.md) | Suivi animé de la commande à droite de l’adresse | catalogue, ordinateur dès 0.5.36 |

### Capsule d’activités sur ordinateur

Depuis la version 0.5.37, la barre d’outils présente la dernière activité
modifiée et le nombre total de suivis. Survolez la capsule ou cliquez
dessus pour voir les activités de la fenêtre. Chaque ligne ramène à son
onglet. Quand un seul suivi est actif, un clic y revient directement.

Depuis la 0.5.38, les cartes affichent aussi des dessins et des graphiques.
Le suivi de fond utilise le moteur système hors navigation privée. Chaque
suivi charge une page invisible avec la session du profil et consomme de la
mémoire. Les résultats dépendent de ce que le site permet de relire.

| Addons | Fonctionnement |
|---|---|
| Gmail+ | Activez les boîtes dans les réglages de l’addon. Les suivis reprennent au lancement de TitanFox. |
| Uber Eats, Suivi de colis, GitHub Actions, Drops Twitch, Amazon+, Leboncoin+, Price Tracker, Site Watcher, Auto Refresh | Sur une page HTTPS, survolez la capsule, choisissez **Suivre sans onglet**, puis fermez l’onglet initial. Jusqu’à cinq pages par fenêtre. **Arrêter le suivi de fond** ou fermer la fenêtre libère la vue et ses relevés temporaires. |
| YouTube, YouTube Music, Netflix+, Anime+, Anti-spoiler, Custom Website | La carte indique la progression de la lecture ou les changements apportés à la page ouverte. |

Les commandes des addons se trouvent dans le menu ⋮ de la page concernée.
Les outils universels agissent sur les pages HTTP et HTTPS, dans le document
principal. Les sélecteurs peuvent changer si le site évolue. Les cinq outils
universels sont installables séparément. Évitez de sélectionner des données
sensibles et de configurer un rechargement sur une page de transaction.

## Écrire son premier addon

### Générer et tester un brouillon

À la racine du dépôt, avec Rust et Node.js, lancez ces commandes en adaptant
le domaine et le nom de votre addon.

```sh
cargo run -p titanfox-addons --example atelier -- new mon-addon example.org "Mon addon"
cargo run -p titanfox-addons --example atelier -- check .scratch/addons/mon-addon
cargo run -p titanfox-addons --example atelier -- zip .scratch/addons/mon-addon mon-addon.zip
```

Le dossier créé dans `.scratch/addons/` reste local, hors du catalogue et
ignoré par Git. Sauvegardez-le avant de changer de machine. Le modèle
souligne les titres du domaine HTTPS indiqué. Essayez le réglage dans le
menu ⋮. Les commandes vérifient le manifeste, les fichiers déclarés et la
syntaxe JavaScript. Le ZIP contient aussi les autres fichiers visibles du
dossier. Vérifiez son contenu avant de le partager.

Pour préparer le catalogue, déplacez le dossier testé dans `addons/<id>/`,
mettez à jour le tableau ci-dessus et lancez
`cargo run -p titanfox-addons --example catalogue`. Vérifiez l’index et
l’archive produite avant publication. Augmentez la version pour chaque
modification d’un addon déjà publié. Le catalogue est distribué depuis
`main`. Pour un addon utilisant une nouvelle API, publiez d’abord le
navigateur compatible et indiquez sa version dans `min_titanfox`.

### Créer les fichiers à la main

Créez un dossier `mon-addon` avec trois fichiers.

`addon.json` : qui il est et où il agit.

```json
{
  "id": "mon-addon",
  "name": "Mon addon",
  "version": "1.0",
  "description": "Titres plus grands sur exemple.fr",
  "pages": [
    { "matches": ["https://*.exemple.fr/*"], "js": ["page.js"], "css": ["style.css"] }
  ],
  "settings": [
    { "key": "bonjour", "type": "toggle", "label": "Dire bonjour", "default": true }
  ]
}
```

`style.css` : du CSS ordinaire.

```css
h1 { font-size: 3rem !important; }
```

`page.js` : du JavaScript ordinaire, avec l'objet `titan` en plus.

```js
titan.dom.ready().then(() => {
  if (titan.settings.get('bonjour')) titan.browser.toast('Bonjour !');
});
```

Puis *Réglages › Addons › Installer un dossier…*, et rechargez la page.

### Le mettre au point

1. *Ouvrir le dossier des addons* montre la copie installée : modifiez-la là.
2. *Relire les addons*, puis rechargez la page.
3. La console de la page (F12) affiche `titan.log(…)` et les erreurs, avec le nom de l'addon.

Si `addon.json` contient une erreur, la page des addons dit laquelle.

### Pour aller plus loin

- `titan.storage` garde des données, `titan.fetch` interroge d'autres sites.
- `titan.net.json` modifie les réponses qu'un site reçoit de son serveur.
- `commands` ajoute des entrées au menu ⋮, avec un raccourci clavier.
- `filters` ajoute des règles au bloqueur de publicités.
- `browser` change des réglages du navigateur tant que l'addon est actif (ordinateur).

Tout est décrit dans [`README-IA.md`](README-IA.md), lisible aussi par un humain.
[`youtube-music/`](youtube-music) est un exemple complet.

### Modifier un addon livré

Copiez son dossier (`addons/youtube-music`), modifiez-le en gardant le même
`id`, et installez-le : votre version remplace celle de TitanFox. La retirer
rend l'originale.

## Différences entre plateformes

| | Windows | macOS | Android |
|---|---|---|---|
| Pages, styles, réglages, stockage, requêtes | oui | oui | oui |
| Commandes dans le menu ⋮ | oui | oui | oui |
| Raccourcis clavier | oui | oui | avec un clavier |
| Règles du bloqueur (`filters`) | oui | oui | oui |
| Réglages du navigateur imposés (`browser`) | oui | oui | non, ignorés |
| Panneaux latéraux et fenêtres de connexion | non | non | — |

Avec le moteur Servo, les addons ne s'exécutent pas.
