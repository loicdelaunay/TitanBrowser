# Journal des modifications

Chaque version commence par un paragraphe de résumé, affiché en tête de la
page des mises à jour, suivi du détail par sections.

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
