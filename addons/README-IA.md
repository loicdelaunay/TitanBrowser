# Addons TitanFox : référence pour une IA

Tu écris un addon pour le navigateur TitanFox. Ce document suffit : il décrit
tout ce qui existe. **N'invente pas de fonction ni de clé absente d'ici**, une clé
inconnue dans `addon.json` fait refuser l'addon.

## À retenir

- Un addon = un dossier (ou un `.zip`) avec `addon.json` et des fichiers `.js` / `.css`.
- Les fichiers utilisent l’API `titan`, sans `chrome.*`, sans `import` et sans compilation.
- Le code s'exécute **dans le monde de la page** : il partage `window` avec le site (il peut lire et remplacer ses fonctions, et le site peut faire de même).
- Mêmes fichiers sur Windows (WebView2, Chromium), macOS (WebKit, comme Safari) et Android (WebView, Chromium). N'utilise que des API présentes dans Chromium **et** Safari.
- Il agit dans les onglets et dans les applications web installées (`titan.app` vaut `true` dans ces dernières).

## `addon.json`

JSON strict (ni commentaires, ni virgule finale).

| Clé | Type | Obligatoire | Rôle |
|---|---|---|---|
| `id` | texte | oui | 2 à 64 caractères : `a-z`, `0-9`, `-`, commence par une lettre. Change d'`id` = autre addon |
| `name` | texte | oui | Nom affiché |
| `version` | texte | oui | Chiffres et points : `"1.0"`, `"1.10"` (plus récent que `"1.9"`) |
| `description`, `author`, `homepage` | texte | non | Affichés |
| `min_titanfox` | texte | non | Version de TitanFox nécessaire, par exemple `"0.6.0"` : le catalogue ne propose pas l'addon aux versions plus anciennes |
| `platforms` | liste | non | Parmi `windows`, `macos`, `android`, `linux`. Absente : toutes |
| `private` | booléen | non | Agit aussi en navigation privée. Défaut `false` |
| `tools` | booléen | non | Expose `titan.tools` sur TitanFox 0.5.37 et suivants |
| `keep_active` | booléen | non | Garde l’onglet éveillé pendant un suivi actif sur ordinateur, à partir de 0.5.37 |
| `pages` | liste | non | Code et styles par adresse (voir plus bas) |
| `settings` | liste | non | Réglages de l'utilisateur |
| `commands` | liste | non | Entrées du menu ⋮ et raccourcis |
| `permissions` | liste | non | `"media"` : donne `titan.media` (télécharger les vidéos des sites de l'addon) |
| `hosts` | liste | non | Domaines que `titan.fetch` peut joindre : `"api.a.fr"` ou `"*.a.fr"` (avec ses sous-domaines) |
| `filters` | liste | non | Règles de blocage, une par élément, syntaxe EasyList/uBlock : `"||pub.fr^$domain=site.fr"`, `"site.fr##.banniere"` |
| `sites` | liste | non | Comportement du navigateur par site |
| `browser` | objet | non | Réglages du navigateur imposés (ordinateur seulement) |

### Adresses (`matches`, `exclude`)

`<schéma>://<domaine>/<chemin>`

- schéma : `https`, `http`, ou `*` pour les deux ;
- domaine : `site.fr` (exact), `*.site.fr` (lui et ses sous-domaines), `*` (tous) ; en minuscules, sans port ;
- chemin : commence par `/`, `*` remplace n'importe quoi ; la partie `?…` en fait partie, pas le `#…`.

`"https://site.fr/*"` : tout le site. `"https://site.fr/"` : seulement l'accueil. `"<all_urls>"` : tout le web, à éviter.

L'adresse est jugée **au chargement du document**. Un site qui change d'adresse sans
recharger (YouTube…) garde l'addon : vise tout le site et suis `titan.onNavigate`.

### `pages[]`

| Clé | Défaut | Rôle |
|---|---|---|
| `matches` | — | Obligatoire, liste d'adresses |
| `exclude` | `[]` | Adresses à exclure |
| `js`, `css` | `[]` | Chemins relatifs au dossier, UTF-8, sans `..` |
| `run_at` | `"start"` | `"start"` : avant tout script du site ; `"ready"` : document lu ; `"idle"` : page chargée |
| `frames` | `false` | Aussi dans les cadres (`iframe`) |
| `window` | `"any"` | `"any"`, `"app"` (application installée) ou `"tab"` (onglet) |
| `when` | — | Clé d'un réglage `toggle` : règle active seulement s'il est activé |

Chaque fichier JS devient le corps d'une fonction qui reçoit `titan` : `const` et
`let` y sont locaux, `return` en haut du fichier est permis, `await` en haut du
fichier **ne l'est pas** (utilise `(async () => { … })();`). Les fichiers d'une même
règle ne partagent pas leurs variables.

Quand un réglage `when` passe à faux, le CSS est retiré tout de suite ; le JS déjà
lancé continue (écoute `titan.settings.onChange`).

### Suivi dans la barre d’adresse

Dans un onglet sur ordinateur à partir de TitanFox 0.5.36, appelez
`titan.browser.status?.("En route", 3)`. Le nom de l’addon précède le
texte (32 caractères au plus). Le nombre entier de 0 à 4 indique les
segments remplis. Les étapes 1 à 3 pulsent. Un clic revient à l’onglet
source. Depuis 0.5.37, un suivi indépendant est conservé par addon et par
onglet. La capsule présente le dernier état modifié et le nombre d’activités.
Le survol affiche la liste. Une mise à jour identique prolonge le suivi sans
changer sa position. Une chaîne vide retire uniquement votre suivi.

Appelez `titan.browser.status?.()` pour effacer votre état. Renouvelez un
suivi actif toutes les 30 secondes, car il expire après environ deux minutes
sans réponse. Une navigation changeant l’adresse l’efface aussi. Utilisez
des libellés fixes sans données personnelles. Voir [Uber Eats](uber-eats/page.js).

### Tâches de fond et cartes graphiques (0.5.38)

Avec `"tools": true`, `titan.tools.show(label, options)` dessine une carte
dans un onglet. Une chaîne vide la retire. Options disponibles dans
[`island.js`](../shared/addons/assets/island.js) : `title`, `subtitle`, `body`,
`badge`, `kind` (par exemple `truck` ou `music`), `color` (RVB hexadécimal),
`progress` de 0 à 1, `step` de 0 à 4 ou `graph` personnalisé, et `alert`.
`titan.tools.playback(getTitle, color)` suit un lecteur vidéo ou audio.

Pour qu’un utilisateur puisse poursuivre ce suivi après avoir fermé l’onglet,
déclarez `"follow": "page.js"` et passez un objet `follow` à `show` (8 Kio
maximum, uniquement l’état nécessaire). Le bouton du navigateur lance
ce script sur la même adresse HTTPS. Traitez `if (titan.initial)` en premier
et quittez avant les commandes propres aux onglets. La carte initiale contient
`titan.initial.follow`. Les réglages sont dans `titan.settings` directement.
`return titan.tools.observe(doc => { … }, 60)` vérifie le document puis
relit son HTML toutes les 60 secondes. Retournez `false` si la donnée manque
pour essayer le document vivant, ou `'done'` pour conserver le dernier état
sans refaire de requête. Voir [Uber Eats](uber-eats/page.js). Un suivi lancé
ainsi dure au plus jusqu’à la fermeture de la fenêtre.

Déclarez `"min_titanfox": "0.5.38"`. Pour une tâche indépendante des onglets,
ajoutez ces champs au manifeste. L’adresse HTTPS doit correspondre aux règles
des pages. Chaque URL est unique, avec cinq tâches maximum par addon.

```json
{
  "pages": [{"matches":["https://exemple.fr/*"]}],
  "background": [{"url":"https://exemple.fr/suivi","js":"suivi.js","when":"suivre"}],
  "settings": [{"key":"suivre","type":"toggle","label":"Suivre sans onglet","default":false}]
}
```

Le moteur système sur Windows et macOS charge un document invisible par tâche,
dans la session du profil. Le script démarre à DOMContentLoaded, partage la page
avec le site et reçoit seulement `titan.url`, `titan.settings` (objet des valeurs),
`titan.fetch` (fetch de cette page, soumis à CORS et CSP) et `titan.browser.live`.
Un changement des réglages recrée le document. Le bouton `when` et les interrupteurs
`"native_only": true` sont réservés aux réglages natifs. Aucun suivi de fond en
fenêtre privée ou PWA. N’envoyez aucun secret à un autre site.

```js
async function lire() {
  try {
    const r = await titan.fetch('/api/etat', {cache:'no-store', signal:AbortSignal.timeout(10000)});
    if (!r.ok) throw Error();
    const {pourcent} = await r.json();
    const n = Math.round(Math.max(0, Math.min(100, Number(pourcent) || 0)));
    titan.browser.live({
      label: n + ' %', title: 'Progression', url:titan.url, badge:String(n),
      icon:[[0,0,100,100,50,'197acc']],
      graph:[[0,18,300,12,6,'334155'], ...(n ? [[0,18,3*n,12,6,'60a5fa']] : [])]
    });
  } catch { titan.browser.live(); }
  setTimeout(lire, 60000);
}
lire();
```

Une carte par tâche, ou par addon et onglet pour le script de page. Envoyez
`live()` pour la retirer. Renouvelez-la chaque minute même si rien ne change,
y compris avec `live()` pour une tâche sans résultat. À partir de trois minutes
sans réponse, TitanFox relance les tâches. Dans un onglet, `titan.tools.live(carte)`
assure le renouvellement et le nettoyage si `tools` est actif.

Seul `label` est requis. La carte accepte aussi `title`, `subtitle`, `account`,
`body`, `badge` et `alert: true` pour ouvrir un aperçu de six secondes à la
réception d’un changement. Un clic rejoint l’onglet ou, pour une tâche, son
champ `url` (HTTPS de même origine). Texte brut uniquement. Les dessins
`icon` (100 × 100) et `graph` (300 × 48) acceptent ensemble 96 rectangles
superposés `[x,y,largeur,hauteur,rayon,"RRGGBB"]`, coordonnées entières
positives ou nulles, rayon de 0 à 50. Voir [Gmail+](gmail-plus/inbox.js).

### Outils communs

Avec `"tools": true` et `"min_titanfox": "0.5.37"`, utilisez `titan.tools`.

- `status(texte, étape)` renouvelle l’activité toutes les 30 secondes et l’efface
  à la navigation. `status()` l'arrête. Réservez `keep_active` aux suivis utiles
  en arrière-plan.
- `watch(fn, intervalleMs)` lance une lecture tout de suite, à chaque navigation
  puis périodiquement, sans chevauchement. La fonction renvoyée arrête le suivi.
- `panel(titre, latéral = false)` rend le conteneur du panneau. Ajoutez-y des
  éléments avec `el` (alias de `titan.dom.create`), `link(texte, url)` et
  `button(texte, fn)`. `close()` ferme le panneau.
- `await pick(message)` rend l’élément choisi ou `null` après Échap.
  `selector(élément)` fournit un chemin CSS et `await pageKey()` un identifiant
  de la page pour le stockage local.
- `amount(texte)` reconnaît un montant unique. `await priceBook(clé, montant,
  titre, prixBarré)` l’enregistre et ouvre l’historique si le titre est fourni.

### `settings[]`

| Clé | Rôle |
|---|---|
| `key` | Lettres, chiffres, `_` |
| `type` | `toggle` (booléen), `choice` (texte parmi `options`), `number`, `text`, `color` (`"#rrggbb"`) |
| `label`, `default` | Obligatoires ; `default` doit convenir au type |
| `description`, `group` | Aide, et titre de section |
| `options` | Pour `choice` : `[{ "value": "a", "label": "A" }]` |
| `min`, `max`, `step`, `unit` | Pour `number` |

TitanFox dessine l'écran de réglages : ne fabrique pas le tien.

### `commands[]`

`{ "id": "paroles", "title": "Afficher les paroles", "shortcut": "Alt+L" }`

`shortcut` (facultatif) : modificateurs **dans cet ordre** `Ctrl`, `Alt`, `Shift`, puis la
touche telle que `event.key` (une lettre en majuscule) : `"Ctrl+Shift+Y"`, `"Alt+L"`, `"F9"`.
`Ctrl` vaut aussi `⌘` sur Mac. Évite les raccourcis du navigateur (Ctrl+T, W, L, F, P, O, J, H, D, R, 0-9…).

### `sites[]`

`{ "matches": ["https://site.fr/*"], "dark_mode": false, "keep_awake": true }`

- `dark_mode` : `false` empêche le mode sombre de TitanFox de toucher au site, `true` le force. Vaut pour le domaine entier.
- `keep_awake` : l'onglet n'est jamais mis en veille (musique, discussion).

### `browser`

Réglages imposés tant que l'addon est actif, sans modifier ceux de l'utilisateur.
Ignoré sur Android. Clés acceptées (les autres sont ignorées) :
`theme_mode`, `color`, `style`, `contrast`, `tab_layout`, `rail_collapsed`, `density`,
`tabs_in_toolbar`, `tabs_side`, `tabs_share`,
`bookmarks_bar`, `bookmarks_bar_labels`, `address_bar_width`, `tab_theme_color`, `tab_hover`,
`tab_hover_preview`, `tab_hover_resources`, `tab_close_on_hover`, `side_panel_visibility`,
`side_panel_placement`, `search_suggestions`, `inline_autocomplete`, `default_zoom`, `home`, `dark_mode`.
Valeurs : celles de `settings.json` (types dans `shell/src/settings.rs`). Pour un groupe
(`home`, `dark_mode`), seules les clés données changent.

```json
"browser": { "bookmarks_bar": "never", "home": { "show_weather": false } }
```

## L'objet `titan`

```ts
titan.id, titan.name, titan.version: string
titan.platform: "windows" | "macos" | "android" | "linux"
titan.app: boolean        // fenêtre d'application installée
titan.private: boolean    // navigation privée
titan.log(...args): void  // console, avec le nom de l'addon
titan.matches(pattern: string, url: string): boolean

titan.css(text: string): { replace(text): void, remove(): void }
titan.onNavigate(fn: (url: string, from: string) => void): () => void

titan.settings.get(key): any
titan.settings.all(): object
titan.settings.set(key, value): void            // enregistré ; hors bornes : ramené dedans
titan.settings.onChange(fn: (all: object, changed: string[]) => void): () => void

titan.dom.ready(): Promise<void>                // document lu
titan.dom.idle(): Promise<void>                 // page chargée
titan.dom.wait(selector, seconds = 30): Promise<Element>   // rejetée si rien
titan.dom.each(selector, fn: (el: Element) => void): () => void  // présents ET à venir, une fois chacun
titan.dom.create(tag, attributes?, ...children): Element

titan.net.json(pattern: string, fn: (data: any, url: string) => any | void): () => void

titan.storage.get(key): Promise<any>            // null si absent
titan.storage.set(key, value): Promise<void>
titan.storage.remove(key): Promise<void>
titan.storage.all(): Promise<object>            // toutes les valeurs ("min_titanfox": "0.5.35")
titan.fetch(url, { method?, headers?, body? }?): Promise<{ ok, status, url, text(), json() }>

titan.commands.on(id, fn: () => void): () => void
// Vidéos des sites de l'addon ; ordinateur seulement ; "permissions": ["media"], "min_titanfox": "0.5.18"
titan.media.available: boolean                  // false sur Android et dans un cadre : ne rien proposer
titan.media.status(): Promise<{ ready, received, total }>   // outils prêts, ou octets de leur installation
titan.media.info(url, { session? }): Promise<{ title, author, duration, audio: { kbps, codec } | null,
                                               video: [{ id, label, height, codec, hdr, size }] }>   // installe les outils (≈ 100 Mo) si besoin
// session : refus que le compte de l'utilisateur peut lever : error.code === 'account' (depuis 0.5.21). Propose alors, sur un clic,
// info(url, { session: true }) puis download(url, { …, session: true }) : TitanFox pose lui-même la question (YouTube seulement,
// onglet affiché) et ne donne jamais la session à la page. Autres codes : 'cancelled', 'signed_out', 'session'.
// Réglage toggle « session_always » (default false) : TitanFox ne redemande plus. Une page peut le couper, jamais l'activer.
titan.media.download(url, { title?, output, session? }): Promise<number>   // rejoint les téléchargements de TitanFox
//   output : { format: "mp3", kbps: 0|64|96|128|160|192|256|320, mono? }          0 : débit variable
//          | { format: "mp4", height, id?, audio_kbps?, compression? }            height et id : ceux de info()
//   compression : { codec: "none" } | { codec: "h264"|"h265", crf: 10 à 45 } | { codec: "size", mb }

titan.browser.openTab(url): void                // http(s) seulement
titan.browser.toast(text): void                 // message du navigateur, 200 caractères
titan.browser.status(text = "", step = 0): void // état temporaire dans la barre d’outils sur ordinateur
titan.browser.setColor("#rrggbb" | ""): void    // onglet et barre de titre ; "" : couleur du site
titan.ui.openSettings(): void                   // réglages de l'addon, par-dessus la page
```

Les fonctions `() => void` renvoyées arrêtent l'écoute.

**`dom.create`** : attributs ordinaires, plus `text` (contenu), `style` (objet), et
`on…` (écouteur). `true` pose l'attribut vide, `false`/`null` l'omet. Les enfants
`null`/`false` sont ignorés. Sait créer `svg`, `path`, `circle`, `g`, `rect`.

```js
titan.dom.create('button', { class: 'mien', title: 'Copier', onclick: copier }, 'Copier');
```

**`net.json`** : modifie les réponses JSON que **la page** reçoit par `fetch` et
`XMLHttpRequest`. Modifie `data` sur place, ou renvoie un nouvel objet. Appelle-le
**au premier niveau du fichier, avec `run_at: "start"`**, sinon des réponses passent avant.

**`fetch`** : la requête part du navigateur, sans cookies et sans les limites du site
(CORS, CSP). `https` seulement, domaines de `hosts` seulement (redirections comprises),
8 Mo et 30 s au plus. `body` est un texte. Une erreur HTTP ne rejette pas : teste `ok`.

**`storage`** : JSON, 8 Mo par addon, partagé entre les onglets, propre à l'appareil.
En navigation privée, les écritures sont ignorées.

## Règles qui évitent les pannes

1. **Jamais `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write`, `eval`.**
   Beaucoup de sites les interdisent (Trusted Types, CSP). Utilise `titan.dom.create` et `textContent`.
2. **Les styles passent par `css` dans `addon.json` ou par `titan.css`**, pas par une balise `<style>`. `@import` ne marche pas.
3. Avec `run_at: "start"`, `document.body` et même `document.documentElement` valent `null` : attends `titan.dom.ready()`.
4. Le site construit sa page peu à peu : `dom.wait` et `dom.each`, pas de `setTimeout` au hasard.
5. Un sélecteur peut disparaître à la prochaine version du site : vérifie que l'élément existe, et préfère les API du navigateur (`navigator.mediaSession`, `<video>`) aux classes du site.
6. Préfixe tes classes, `id` et variables CSS pour ne pas heurter celles du site.
7. Dans un cadre (`frames: true`), `storage`, `fetch`, `commands`, `browser` et `ui` ne sont pas disponibles.
8. N'envoie rien à un tiers sans un réglage `toggle` qui le dit dans sa `description`.
9. Pas de travail permanent : pas de `setInterval` rapide ; arrête les animations quand `document.hidden`. Respecte `prefers-reduced-motion`.
10. N'écris aucun secret dans l'addon : ses fichiers et ce qu'il fait sont visibles du site.

## Exemple complet

`addon.json`

```json
{
  "id": "lecture-confort",
  "name": "Lecture confort",
  "version": "1.0",
  "description": "Colonne plus étroite et temps de lecture.",
  "pages": [
    { "matches": ["https://*.exemple.fr/articles/*"], "js": ["page.js"], "run_at": "ready" },
    { "matches": ["https://*.exemple.fr/*"], "css": ["sobre.css"], "when": "sobre" }
  ],
  "filters": ["exemple.fr##.newsletter"],
  "settings": [
    { "key": "largeur", "type": "number", "label": "Largeur du texte", "default": 70, "min": 40, "max": 120, "step": 5, "unit": "ch" },
    { "key": "sobre", "type": "toggle", "label": "Couleurs sobres", "default": false }
  ],
  "commands": [{ "id": "temps", "title": "Temps de lecture", "shortcut": "Alt+T" }]
}
```

`page.js`

```js
const style = titan.css('');
const apply = () => style.replace(`article { max-width: ${titan.settings.get('largeur')}ch !important; margin-inline: auto !important; }`);
apply();
titan.settings.onChange(apply);

titan.commands.on('temps', () => {
  const article = document.querySelector('article');
  if (!article) return titan.browser.toast('Pas d\'article sur cette page.');
  const words = article.textContent.trim().split(/\s+/).length;
  titan.browser.toast(`Environ ${Math.max(1, Math.round(words / 230))} min de lecture`);
});
```

`sobre.css`

```css
body { background: #f6f3ec !important; color: #2b2a28 !important; }
```

## Installer et vérifier

- Utilisateur : *Réglages › Addons › Installer un .zip…* (ou un dossier, sur ordinateur), puis recharger la page. Le `.zip` contient `addon.json` à sa racine ou dans un seul dossier.
- Une erreur d'`addon.json` est affichée avec sa cause. Les erreurs du code sont dans la console de la page (F12).
- Avant de livrer, relis : JSON strict ; clés de ce document seulement ; chaque `js`/`css` cité existe ; chaque clé de réglage lue dans le code est déclarée ; chaque domaine de `titan.fetch` est dans `hosts` ; aucune interdiction de la liste ci-dessus.

## Dans le dépôt de TitanFox

Pour livrer un addon avec TitanFox : son dossier dans `addons/<id>/`, ses fichiers
dans la liste `ADDONS` de `shared/addons/src/builtin.rs`, et son code en français.

Pour le publier dans le catalogue (avec ou sans l'inclure dans TitanFox) :
`cargo run -p titanfox-addons --example catalogue`. La commande crée
`addons/catalogue/v1/<id>/<version>.zip` et réécrit `index.json` ; une version déjà
publiée ne change plus, augmente `version` à chaque modification. Le catalogue est lu
sur la branche `main` du dépôt. Un addon qui utilise une nouveauté de TitanFox doit
le dire avec `min_titanfox`.

Essai automatique, avec le vrai côté navigateur :
`cargo build -p titanfox-addons --example pont && node shared/addons/tests/essai.mjs`.

| Fichier | Rôle |
|---|---|
| `shared/addons/src/manifest.rs` | Lecture et contrôle d'`addon.json` |
| `shared/addons/assets/runtime.js` | L'objet `titan` |
| `shared/addons/src/host.rs` | Stockage, requêtes, messages des pages |
| `shared/addons/src/userscript.rs`, `assets/userscript.js` | Scripts utilisateur (`.user.js`) changés en addons |
| `shared/addons/src/catalogue.rs` | Catalogue : lecture, vérification, mises à jour |
| `shell/src/browser/addons.rs` | Ordinateur : réglages, menus, `browser` |
| `shared/core-ffi/src/addons.rs`, `android/…/AddonsSection.kt` | Android |
