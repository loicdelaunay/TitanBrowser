# Addon YouTube Music

Pour `music.youtube.com`, dans un onglet ou en application installée. Livré et
actif avec TitanFox ; se coupe dans *Réglages › Addons*.

- **Publicités** : retirées avant la lecture. Les offres Premium sont masquées.
- **Grand lecteur** : pochette, titre et paroles sur un fond tiré de la pochette.
  Il s'ouvre avec le lecteur du site, ou avec **Alt+L**, ou avec le bouton
  « Paroles » de la barre du bas.
- **Paroles synchronisées** : la ligne chantée est mise en avant et se remplit
  mot à mot. Un clic sur une ligne y va directement ; la molette permet de lire
  plus loin, puis les paroles reviennent à leur place.
- **Couleurs** : le site et la barre de titre prennent la teinte du morceau.
- **Son** : volume égalisé, en option.

Le bouton des réglages du grand lecteur, ou le menu ⋮ › *Réglages de « YouTube Music »*,
ouvre les réglages : style et taille des paroles, décalage, thème, animation…

## Bon à savoir

- Les paroles viennent de [LRCLIB](https://lrclib.net), une base libre. Pour les
  trouver, le titre, l'artiste, l'album et la durée lui sont envoyés. Coupez
  « Paroles synchronisées » pour ne rien envoyer.
- LRCLIB donne le plus souvent l'heure des lignes, pas des mots : le remplissage
  mot à mot est alors une estimation.
- YouTube change souvent son site : une retouche visuelle peut cesser de
  s'appliquer. Le grand lecteur, dessiné par l'addon, en dépend très peu.

## Fichiers

| Fichier | Rôle |
|---|---|
| `addon.json` | Pages visées, réglages, règles de blocage |
| `page.js` | Publicités, morceau en cours, paroles, grand lecteur |
| `style.css` | Thèmes du site et apparence du grand lecteur |

L'apparence s'inspire d'[Aeri](https://aerimusic.app), sans en reprendre le code.
Essais : `node shared/addons/tests/essai.mjs`.
