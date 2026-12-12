# Journal des modifications

Chaque version commence par un paragraphe de résumé, affiché en tête de la
page des mises à jour, suivi du détail par sections.

## 0.4.0 — 2026-12-11

TitanFox gagne un **gestionnaire de téléchargements** (segments parallèles,
reprise et torrents), les **extensions Chrome** depuis le Chrome Web Store avec
WebView2, la **navigation privée**, la **recherche dans la page**, le **plein
écran**, l'**impression et la lecture de PDF**, le **zoom par site**, les
**autorisations des sites** et un **catalogue de listes** pour le bloqueur de
publicités.

### Nouveautés
- Gestionnaire de téléchargements (`titanfox://downloads`, `Ctrl+J`, bouton et panneau rapide) : téléchargement HTTP segmenté avec reprise, file d'attente, prise en charge des liens `magnet:` et fichiers `.torrent`, dossier et parallélisme réglables dans Réglages › Téléchargements.
- Extensions WebView2 (`titanfox://extensions`, bouton Extensions dans la barre d'outils) : installation directe depuis le Chrome Web Store (puce « Ajouter à TitanFox » et bouton du Store), fichier `.crx`/`.zip` ou dossier décompressé ; panneau rapide, épinglage dans la barre d'outils et ouverture du popup de l'extension au clic.
- Bloqueur de publicités : catalogue de 12 listes proposées (EasyList, EasyPrivacy et Liste FR par défaut) et ajout de listes personnelles par URL, appliquées à chaud.
- Navigation privée (`Ctrl+Maj+N`) : fenêtre séparée, indicateur « Privé », aucun enregistrement dans l'historique ni la session, cookies et données effacés à la fermeture.
- Recherche dans la page (`Ctrl+F`, `F3`, `Maj+F3`) avec compteur d'occurrences et respect de la casse.
- Plein écran (`F11` et plein écran vidéo demandé par les pages), avec révélation des barres en haut de l'écran.
- Zoom des pages (`Ctrl+molette`, `Ctrl++`, `Ctrl+-`, `Ctrl+0`), zoom par défaut et mémorisation par site (Réglages › Navigation).
- Icône de son sur les onglets avec clic pour couper/rétablir le son ; un onglet qui joue du son n'est pas mis en veille.
- Autorisations des sites (caméra, micro, localisation, notifications…) : demande sous la barre d'adresse (Bloquer / Autoriser cette fois / Toujours), panneau du cadenas et gestion dans Réglages › Confidentialité.
- Impression (`Ctrl+P`) et lecteur PDF intégré (WebView2, y compris depuis Servo via une fenêtre dédiée).
- Réorganisation des favoris en glisser-déposer (barre et dossiers), renommage des favoris (clic droit et page Marque-pages), détachement et fusion d'onglets entre fenêtres par glisser-déposer (y compris pour une fenêtre à un seul onglet) avec indicateur d'insertion en direct.
- Sélection multiple d'onglets (`Ctrl+clic` et `Maj+clic`) pour déplacer, grouper, actualiser, couper le son ou fermer plusieurs onglets d'un coup.
- Groupes d'onglets façon Chrome : création, 9 couleurs, renommage et édition en panneau flottant, repliage/dépliage au clic, déplacement du groupe entier (dans la barre ou entre fenêtres) et sauvegarde dans la session.
- Clic molette et `Ctrl+clic` sur un lien (pages web, barre de favoris, dossiers, marque-pages et historique) pour l'ouvrir dans un nouvel onglet en arrière-plan ; focus automatique sur la barre de recherche à l'ouverture d'un nouvel onglet, avec largeur maximale réglable dans Réglages › Apparence (990 px par défaut).
- Bouton Accueil et panneau latéral gauche à 3 états (masqué → barre d'icônes → affiché) : enregistrement de sites web ou PWA, mode pousser le contenu ou par-dessus, affichage PC (largeur redimensionnable) ou Mobile (4 tailles + cadre smartphone optionnel), maintien éveillé en arrière-plan et mise en avant des notifications/badges non lus.
- Nouvelle page d'accueil « Bento Flow » (Material Design 3 modulaire) avec widgets configurables : météo en direct (Open-Meteo + prévisions 4 jours), accès rapides épinglables, horloge & rappel, tâches rapides interactives, carte Bouclier & Téléchargements et panneau « Personnaliser les widgets » ; nouveau logo renard TitanFox.
- Relancer l'icône de TitanFox alors qu'une fenêtre est déjà visible ouvre une nouvelle fenêtre du navigateur (comme Firefox).
- Menu d'onglet : option « Ne jamais mettre en veille », conservée dans la session.
- Navigateur par défaut sous Windows (Réglages › Démarrage) : inscription automatique dans le système (liens `http`/`https` et fichiers `.html`/`.pdf`), ouverture directe de la page TitanFox dans les Paramètres Windows et détection de l'état.

### Améliorations
- Connexion Google et popups `window.open` (WebView2) : lien `window.opener` conservé pour les flux OAuth / Google Sign-In.
- Téléchargements `blob:` / `data:` conservés nativement par WebView2 (exports côté page).
- Extensions Chrome Web Store : version Chromium annoncée mise à jour (`145`, corrigeant Bitwarden et les extensions récentes) et interception du bouton « Ajouter à Chrome » du Store.
- Redimensionnement et changement de DPI WebView2 fiabilisés ; découpe arrondie des panneaux flottants sans bordure DWM traversante.

## 0.3.0 — 2026-12-11

Deux moteurs au choix : **Servo** ou le **WebView du système** (le moteur
Chromium d'Edge), pour afficher correctement tous les sites. TitanFox gagne
aussi sa barre de favoris, l'autocomplétion, les menus contextuels et un
inspecteur de page.

### Nouveautés
- Moteur de rendu au choix dans Réglages › Moteur de rendu : Servo ou WebView du système (WebView2), bascule immédiate.
- Extensions au format Chrome / Edge avec le WebView du système (expérimental).
- Barre de favoris configurable : dossier affiché, noms ou icônes seules, dossiers déroulants, débordement.
- Autocomplétion de la barre d'adresse : historique, favoris, onglets ouverts, suggestions du moteur de recherche, complétion de l'adresse pendant la frappe.
- Panneau du bloqueur de publicités : éléments bloqués par domaine, désactivation par site.
- Menus contextuels : onglets, favoris, pages web ; listes déroulantes et dialogues des pages.
- Menu du bouton Réglages : onglets, zoom, thème, outils, mises à jour.
- Inspecteur de page : éléments, console, réseau, stockage, sources, performances (F12).
- Réorganisation des onglets par glisser-déposer.
- Icônes des sites dans les onglets, la barre de favoris, l'historique et les suggestions.
- Densité de l'interface : ultra compact, compact, par défaut, large.
- Défilement fluide (activé par défaut).
- Nouveau logo.

### Améliorations
- Plus de fenêtre de console au lancement.
- Fenêtre agrandie ou plein écran : les onglets se survolent et se cliquent jusqu'au bord haut de l'écran.
- Icônes SVG des sites dessinées dans leurs vraies couleurs avec Servo.
- Si Servo ne démarre pas sur le GPU choisi, il est relancé sur le GPU par défaut.

## 0.2.0 — 2026-12-11

TitanFox devient **autonome** : tout tient dans son dossier, les onglets
inactifs se mettent en veille, et le navigateur se met à jour tout seul.

### Nouveautés
- Mode portable : la base `titanfox.db` à côté de l'exécutable conserve la session, les onglets en veille, le cache HTTP et les listes du bloqueur.
- Onglets en veille : un onglet inutilisé libère sa mémoire et se recharge quand on y revient.
- Restauration de la session au démarrage.
- Import des marque-pages de Chrome, Edge, Brave, Vivaldi, Opera et Firefox, avec leurs dossiers.
- Mises à jour automatiques depuis les versions publiées sur GitHub, avec ce journal des modifications.
- Lancement en arrière-plan avec Windows, pour une ouverture instantanée.
- Applications web (PWA) : installation avec aperçu de l'icône, raccourci dans le menu Démarrer et choix du GPU par application.
- Serveur MCP : capture d'écran de la page et exécution de JavaScript.

### Améliorations
- Réglages rangés par catégories, avec recherche et sections « Avancé » repliables.
- Marque-pages classés par dossier.

## 0.1.0 — 2026-12-11

Premier prototype : interface Material Design 3 dessinée avec GPUI et pages
rendues par Servo dans un processus séparé.

### Nouveautés
- Onglets en haut ou dans un rail latéral, barre d'adresse et recherche.
- Thèmes clair, sombre et dynamique, cinq styles de palette, trois niveaux de contraste.
- Bloqueur de publicités (EasyList, EasyPrivacy).
- Marque-pages et historique.
- Choix du GPU.
