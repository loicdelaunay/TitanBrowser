# Journal des modifications

Chaque version commence par un paragraphe de résumé, affiché en tête de la
page des mises à jour, suivi du détail par sections.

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
