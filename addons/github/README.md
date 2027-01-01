# Addon GitHub

## Version 2

Ouvrez le menu ⋮ sur un dépôt. **Tableau de bord GitHub** regroupe jusqu’à
12 favoris, leur dernière version publique et la dernière exécution d’Actions.
Les alertes de publication sont facultatives, vérifiées toutes les 30 minutes
sur un onglet GitHub visible. La capsule suit l’exécution ouverte, sa durée
et le nombre de tâches terminées quand GitHub les affiche.
Survolez-la et choisissez **Suivre sans onglet** pour continuer à vérifier
cette exécution toutes les 30 secondes après avoir fermé l’onglet.

**Alt + E** ouvre l’explorateur latéral. Parcourez les dossiers, filtrez les
fichiers et survolez un nom pour voir son contenu. Les boutons copient le
chemin, le lien ou le texte. Les aperçus concernent les fichiers texte de
650 ko au plus. Activez l’ouverture automatique pour retrouver ce panneau
à chaque changement de page de dépôt. Le thème noir AMOLED se règle séparément.

Depuis la page d’un sous-dossier, **Télécharger ce dossier public en ZIP**
prépare une archive locale. Les appels à api.github.com utilisent le quota
anonyme, sans jeton. L’explorateur et le ZIP concernent les dépôts publics
et les branches sans barre oblique. Limites du ZIP de 40 fichiers, 5 Mo
par fichier, 25 Mo au total, sans lien symbolique ni sous-module.

## Fonctions conservées

- **Compilations** : sur la page d'une exécution d'Actions, l'onglet dit « ⏳ 12 min », « ✓ 16m 30s » ou « ✗ ». Un message de TitanFox prévient quand elle finit, même depuis un autre onglet.
- **Comparaisons** : les fichiers générés (`*.lock`, `*.min.js`…) et les très gros sont repliés. **Alt+G** replie ou déplie tout.
- **Pages larges**, et dates exactes en option.

Rien n'est envoyé ailleurs que sur GitHub. La page d'une exécution en cours est
relue toutes les 30 secondes tant qu'elle est ouverte.
