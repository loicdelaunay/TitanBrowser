# Gmail+ 2

Sur Windows et macOS, utilisez le moteur système de TitanFox 0.5.38 ou plus récent. Connectez-vous à Gmail dans ce profil. Repérez le numéro de chaque boîte dans son adresse, par exemple `/mail/u/1/`. Dans **Réglages › Addons › Gmail+**, activez uniquement les numéros voulus (0, 1 et 2). L’ordre des comptes Google peut changer après une déconnexion.

Vous pouvez alors fermer les onglets Gmail. TitanFox garde une vue de fond par boîte tant que le navigateur tourne. Cette vue charge Gmail avec la session du profil et consomme de la mémoire. L’arrêt du suivi ou de l’addon libère la vue. La navigation privée ne reçoit aucun aperçu.

- Le premier relevé affiche les non-lus sans notification. La vue consulte le flux Atom de la boîte environ chaque minute et peut le relire plus tôt quand Gmail change. À défaut elle observe les lignes non lues chargées dans la boîte. Le délai dépend du service et de la mise en veille de l’ordinateur.
- Un nouveau message déclenche un aperçu de six secondes dans la fenêtre active, hors plein écran et menus. La capsule conserve le dernier message correspondant encore non lu de chaque compte. Survolez-la pour les retrouver. Cliquez pour ouvrir la conversation ou la boîte si le lien est indisponible.
- Pour masquer le contenu, désactivez **Afficher l’expéditeur, l’objet et l’extrait**. Le compte reste indiqué dans la carte. Pour filtrer les alertes, entrez des fragments d’expéditeurs ou d’objets séparés par des virgules dans les réglages de la page Gmail (⋮). L’addon ne sauvegarde pas le courrier sur disque.
- Sans suivi de fond, le compteur reste lié à l’onglet. La commande **Aperçu des non-lus** du menu ⋮ donne accès aux 20 premiers résultats visibles correspondant au filtre.
