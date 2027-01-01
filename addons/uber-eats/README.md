# Uber Eats

Dans TitanFox sur ordinateur, ouvrez le suivi de la commande et gardez son
onglet ouvert. À droite de l’adresse, quatre segments indiquent la commande,
la préparation, le trajet et la livraison. Le segment actif pulse. Cliquez
pour revenir au suivi. Dans une barre étroite, survolez les segments pour lire le texte.

L’addon reconnaît des intitulés français et anglais sur les pages
`/orders/<identifiant>`, avec ou sans préfixe de langue. Il ne consulte
aucune API et ne conserve aucune donnée. Il n’estime ni la position ni le
temps restant. Si aucun intitulé n’est reconnu, le suivi reste masqué.
Une livraison terminée ou annulée reste affichée 30 secondes.

La barre affiche un seul état à la fois, celui actualisé en dernier dans
cette fenêtre. La fonction nécessite une version de TitanFox intégrant
`titan.browser.status`.
