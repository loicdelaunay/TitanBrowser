# Journal des modifications

Chaque version commence par un paragraphe de résumé, affiché en tête de la
page des mises à jour, suivi du détail par sections.

## 0.5.40 — 2027-01-02

Sur ordinateur, TitanFox peut traduire toutes les pages étrangères dès leur ouverture, sans rien vous demander.

### Nouveautés
- **Traduire automatiquement** : la langue de chaque page est détectée, puis la page est traduite vers la vôtre. L'interrupteur est dans le panneau de traduction, dans ⋮ › Page et outils, et dans Réglages › Navigation › Traduction. Le texte reste sur votre ordinateur ; le modèle d'une nouvelle langue (environ 25 Mo) se télécharge seul, une fois.
- « Afficher l'original » est respecté jusqu'au prochain chargement de la page. Les langues que vous lisez, les sites écartés et les pages déjà dans votre langue ne sont pas traduits.
- Dans le panneau, la langue de la page revient sur « Détection automatique » quand vous le voulez.

## 0.5.39 — 2027-01-02

Les sites protégés par mot de passe (« htaccess ») ne vous redemandent plus rien, les réglages de l'ordinateur tiennent en dix entrées, et vous choisissez l'onglet affiché quand un autre se ferme.

### Nouveautés
- **Sites protégés par mot de passe** : cochez « Se souvenir de ces identifiants » et TitanFox s'y connecte seul la fois suivante. Sans https, il remplit la fenêtre et attend votre clic. Les identifiants sont chiffrés sur l'appareil, jamais gardés en navigation privée, et s'oublient depuis ⋮ › Mots de passe (Android : Réglages › Mots de passe). Sous Windows, la fenêtre de TitanFox remplace celle d'Edge.
- **Après la fermeture d'un onglet** (Réglages › Onglets) : revenez au dernier onglet utilisé, à celui d'avant ou à celui d'après. Sur Android, le choix est dans Réglages.
- **Réglages plus clairs** sur ordinateur : dix entrées au lieu de vingt, chacune avec ses pages. La recherche indique où se trouve chaque réglage.
- **Menu ⋮ › Extensions et addons** : toutes vos extensions et tous vos addons y sont. Un clic ouvre l'extension, ou les réglages de l'addon.

### Corrections
- L'optimisation réseau a son icône et un interrupteur dans le menu ⋮, comme la barre de favoris.
- Windows : les fichiers d'un site protégé par mot de passe se téléchargent.
- Deux pages côte à côte : fermer celle qui est active donne la main à l'autre.

## 0.5.38 — 2027-01-01

Sur ordinateur, Gmail+ peut suivre plusieurs boîtes même après la fermeture des onglets Gmail. Une carte apparaît brièvement à l’arrivée d’un message. Survolez la capsule pour retrouver l’aperçu.

### Addons
- Dans **Réglages › Addons › Gmail+**, activez les comptes à suivre avec le moteur système. Masquez le contenu des messages si vous partagez votre écran.
- Survolez la capsule et choisissez **Suivre sans onglet** pour une livraison, un prix, une recherche Leboncoin, une exécution GitHub Actions, des Drops Twitch ou une page surveillée. Vous pouvez fermer l’onglet. Le suivi s’arrête à la fermeture de la fenêtre.
- Les 16 addons proposent des cartes adaptées à leur activité, avec notamment les courbes de prix, l’avancement des livraisons et la position de lecture.
- Les créateurs d’addons peuvent déclarer des tâches de fond facultatives et dessiner des icônes et graphiques dans les cartes.

## 0.5.37 — 2027-01-01

Sur ordinateur, la capsule à droite de la barre d’adresse regroupe les activités des onglets ouverts dans la fenêtre. Survolez-la pour les voir, puis cliquez sur une activité pour retrouver son onglet.

### Addons
- **GitHub 2** ajoute les favoris, le tableau de bord, l’explorateur de fichiers et le téléchargement de dossiers publics. **Twitch 2** ajoute la mosaïque, le mini-lecteur, les alertes de direct et le suivi des drops.
- Retrouvez **Suivi de colis**, **Amazon+**, **Leboncoin+**, **Gmail+**, **Netflix+** et **Anime+** dans Réglages › Addons.
- Sur les autres sites aussi, surveillez une zone avec **Site Watcher**, un montant avec **Price Tracker** ou attendez un texte avec **Auto Refresh intelligent**. Gardez les onglets ouverts pendant la surveillance.
- **Anti-spoiler** floute les publications associées aux mots choisis. **Custom Website** mémorise les éléments que vous déplacez ou masquez.

## 0.5.36 — 2027-01-01

Suivez votre commande Uber Eats à droite de la barre d’adresse pendant que vous consultez d’autres onglets. Un clic sur le suivi vous ramène à la commande.

### Addons
- Installez **Uber Eats** dans Réglages › Addons, puis gardez la page de suivi ouverte dans la même fenêtre. L’addon reconnaît les étapes affichées en français et en anglais.
- Quatre segments indiquent la progression. Celui de l’étape en cours pulse. Dans une barre étroite, survolez les segments pour lire le détail.
- Les créateurs d’addons peuvent afficher un état temporaire dans la barre d’outils sur ordinateur avec `titan.browser.status`.

## 0.5.35 — 2026-12-30

Des profils séparés pour le travail et le personnel, la capture des pages, le DNS sécurisé, les vidéos dans une fenêtre flottante ; sur Mac, les notifications des sites et les certificats de votre box ou de votre NAS.

### Nouveautés
- **Capturer la page**, au clic droit dans une page : « Toute la page », « La page visible » ou « Un élément… », à choisir d'un clic. L'image va dans le presse-papiers ; un aperçu s'affiche en bas à droite, avec « Enregistrer » pour la garder dans les téléchargements. Une très longue page est réduite, puis coupée si besoin.
- Mac, bord à bord : la disposition des onglets est respectée. Par défaut, les onglets prennent la place de la barre des menus, de part et d'autre de l'encoche, et l'adresse garde sa ligne dessous. Avec la **Barre unique** (Réglages › Onglets), tout tient sur une seule ligne, comme avant.
- Mac, bord à bord : un **éclair** montre que le Mac est branché, à côté de la batterie.
- **Profils** (menu ⋮ › Profils) : travail, personnel… Chacun a ses onglets, marque-pages, mots de passe, connexions, extensions et réglages, dans ses propres fenêtres. Une pastille de couleur dit lequel est ouvert.
- **DNS sécurisé** et **proxy** (Réglages › Confidentialité › Réseau) : votre opérateur ne voit plus le nom des sites que vous ouvrez. Cloudflare, Quad9, FDN, AdGuard, Google ou votre propre service, avec un bouton pour l'essayer. Proxy HTTP ou SOCKS 5, avec des exceptions.
- **Image dans l'image** : au survol d'une vidéo, un bouton la détache dans une petite fenêtre qui reste devant les autres.
- Mac : les **notifications des sites** (messageries, agenda…) s'affichent dans le centre de notifications, avec votre accord, tant que leur onglet est ouvert.
- Mac : un **certificat non reconnu** (box, NAS, serveur personnel) n'est plus une impasse. TitanFox explique le risque et permet de continuer, pour 30 jours et pour ce certificat seulement.
- Mac : les sites peuvent demander votre **position**, avec votre accord.
- **Adresses et cartes bancaires** (Windows et Mac) : TitanFox propose de les enregistrer, puis de les remplir d'un clic. Les cartes, seulement sur les sites sécurisés et après confirmation par Windows Hello, Touch ID ou le mot de passe du Mac ; le cryptogramme n'est jamais gardé. Chez un prestataire (Stripe, Adyen…), la liste nomme le site qui recevra la carte. Tout se gère dans la page « Adresses et cartes ».
- **Moteurs de recherche au choix** (Réglages › Recherche) : ajoutez le vôtre avec son adresse. Dans la barre d'adresse, un mot-clé suivi d'un espace cherche avec son moteur, comme « @google météo ».
- **Raccourcis clavier personnalisables** (Réglages › Raccourcis) : cliquez sur une combinaison, tapez la nouvelle. Les conflits sont signalés, et les menus affichent vos raccourcis.
- **Liste de lecture** : « Lire plus tard » au clic droit d'un onglet, d'une page ou d'un lien. La liste est dans ⋮ › Marque-pages.
- **Lecture à voix haute** : ⋮ › Page et outils, ou le mode lecture, avec pause, phrase précédente ou suivante, vitesse et voix. La phrase lue est surlignée dans le mode lecture.
- **Enregistrer la page** (Ctrl+S ou ⌘S) : complète en un seul fichier, ou en HTML seul.
- **Scripts utilisateur** (`.user.js`, Greasemonkey et Tampermonkey) : TitanFox montre l'auteur, les sites visés et les permissions avant d'installer. Depuis un fichier sur ordinateur, depuis un lien ou un fichier sur Android.

### Android
- **Mots de passe** : TitanFox propose de les enregistrer après une connexion et les remplit au toucher. Ils sont chiffrés par le téléphone, visibles après déverrouillage, et synchronisables avec les ordinateurs sous Windows (à activer sur chaque appareil). Si Google ou une autre application s'en occupe déjà, TitanFox demande une fois qui doit le faire.
- **Capturer la page**, dans le menu ⋮ : toute la page, la page visible ou un élément. L'image est copiée, à enregistrer ou à partager.
- **Notifications des sites**, avec votre accord, tant que leur onglet est ouvert.

### Corrections
- Mac et Android : les **sites protégés par mot de passe** (« htaccess ») demandent l'identifiant et le mot de passe, au lieu d'afficher directement leur page de refus. Le site qui les demande est indiqué, et TitanFox prévient si la connexion n'est pas chiffrée. Les fichiers de ces sites se téléchargent aussi. Sur Android, la question reste avec son onglet.
- Mac : ⌘1 à ⌘9, depuis une page, mènent au bon onglet. L'historique est ⌘Y, dans les pages comme dans l'interface.
- Mac : après un changement de réglage (mode sombre, bloqueur, addons…), les pages suivantes perdaient les scripts de TitanFox, donc le mode sombre, les raccourcis et le choix d'un élément. Ils restent en place.
- Mac : les **raccourcis ⌘ des sites** arrivent enfin aux pages : ⌘B dans un document en ligne, ⌘K dans une messagerie… ⌘S va d'abord au site s'il s'en sert.
- Mac : les raccourcis et le choix d'un élément marchent aussi dans une page ouverte depuis l'ordinateur (fichier local).
- Windows : rouvrir la même page dans un onglet ne lui fait plus perdre son titre.
- **Addons** : leur code reste cantonné aux sites qu'ils annoncent, et une page ne peut plus parler à leur place.

## 0.5.33 — 2026-12-29

Les captchas ne sont plus gênés par la protection contre le pistage.

### Corrections
- **Captchas** (hCaptcha, reCAPTCHA, Cloudflare…) : la protection de l'empreinte et le mode sombre n'entrent plus dans leur cadre. Ils y voyaient un navigateur retouché et pouvaient refuser de se valider, par exemple à la connexion de Steam.
- La carte graphique annoncée par cette protection correspond au système : un Mac ou un téléphone n'annonce plus une carte de Windows.

## 0.5.32 — 2026-12-29

Sur Mac, les icônes des sites s'affichent enfin, et l'économie automatique suit la batterie. Le menu est plus court, et un problème se signale en un clic.

### Nouveautés
- **Menu regroupé** : l'historique et les onglets, les marque-pages, les extensions, la page et l'affichage ont chacun leur sous-menu.
- **Mode développeur** (Réglages › Développeurs) : le clic droit sur un onglet propose « Copier les logs », avec son état, ses chargements et ses erreurs. « Copier le debug du navigateur » rassemble versions, réglages, onglets, journaux et derniers plantages. Sans mots de passe, cookies, courriels ni paramètres des adresses.
- Mac : **économie automatique** sur batterie ou en mode économie d'énergie, comme sous Windows. En bord à bord, une feuille le montre à côté de la batterie, qui devient jaune en mode économie d'énergie.

### Corrections
- Mac, bord à bord avec le Dock gardé : les icônes du Dock qui grossissent, la **recherche de macOS** et le sélecteur ⌘Tab passaient sous la fenêtre. TitanFox leur laisse la place, puis la reprend ; la barre des menus revient pendant ce temps.
- Mac : **icônes des sites**. Le moteur de Safari ne les donne pas aux applications ; TitanFox va maintenant les chercher lui-même, y compris les icônes vectorielles, celles qu'un site réserve à ses visiteurs connectés et celles qui changent en cours de route. Un favori prend son icône dès que son site a été ouvert une fois. Les onglets reprennent aussi la couleur de leur site.

## 0.5.31 — 2026-12-28

Sur Mac, le bord à bord peut garder le Dock à l'écran : TitanFox le demande à la première utilisation.

### Nouveautés
- Mac : **bord à bord avec ou sans le Dock**. Caché, la page gagne sa place ; gardé, la fenêtre s'arrête à son bord, en bas comme sur un côté. La question est posée une seule fois, puis le choix se change dans Réglages › Onglets. Une page ou une vidéo en plein écran prend toujours tout l'écran.

## 0.5.30 — 2026-12-27

Sur Mac, Bitwarden propose tes identifiants directement dans les champs des sites.

### Corrections
- Mac : **suggestions de Bitwarden dans les champs** (identifiant, mot de passe) : son script n'arrivait jamais dans les pages, faute de constantes que seul Chrome fournit. TitanFox les donne maintenant à toutes les extensions. À activer une fois dans Bitwarden : Paramètres, Saisie automatique.
- Mac : les pages des extensions ont la même adresse que dans Chrome (`chrome-extension://`), que certaines vérifient avant de s'afficher.

## 0.5.29 — 2026-12-27

Sur Mac, Bitwarden redemande bien le mot de passe : son écran de déverrouillage ne charge plus sans fin.

### Corrections
- Mac : **extensions récentes du Chrome Web Store** : TitanFox leur fournit ce que le moteur de Safari n'a pas encore (`Symbol.dispose`). Sans cela, Bitwarden n'affichait jamais le champ du mot de passe.
- Mac : une extension qui ouvre une connexion en direct (`WebSocket`) depuis son code de fond **ne fige plus** ses pages. Elle se croit hors ligne pour cette connexion ; Bitwarden garde sa synchronisation périodique.
- Mac : une extension **ne plante plus** quand son code de fond demande la liste de ses fenêtres (Bitwarden le fait pour savoir s'il doit se verrouiller).
- Mac : **Bitwarden** attend dix secondes entre deux vérifications de son délai de verrouillage, comme dans Safari, au lieu de vérifier sans pause.

## 0.5.28 — 2026-12-26

Sur Mac, le bord à bord a ses boutons fermer, réduire et rétablir, et chaque application web retient le sien.

### Nouveautés
- Mac : **boutons de la fenêtre en bord à bord**, à gauche comme d'habitude : fermer, réduire dans le Dock, et la pastille verte pour revenir à une fenêtre normale.
- Mac : **bord à bord pour les applications web** (menu ⋮ de l'application ou ⌃⌘E). Chaque application retient son choix, séparément du navigateur.
- Mac : la barre des menus et le Dock suivent la fenêtre qui est devant.

## 0.5.27 — 2026-12-25

Sur Android aussi, TitanFox peut prendre la place de la barre d'état, autour de la caméra : la page gagne cette hauteur.

### Nouveautés
- Android : **bord à bord** (*Réglages › Disposition et pliables*). L'adresse d'un côté de la caméra, l'heure, la batterie et les onglets de l'autre. Glisser depuis le haut de l'écran montre vos notifications.
- Android : le mode est proposé une fois, au premier lancement après la mise à jour.

## 0.5.26 — 2026-12-25

Sur Mac, TitanFox peut occuper tout l'écran, autour de l'encoche : l'adresse d'un côté, les onglets de l'autre, et plus de place pour la page.

### Nouveautés
- Mac : **bord à bord** (*Réglages › Onglets*, menu ⋮ ou ⌃⌘E). La barre de TitanFox prend la place de la barre des menus, de part et d'autre de l'encoche, avec l'heure et la batterie à droite. La barre des menus et le Dock sont cachés tant que TitanFox est devant.
- Mac : le mode est proposé une fois, au premier lancement après la mise à jour.

### Corrections
- Ordinateur : quand les flèches de la barre d'onglets apparaissent, l'onglet actif reste visible.

## 0.5.25 — 2026-12-25

Un clic droit sur Actualiser vide le cache ou les données du site. Un téléchargement classique, comme dans Chrome, pour les sites qui refusent ceux de TitanFox. Retirer un téléchargement de la liste ne l'ouvre plus.

### Nouveautés
- Ordinateur : **clic droit sur Actualiser** : actualiser sans le cache (Ctrl+Maj+R), vider tout le cache, ou effacer les cookies et données du site.
- Ordinateur : **téléchargement classique** (page Téléchargements ou *Réglages › Téléchargements*) : la page télécharge elle-même le fichier, en une seule fois, comme dans Chrome. Pour les sites qui refusent les téléchargements de TitanFox.
- Ordinateur : ce mode sert tout seul pour les fichiers que seule la page peut fournir : exports, images générées, réponses à un formulaire.

### Corrections
- Ordinateur : **la croix d'un téléchargement ouvrait le fichier** en plus de le retirer de la liste. « Afficher dans le dossier » aussi.
- Mac : **« http: invalid format »** en téléchargeant un fichier depuis Google Cloud Shell, ou tout fichier fabriqué par une page (exports, images générées…). Il est maintenant enregistré et rejoint la liste.
- Mac : un fichier réservé aux personnes connectées se télécharge : TitanFox le demande avec les cookies du site.

## 0.5.24 — 2026-12-25

Sur Mac, les liens vers d'autres applications (Claude, Zoom…) s'ouvrent enfin. Les téléchargements montrent leur nombre et leur avancement.

### Nouveautés
- Ordinateur : **téléchargements en un coup d'œil**. Un cercle se remplit autour du bouton, avec le nombre de fichiers en cours. L'avancement s'affiche aussi sur l'icône du Dock (Mac, avec le nombre) et de la barre des tâches (Windows).

### Corrections
- Mac : **« Ouvrir l'application » ne faisait rien** (retour de connexion vers Claude, réunion Zoom, adresse e-mail…). TitanFox demande maintenant s'il peut ouvrir l'application, et retient la réponse pour le site.
- **Une longue adresse copiée d'un terminal** (connexion à Google Cloud) partait en recherche : le terminal la coupe en plusieurs lignes. Elle est recollée et s'ouvre.

## 0.5.23 — 2026-12-24

Avec une mauvaise connexion, votre serveur TitanFox peut réduire les images et les pages avant de les envoyer. Sur Mac, TitanFox peut devenir le navigateur par défaut.

### Nouveautés
- **Optimisation réseau** (Windows et Android) : « Activer l'optimisation réseau » dans le menu ⋮. Votre serveur télécharge les images et les pages, les réduit, puis les envoie au navigateur. Mesuré sur quatre pages connues : moitié moins de données pour les images. Deux niveaux et les données économisées dans Réglages › Performance. Sur Android, seules les images passent par le serveur.
- Vos cookies ne passent jamais par le serveur : ce qui demande un compte se charge en direct. Rien n'y passe en navigation privée, ni depuis votre réseau local. Si le serveur ne répond pas, la page se charge normalement.
- Demande le serveur de synchronisation 0.5.23 et un compte dessus. L'optimisation réseau n'est pas disponible sur Mac.
- Mac : **navigateur par défaut**. Réglages › Démarrage › « Définir par défaut » ; macOS demande de confirmer. TitanFox figure aussi dans la liste des navigateurs des Réglages Système, et dans « Ouvrir avec » pour les pages web, les PDF et les images SVG.
- Mac : un lien cliqué dans une autre application (Mail, Messages…) s'ouvre dans TitanFox, qu'il soit déjà lancé ou non. Un fichier déposé sur son icône aussi.

## 0.5.22 — 2026-12-23

Sur Mac, Google Drive ne se fige plus. Et une page figée ne bloque plus son onglet : TitanFox le dit et propose de la relancer.

### Nouveautés
- Mac et Windows : **pages qui ne répondent plus**. Au bout d'une dizaine de secondes, TitanFox propose de relancer la page, d'attendre ou de fermer l'onglet. Sur Mac, il note où la page est bloquée (`logs/page-figee.txt`, sans son contenu), pour en trouver la cause.

### Corrections
- Mac : **Google Drive se figeait**, sans issue. TitanFox s'annonçait comme Chrome, alors qu'il a le moteur de Safari : Google lui envoyait des pages prévues pour Chrome. Il s'annonce maintenant comme Safari. Le réglage « Navigateur annoncé aux sites » permet toujours d'en changer.

## 0.5.21 — 2026-12-23

Pilotage par un assistant refait : il s'allume tout de suite, avec une clé par assistant, et offre les outils du serveur MCP de Chrome. Les favoris se rangent par glisser-déposer jusque dans les dossiers, et YouTube se télécharge avec votre session quand il l'exige.

### Nouveautés
- Ordinateur : **clés d'accès pour les assistants** (Réglages › Développeurs). Une clé par assistant, avec ses droits (agir ou seulement lire, fichiers du PC, réseau local), la date de son dernier usage et un bouton pour la révoquer.
- Ordinateur : **pilotage depuis le réseau local**, coupé par défaut et réservé aux clés qui en ont le droit.
- Ordinateur : **configurations prêtes à coller** pour Claude Code, Claude Desktop, Cursor… Sur ce PC, l'assistant peut lancer TitanFox lui-même, sans clé à copier.
- Windows : **les outils du serveur MCP de Chrome** (Chrome DevTools MCP) : voir et cliquer, remplir des formulaires, naviguer, captures, émulation, console, réseau, styles, performance, audits, mémoire, vidéo. Sur Mac et avec Servo, un jeu réduit.
- Ordinateur : **favoris à réorganiser par glisser-déposer dans les dossiers** aussi, plus seulement dans la barre. Les dossiers entiers se déplacent ; en rester au-dessus d'un les ouvre, pour y déposer à la bonne place.
- Ordinateur : **choix du dossier en ajoutant un favori**. L'étoile (Ctrl+D) ouvre un panneau : nom, dossier, nouveau dossier. Un second clic modifie ou retire le favori. Le dernier dossier choisi est repris pour le suivant.
- Ordinateur, addon YouTube : **télécharger avec votre session YouTube** quand le site l'exige (« prouvez que vous n'êtes pas un robot », vidéo privée, réservée aux membres ou à un âge). TitanFox demande votre accord : le téléchargement se fait au nom de votre compte, que YouTube peut limiter s'il télécharge beaucoup. La session reste sur l'ordinateur et n'est jamais montrée à la page. « Toujours pour YouTube » au choix, coupé par défaut.
- La **version du serveur de synchronisation** s'affiche dans les réglages de la synchronisation, sur ordinateur et Android.
- Ordinateur : dans un dossier de favoris, la ligne de retour au dossier précédent est tout en bas.

### Corrections
- « Autoriser le contrôle par un assistant » restait sur « Sera actif au prochain démarrage » : le réglage n'était lu qu'à l'ouverture de la première fenêtre, et une erreur ne se voyait pas. Il agit maintenant tout de suite, et la raison s'affiche si le port est pris.
- Synchronisation, sur ordinateur : un favori ajouté, rangé ou supprimé attendait le prochain changement d'onglet, ou jusqu'à cinq minutes. Il part maintenant tout de suite, et les autres fenêtres ouvertes suivent aussi.
- Ordinateur, addon YouTube : chaque téléchargement interrogeait YouTube deux fois, ce qui rapprochait du refus « robot ». L'analyse faite pour choisir la qualité est maintenant reprise, et un refus n'est pas redemandé aussitôt.
- Windows : les pages pouvaient rester figées quand TitanFox passait au premier plan (lien ouvert depuis une autre application, par exemple), jusqu'à ce qu'on appuie sur une touche.
- Deux TitanFox pouvaient tourner côte à côte, l'un sans fenêtre, après un redémarrage ou une mise à jour.

## 0.5.20 — 2026-12-22

Sur ordinateur : deux pages côte à côte, un mode lecture, la traduction des pages et un gestionnaire de mots de passe.

### Nouveautés
- Ordinateur : **deux pages côte à côte**. Clic droit sur un onglet, « Ouvrir un onglet à côté » ou « Afficher à côté de l'onglet actif » ; deux onglets sélectionnés s'affichent ensemble ; sous Windows, le menu d'un lien propose « Ouvrir le lien à côté ». La séparation se glisse, les pages s'inversent, et la paire revient au prochain lancement.
- Ordinateur : **mode lecture**. Sur un article, un livre apparaît dans la barre d'adresse : un clic, ou F9, affiche le texte seul ; Échap rend la page où vous l'aviez laissée. Thème, police, taille, largeur et interligne au choix, durée de lecture, lecture à voix haute, impression de l'article seul, et « Toujours ouvrir ce site en mode lecture ».
- Ordinateur : **traduction des pages, faite sur votre ordinateur**. Quand une page est dans une autre langue, une icône apparaît dans la barre d'adresse. Le moteur et les modèles sont ceux de Firefox : le texte des pages n'est envoyé à aucun service. Les modèles (environ 25 Mo par langue) se téléchargent une fois, chez Mozilla, avec votre accord. L'original revient d'un clic, et les réglages permettent de choisir les langues à toujours ou ne jamais traduire.
- Ordinateur : **gestionnaire de mots de passe**. TitanFox propose d'enregistrer un identifiant après une connexion, l'affiche sous le champ à la visite suivante et le remplit au clic, jamais tout seul. Il propose un mot de passe fort aux inscriptions et signale ceux qui sont faibles ou réutilisés, sans rien envoyer. La page « Mots de passe » permet de chercher, modifier, importer (Chrome, Edge, Firefox, Bitwarden) et exporter. Tout est chiffré sur l'ordinateur, avec une clé protégée par Windows ou le Trousseau du Mac. Si Bitwarden ou une autre extension de ce genre est active, TitanFox lui laisse la place. Sous Windows, ils peuvent être synchronisés entre ordinateurs, chiffrés de bout en bout ; c'est désactivé par défaut.

## 0.5.19 — 2026-12-22

Correctif important sous Windows : passer la souris sur les onglets pouvait
arrêter le moteur, et toutes les pages avec lui.

### Corrections
- Windows : « Le moteur de rendu s'est arrêté » en survolant un onglet, pendant que sa carte mesurait la mémoire et le processeur des pages (depuis la 0.5.9).
- Ordinateur : la carte météo de l'accueil dit « Météo indisponible pour le moment » au lieu d'un message technique.

## 0.5.18 — 2026-12-22

Sur ordinateur, les onglets peuvent partager la ligne de la barre d'adresse,
à gauche ou à droite. L'addon YouTube télécharge les vidéos en MP4 et les
musiques en MP3, dans toutes les qualités et avec la compression de votre choix.

### Ordinateur
- **Barre unique** (*Réglages › Onglets › Disposition*) : adresse, outils et onglets sur une seule ligne. Onglets à gauche ou à droite ; la séparation se glisse pour partager la largeur. Fenêtre étroite : les boutons secondaires passent dans le menu.
- Addon YouTube : **Alt+T**, ou la flèche dans les commandes du lecteur. MP4 d'origine ou compressé (H.264, H.265, taille précise), MP3 de 64 à 320 kbit/s.
- La réception et la conversion se suivent dans les téléchargements, avec pause et reprise.
- Les outils (yt-dlp, ffmpeg, deno, environ 100 Mo) ne s'installent qu'à la première utilisation, après votre accord.

### Addons
- Nouvelle fonction `titan.media`, pour les addons qui déclarent la permission `media`.

## 0.5.17 — 2026-12-22

Sur ordinateur, les onglets ne restent plus bloqués en chargement, et les
publicités qui s'ouvrent dans un onglet sont arrêtées avant de vous faire
changer de page, avec un avis sous le bouclier. TitanFox accueille aussi
des addons, dont un premier pour YouTube Music.

### Nouveautés
- Windows : avis « Onglet bloqué » sous le bouclier, avec « Ouvrir » et « Autoriser ce site » ; le panneau du bouclier garde la liste des onglets bloqués sur la page.
- Windows : les onglets et fenêtres au comportement de publicité sont refusés même si leur domaine n'est dans aucune liste : ouverts sans geste, ou vers un autre site que le lien touché. Réglable dans Réglages › Bloqueur de publicités (publicités connues, suspectes aussi, tout sauf les liens).
- Addons de TitanFox : de petits modules qui modifient les sites et le navigateur, avec leurs réglages (Réglages › Addons). Ils marchent dans les onglets et dans les applications web installées, et les mêmes fichiers servent sur Windows, macOS et Android. Pour en écrire : `addons/README.md`, et `addons/README-IA.md` pour une IA.
- Catalogue des addons sur GitHub : TitanFox y cherche les addons disponibles et met à jour tout seul ceux qui en viennent (réglable, avec une autre adresse si on veut). Un addon installé à la main ou modifié n'est jamais remplacé.
- Addon YouTube Music, livré et actif : publicités et offres Premium retirées, grand lecteur avec la pochette et les paroles synchronisées (Alt+L), fond et fenêtre aux couleurs du morceau. Tout se règle ou se coupe. Les paroles viennent de lrclib.net, qui reçoit le titre, l'artiste, l'album et la durée.
- Ordinateur : ouverture des fichiers de l'ordinateur. Taper ou coller un chemin (`C:\Users\…\page.html`, `\\serveur\partage`, `/Users/…` sur Mac) ou une adresse `file:///` l'ouvre dans l'onglet ; Ctrl+O ou « Ouvrir un fichier… » dans le menu le choisit.
- Ordinateur : applications web installées sur la page d'accueil (carte « Applications », à masquer dans « Personnaliser les widgets ») et dans les suggestions, avec une étiquette « Application » et un symbole de fenêtre.
- Ordinateur : le champ de recherche de l'accueil propose les mêmes suggestions que la barre d'adresse.
- Ordinateur : « Bloquer cette page » et « Bloquer ce site » dans le panneau du bouclier.
- Ordinateur et Android : les règles des listes faites pour les fenêtres publicitaires (environ 3 500 dans EasyList et Liste FR), ignorées jusqu'ici, sont appliquées.

### Corrections
- Android : après un lien ouvert depuis une autre application (Gemini, messagerie…), « Retour » y ramène. Les pages de redirection, qui renvoyaient sans fin vers la page, sont sautées, et l'onglet se ferme.
- Windows : un onglet quitté pendant son chargement était suspendu trop tôt et restait en « Chargement… ». Il finit maintenant de charger avant d'être mis en pause.
- Windows : une fenêtre ouverte par une page ne s'affiche qu'une fois sa vraie adresse connue ; une redirection vers une publicité ne change plus d'onglet.

## 0.5.16 — 2026-12-22

Sur Android, les adresses en http s'ouvrent enfin, dont celles du réseau
local (box, NAS, serveur), et une page de TitanFox remplace l'écran
d'erreur brut d'Android.

### Nouveautés
- Android : page « Ce site n'est pas sécurisé » pour les sites publics en http et les certificats refusés, avec « Essayer en HTTPS », « Retour » et « Continuer quand même ». Le choix est gardé 30 jours pour ce site (oublié avec les onglets privés) et se retire dans le panneau du bouclier.
- Android : pages claires quand on est hors ligne, que le site est introuvable, ne répond pas ou met trop de temps, avec « Réessayer ».

### Corrections
- Android : les adresses en http affichaient « ERR_CLEARTEXT_NOT_PERMITTED ». Celles du réseau local s'ouvrent directement.
- Android : un serveur personnel avec un certificat non signé peut être ouvert, après avertissement.

## 0.5.15 — 2026-12-21

Les mises à jour ne restent plus bloquées par un ancien processus, et une
flèche à gauche des onglets permet de passer d'une fenêtre à l'autre et de
retrouver les onglets des fenêtres fermées. Le bloqueur travaille moins au
démarrage et à chaque requête.

### Nouveautés
- Ordinateur : flèche tout à gauche de la barre d'onglets, avec les fenêtres ouvertes et les vingt dernières fermées. Un clic affiche les onglets d'une fenêtre fermée à la place de ceux en cours (gardés dans la liste) ; l'icône de droite l'ouvre à part.
- Windows : bouton « Forcer (administrateur) » quand une mise à jour ne peut pas s'installer. TitanFox demande les droits à Windows, arrête ses anciens processus, installe, puis se relance sans ces droits.

### Corrections
- Windows : au lancement, le moteur pouvait ne jamais démarrer (roue qui tourne sans fin) quand il se déclarait prêt trop vite, surtout sur un PC rapide.
- Windows : la page en cours de chargement pouvait rester blanche pour toujours quand le bloqueur s'installait ou recevait de nouvelles listes (première page d'une nouvelle installation, notamment).
- Windows : « Accès refusé » à l'installation d'une mise à jour quand un moteur de la version précédente tournait encore.
- Une installation qui échoue garde le téléchargement : elle est retentée au lancement suivant.

### Changements
- Windows : les listes du bloqueur ne sont plus reconverties à chaque lancement quand elles n'ont pas changé, et une vérification attend la fin du démarrage.
- Windows : les en-têtes de confidentialité (Sec-GPC, DNT) ne font plus qu'une règle du bloqueur au lieu de deux.

## 0.5.14 — 2026-12-21

Correctif du mode sombre : il ne recouvre plus d'un cadre gris les vidéos
sur lesquelles un site pose un cadre transparent, comme les extensions de
chaîne de Twitch.

### Corrections
- Mode sombre et protection contre les flashs blancs : un cadre intégré transparent reste transparent (la vidéo d'un live Twitch n'est plus recouverte de gris) ; ses textes et ses panneaux clairs sont toujours assombris.
- Twitch : l'emplacement réservé à une publicité autour de la vidéo est masqué quand la publicité est bloquée, et la vidéo reprend toute la hauteur.
- Mode sombre « filtre » et « filtre + » : le bas des pages courtes et les pages sans fond ne deviennent plus blancs.

## 0.5.13 — 2026-12-21

Une version consacrée à la solidité et à la vitesse. Les connexions ne
disparaissent plus quand on change le GPU ou le défilement fluide, une
page plantée le dit, les onglets d'arrière-plan restent suspendus au lieu
d'être rechargés, la barre d'adresse cherche en arrière-plan avec un
index, les fenêtres reviennent à leur place et les fenêtres privées ont
aussi le bloqueur intégré. Sur téléphone, l'APK est deux fois plus léger.

### Nouveautés
- Ordinateur : taille, position et état agrandi des fenêtres retrouvés à la réouverture (si la fenêtre tient encore sur un écran branché).
- Ordinateur : fenêtres privées avec le bloqueur intégré au moteur (dossier jetable propre à la fenêtre, supprimé à sa fermeture ou au lancement suivant) : une page lourde n'y fige plus les autres onglets.
- Ordinateur : réglage « Conserver l'historique » (*Réglages › Stockage*, un an par défaut) : les pages plus anciennes sont oubliées chaque jour, aussi sur les appareils synchronisés.
- Ordinateur : popup des extensions à la taille de son contenu, comme Chrome (Bitwarden : 380 × 600).

### Changements
- Ordinateur : les onglets d'arrière-plan ne sont plus rechargés au bout de 30 minutes : ils restent suspendus et ne sont déchargés que si la mémoire manque, les plus anciens d'abord. Un onglet avec un formulaire en cours n'est jamais déchargé, et un onglet déchargé se rouvre à la même position. « Ne jamais mettre en veille » empêche aussi sa suspension.
- macOS : les vidéos muettes des onglets d'arrière-plan se mettent en pause et reprennent au retour ; les onglets ne sont déchargés qu'après 2 heures, ou plus tôt si la mémoire manque.
- Ordinateur : un seul dossier de données pour WebView2 (cookies, connexions, extensions), quels que soient le GPU et le défilement fluide ; l'ancien dossier est repris au premier lancement.
- Ordinateur : un réglage changé dans une fenêtre est repris par les autres (il était écrasé au prochain enregistrement de l'autre fenêtre).
- Android : APK environ deux fois plus léger (64 bits seulement, bibliothèque compilée pour la taille).
- Publication plus rapide : les tests déjà passés par la CI ne sont pas rejoués, et Servo n'est retesté et recompilé que s'il change.

### Performances
- Ordinateur : barre d'adresse plus fluide : historique et marque-pages cherchés en arrière-plan avec un index (environ 10 fois plus rapide sur un gros historique).
- Ordinateur : plus de gel de l'interface quand la base est occupée : visites, titres, icônes et session s'enregistrent en arrière-plan.
- Ordinateur : l'icône de chargement d'un onglet ne redessine plus toute la fenêtre à chaque image.
- Ordinateur (Windows) : plus de capture de la page après chaque navigation, seul l'onglet affiché est redimensionné, et des réglages inchangés ne réinstallent plus le script des pages dans chaque onglet.

### Corrections
- Ordinateur (Windows) : une page dont le processus s'arrête affiche « Cette page a planté », avec la cause et le bouton pour la recharger (elle restait blanche) ; si tout le moteur s'arrête, TitanFox propose de le relancer.
- Ordinateur : la carte au survol des onglets se ferme quand le pointeur passe directement de l'onglet à la page.
- Ordinateur : bouton d'une extension épinglée (Bitwarden…) qui ouvrait la page des extensions : sans identifiant annoncé par WebView2, TitanFox calcule celui que Chromium donne au dossier de l'extension.
- Ordinateur : journal du moteur (`data/logs/webview.log`) plus précis sur les extensions et leurs popups.

## 0.5.12 — 2026-12-21

La barre d'onglets défile enfin à la molette même au-dessus des onglets,
avec des flèches quand elle déborde. Sur téléphone, la navigation privée
peut avoir sa propre disposition.

### Nouveautés
- Ordinateur : flèches ‹ › aux deux bouts de la barre d'onglets quand elle déborde.
- Android : *Disposition et pliables* › « Réglages différents en navigation privée » : un onglet « Navigation privée » règle la même page pour les onglets privés (barre d'adresse, onglets, écran déplié, mode table, mode livre, gestes…). Elle part d'une copie de la disposition classique.

### Corrections
- Ordinateur : la molette ne faisait défiler la barre d'onglets qu'entre les onglets ; chaque onglet la fait maintenant défiler, comme la colonne d'onglets sur le côté.

## 0.5.11 — 2026-12-21

Les connexions « Se connecter avec Google » (et Apple, Microsoft…)
reviennent au site : sur Mac, la fenêtre de connexion reste liée à la page
qui l'a ouverte ; sur PC, le bloqueur intégré ne retire plus les cookies
d'un site quand on y arrive depuis un autre.

### Corrections
- Ordinateur : avec « Bloquer les cookies tiers », le bloqueur intégré au moteur (depuis la 0.5.9) retirait aussi les cookies des pages ouvertes depuis un autre site : lien suivi, retour d'une connexion Google, fenêtre de connexion. Le site paraissait déconnecté. Seules les sous-ressources tierces perdent maintenant leurs cookies, comme en mode TitanFox.
- macOS : une fenêtre demandée avec une taille (connexion Google, Apple, Microsoft, paiement) s'ouvre en vraie fenêtre au-dessus de TitanFox, liée à la page (`window.opener`) et fermée par le site une fois la connexion faite, au lieu d'un onglet sans lien avec elle. Elle garde l'agent utilisateur de la page.

## 0.5.10 — 2026-12-20

Trop d'onglets pour la largeur de la fenêtre : la barre défile au lieu de
cacher des onglets hors de la fenêtre ou sous ses boutons. Sur Mac,
TitanFox rattrape la version Windows : bloqueur de publicités, carte au
survol des onglets, dialogues des pages, et extensions du Chrome Web Store
dès macOS 15.4 (Bitwarden remplit les mots de passe) ; il a aussi son
icône, se met à jour tout seul et s'agrandit d'un double-clic sur la barre
du haut.

### Nouveautés
- Ordinateur : la barre d'onglets défile (molette ou pavé tactile) quand les onglets n'y tiennent plus ; l'onglet actif est toujours ramené dans la partie visible et le bouton « + » reste à droite. Même chose pour les onglets d'une application web.
- macOS : bloqueur de publicités : listes de filtres et « Mes filtres » appliqués par WebKit lui-même ; « Bloquer ce site », sites autorisés, fenêtres publicitaires refusées, compteur du bouclier.
- macOS : extensions du Chrome Web Store (macOS 15.4 et plus récent, réglage « Extensions » activé, comme sous Windows) : chargées dans toutes les fenêtres sauf en navigation privée, données conservées entre les lancements, permissions du manifeste accordées ; popup sous leur bouton de la barre d'outils, pages d'options et onglets ouverts par les extensions.
- macOS : Bitwarden : remplissage automatique et suggestions dans les pages, raccourcis ⌘⇧L et ⌘⇧Y, copier-coller et export du coffre. Pas avec WebKit : déverrouillage biométrique, panneau latéral, remplissage des authentifications HTTP, éléments du menu contextuel.
- macOS : carte au survol des onglets : aperçu de la page, mémoire et processeur.
- macOS : son des onglets : icône quand un onglet joue du son, coupure du son.
- macOS : `alert()`, `confirm()`, `prompt()` et demandes de caméra / micro dans les dialogues de TitanFox.
- macOS : inspecteur web de Safari (F12), capture de page, vidage du cache, thème clair ou sombre transmis aux pages.
- macOS : icône de l'application (Dock, Finder, Launchpad).
- macOS : double-clic sur la barre du haut pour agrandir la fenêtre (ou la réduire, selon les réglages du système) et glisser pour la déplacer.
- macOS : mises à jour automatiques, comme sous Windows, quand TitanFox est rangé dans Applications. Seules les versions publiées avec macOS sont proposées.

### Changements
- macOS : les données (historique, marque-pages, session, réglages) sont rangées dans `~/Library/Application Support/TitanFox` et non plus dans `TitanFox.app`, remplacé à chaque mise à jour.

### Corrections
- macOS : adresse à jour sur les sites à une seule page ; Cmd+clic ouvre le lien dans un onglet en arrière-plan ; page d'erreur quand un site ne répond pas ; une adresse invalide ne ferme plus l'application.

## 0.5.9 — 2026-12-20

Une page lourde ne fige plus les autres onglets sur téléphone : moins de
pages restent actives en arrière-plan et les onglets inactifs s'endorment,
réglable dans *Performances*. Sur ordinateur, le bloqueur passe dans le
moteur lui-même : une page lourde ne fait plus attendre les autres onglets.
Survoler un onglet montre
tout de suite une carte avec l'aperçu de la page, sa mémoire et son
processeur, et la croix des onglets peut n'apparaître qu'au survol.

### Nouveautés
- Ordinateur : carte au survol des onglets, sans délai : titre, adresse, aperçu de la page, mémoire et processeur de l'onglet (processus de WebView2, avec le nombre d'onglets qui le partagent). *Réglages › Apparence › Survol des onglets* : carte ou infobulle ; en *Avancé*, aperçu et ressources à afficher ou non.
- Ordinateur : « Croix des onglets seulement au survol » (*Apparence*) : le titre va jusqu'au bout de l'onglet.
- Ordinateur : bloqueur intégré au moteur (WebView2) : les listes sont converties en une extension `declarativeNetRequest`, comme uBlock Origin Lite, et le moteur bloque lui-même, sans demander à TitanFox pour chaque requête. *Bloqueur de publicités › Avancé › Moteur du bloqueur* : « Intégré au moteur (rapide) » (par défaut) ou « TitanFox (compatibilité) » ; retour automatique au mode TitanFox si le moteur refuse l'extension, et toujours en navigation privée.
- Android : *Réglages › Performances* : mise en veille des onglets en arrière-plan après 30 s, 2 min (par défaut), 5 min, 10 min ou jamais ; en *Avancé*, le nombre d'onglets gardés actifs en arrière-plan (2 par défaut, 5 avant) et « Garder éveillés les onglets qui jouent du son ».

### Corrections
- Android : toutes les pages d'Android partagent un même fil de rendu ; jusqu'à 5 pages lourdes restaient actives en arrière-plan et ralentissaient celle affichée. Un onglet qui a encore une fenêtre de connexion ouverte n'est plus endormi.
- Ordinateur : la vérification de chaque requête par le bloqueur ne copie plus tous les réglages de confidentialité et ignore ce qui ne passe pas par le réseau : moins d'attente quand une page lourde charge des centaines de ressources.

## 0.5.8 — 2026-12-18

Les fenêtres publicitaires ne s'ouvrent plus du tout : le bloqueur les
refuse avant même de créer un onglet. Vous pouvez aussi bloquer un site
entier, masquer n'importe quel élément d'une page en le désignant, et
écrire vos propres filtres.

### Nouveautés
- Ordinateur et Android : « Bloquer ce site » (menu du cadenas sur ordinateur, bouclier sur Android) : le site ne s'ouvre plus, une page de TitanFox le remplace, et ses fenêtres sont refusées.
- Ordinateur et Android : « Masquer un élément de la page… » : l'élément sous la souris (ou le doigt) est encadré, « Plus large » prend son parent, « Masquer » l'ajoute à vos filtres ; il reste masqué à chaque visite du site.
- Ordinateur et Android : « Mes filtres » dans les réglages du bloqueur : vos règles au format des listes (`||domaine^`, `site##sélecteur`, `||site^$document`), à ajouter ou retirer.

### Corrections
- Ordinateur et Android : une fenêtre ouverte par une page vers un domaine publicitaire ou de pistage (listes du bloqueur) ou vers un site bloqué est refusée avant d'ouvrir un onglet ; redirigée vers une publicité avant la fin de son chargement, elle est fermée. Elle compte dans le bouclier de la page d'origine.

## 0.5.7 — 2026-12-18

TitanFox se présente aux sites comme Google Chrome par défaut, ou comme le
navigateur de votre choix, et Android gagne les paiements sur le Web. Sur
ordinateur, changer d'onglet ne montre plus une vieille fenêtre de Windows
le temps que la page s'affiche.

### Nouveautés
- Ordinateur et Android : « Navigateur annoncé aux sites » : Chrome (par défaut), Edge, Firefox, Safari, le moteur sans retouche, ou un texte personnalisé ; avec les indices client assortis (`Sec-CH-UA`), les sites voient Chrome et non « WebView ». Ordinateur : *Réglages › Moteur de rendu* ; Android : *Réglages › Confidentialité*.
- Android : paiements sur le Web (Payment Request) avec Google Pay et les autres applications de paiement installées (réglable dans *Confidentialité*).
- Ordinateur : paiements sur le Web en option expérimentale (*Moteur de rendu › Avancé*) : WebView2 ne les documente pas.

### Corrections
- Ordinateur : au changement d'onglet, la zone de la page ne montre plus une fenêtre sans thème (style Windows XP) le temps que la page s'affiche : elle a toujours le fond des pages, et la nouvelle page s'affiche avant que l'ancienne soit masquée.

## 0.5.6 — 2026-12-17

Sur Android, le clavier passe en mode privé dans les onglets privés : il
n'apprend rien et ne garde rien de ce que vous tapez, comme dans Chrome.

### Nouveautés
- Android : clavier en mode privé (« incognito » de Gboard, SwiftKey…) dans la barre d'adresse, les champs des pages et les dialogues quand un onglet privé est affiché.

## 0.5.5 — 2026-12-17

Les applications web (YouTube Music…) ont maintenant le bloqueur, les
extensions et le mode sombre dans leur barre, et les publicités des vidéos
YouTube sont retirées. Sur Android, changer d'onglet reste fluide même avec
beaucoup d'onglets, les aperçus des vidéos se lancent au toucher, et la
navigation privée peut avoir ses propres réglages.

### Nouveautés
- Ordinateur : la barre des applications web a le bouclier du bloqueur, les extensions (épinglées et bouton Extensions) et le mode sombre, comme le navigateur ; les pages de TitanFox ouvertes depuis une application (extensions, réglages) s'affichent dans la fenêtre principale.
- Ordinateur et Android : publicités des vidéos YouTube et YouTube Music retirées quand le bloqueur est actif (le bloqueur réseau ne les voit pas) ; une publicité qui passe quand même est coupée et passée ; emplacements publicitaires masqués.
- Ordinateur : touches multimédia du clavier (lecture, pause, piste suivante) pour la musique et les vidéos des pages.
- Android : lecture automatique des vidéos réglable : « Sans son seulement » (par défaut, comme Chrome : aperçus des vidéos au toucher), « Toujours » ou « Jamais sans toucher la page ».
- Android : réglages propres à la navigation privée (moteur de recherche, suggestions, bloqueur, mode sombre, cookies tiers, lecture automatique), dans *Réglages › Navigation privée*.
- Android : glisser vers le haut sur le bouton des onglets ferme l'onglet affiché (réglable dans *Disposition › Avancé*).

### Corrections
- Android : changer d'onglet ne fige plus l'interface quand il y a beaucoup d'onglets : l'aperçu de la page est copié par le processeur graphique au lieu d'être redessiné, et les pages en trop s'endorment après l'affichage de l'onglet.
- Android : les aperçus de vidéos des sites (au toucher, au survol) ne se lançaient pas : la WebView bloquait même la lecture sans son.
- Ordinateur : une application web n'est plus mise en économie de mémoire automatique sur batterie (la lecture de musique pouvait en souffrir).

## 0.5.4 — 2026-12-16

TitanFox pour Android apparaît dans « Ouvrir avec » pour les pages, les
images, les vidéos et les sons, et ouvre lui-même pages, liens et
téléchargements avec l'application de votre choix.

### Nouveautés
- Android : TitanFox est proposé dans « Ouvrir avec » pour les fichiers des autres applications (pages, textes, images, vidéos, sons) ; « Toujours » en fait l'application par défaut.
- Android : « Ouvrir avec une application… » pour la page affichée (menu), un lien (appui long) et un fichier téléchargé.
- Android : l'accueil propose de faire de TitanFox le navigateur par défaut (jusqu'à refus) ; raccourci vers les applications par défaut d'Android dans *Confidentialité*.

## 0.5.3 — 2026-12-14

Se connecter à X (ou ailleurs) avec un compte Google refonctionne, et
TitanFox pour Android gagne les téléchargements en plusieurs segments et
les torrents, le mode lecture et la gestion des autorisations.

### Nouveautés
- Ordinateur et Android : option « Toujours demander où enregistrer » pour les téléchargements (sinon, le dossier choisi).
- Android : téléchargements comme sur ordinateur, en plusieurs segments à la fois avec reprise, et torrents (liens magnet, fichiers .torrent, aussi depuis d'autres applications) ; écran Téléchargements, notification d'avancement, dossier au choix.
- Android : mode lecture sur les articles (thème clair, sépia ou sombre, taille, police) et « Toujours ouvrir ce site en mode lecture ».
- Android : autorisations des sites (caméra, micro, position) mémorisées et synchronisées avec l'ordinateur ; écran « Autorisations des sites » pour les changer ou les oublier.
- Android : glisser sur la barre d'adresse pour changer d'onglet ; grille des onglets ouverte sur l'onglet actif ; menu des liens à l'endroit du doigt (réglable).
- Android : page d'accueil avec un bouton Navigation privée, une carte « Derniers sites » et les vraies icônes des sites.

### Corrections
- Pages de connexion (Google, Apple, Microsoft, X) : la protection contre le pistage par empreinte n'y retouche plus rien ; leurs contrôles anti-robot refusaient la connexion (« Une erreur inattendue est survenue » sur X).
- « Bloqueur et protections sur ce site » (panneau du bouclier) : un site sans blocage n'a plus non plus de retouches d'empreinte, de balises ni de signaux GPC/DNT.

## 0.5.2 — 2026-12-13

TitanFox pour Android gagne les groupes d'onglets et l'appui long comme
Chrome, deux onglets côte à côte, un pupitre pour piloter la vidéo quand le
pliable est posé, et des dispositions à portée de pouce. La connexion avec
un compte Google ne fait plus planter l'application.

### Nouveautés
- Appui long sur un onglet (grille, barre, colonne, mode table) : afficher à côté, ajouter à un nouveau groupe ou à un groupe existant, retirer du groupe, fermer.
- Groupes d'onglets : nom et couleur (les mêmes que sur ordinateur), repliables, une carte par groupe dans la grille, une étiquette dans la barre et la colonne ; gardés d'un lancement à l'autre ; un lien ouvert depuis un onglet groupé rejoint son groupe.
- Écran large : deux onglets côte à côte (« Afficher à côté ») ; la barre d'adresse sert à la page active, toucher l'autre lui donne la main.
- Mode table en pupitre : sous la page, la barre d'adresse, les commandes de la vidéo ou du son de la page (lecture, ±10 s, position, vitesse, son), des actions (précédente, suivante, recharger, défiler, rechercher) et les onglets.
- Écran large : colonne d'onglets à gauche ou à droite, et barre « à portée de pouce » : tout en bas, les onglets d'un côté, la barre d'adresse de l'autre. Le mode livre suit le même côté.
- Un nouvel onglet met directement le clavier dans la barre d'adresse.
- Réglages « Avancé » repliables pour activer chaque nouveauté séparément.

### Corrections
- Android 14 et plus : la page de connexion Google demandait une clé d'accès (passkey) et Android refusait la demande, faute de permission déclarée ; l'application plantait. TitanFox déclare désormais cette permission, et laisse les clés de côté si Android ne l'accorde pas.

## 0.5.1 — 2026-12-13

Chaque fenêtre garde ses onglets, comme dans Firefox, la synchronisation
emporte aussi vos extensions et leurs réglages, et TitanFox pour Mac
affiche enfin les pages, avec WebKit, le moteur de Safari.

### Nouveautés
- Sessions par fenêtre : chaque fenêtre du navigateur retrouve ses propres onglets. Relancer TitanFox quand il est ouvert rouvre la dernière fenêtre fermée (sinon une fenêtre vide) ; après avoir tout fermé, toutes les fenêtres reviennent, y compris celles fermées une à une juste avant. Menu : « Rouvrir la fenêtre fermée ».
- Synchronisation des extensions du Chrome Web Store entre ordinateurs (installation, désinstallation, activation) et de leurs réglages synchronisés (`chrome.storage.sync`), comme Chrome ; deux réglages dans *Synchronisation*.
- macOS : les pages s'affichent avec WebKit, le moteur de Safari, intégré dans la fenêtre (à la place de Servo) ; menu Édition pour copier-coller dans les pages ; raccourcis ⌘ de TitanFox aussi quand la page a le clavier.
- Applications web : menu « ⋮ » à côté de « Ouvrir dans TitanFox », avec « Désinstaller ».
- macOS : le texte de l'interface s'affiche (il manquait entièrement), on peut taper dans la barre d'adresse, les champs de TitanFox et les pages, et les boutons de la fenêtre ne recouvrent plus les onglets.
- Android, mode livre : au choix, deux onglets côte à côte (touchez une page pour lui donner la barre d'adresse ; sans onglet à côté, choisissez-en un ou ouvrez-en un nouveau), et réglage du déclenchement : à moitié plié, déplié (même à plat), ou sur tout écran large, tablette comprise.
- Économie de mémoire automatique : sur batterie ou en économie d'énergie, mémoire réduite et onglets inactifs mis en veille plus tôt (*Performances*). Sur Android, quand l'économie d'énergie est active.

## 0.5.0 — 2026-12-13

TitanFox arrive sur **Android** : une application native aux couleurs de
TitanFox, pensée comme Chrome sur téléphone, qui s'adapte aux tablettes et
aux téléphones pliables, et se synchronise avec votre serveur comme sur
ordinateur.

### Nouveautés
- Application Android (Android 12 et plus) : moteur WebView d'Android, interface Material 3 avec la même palette que l'ordinateur ou les couleurs du fond d'écran, barre d'outils teintée de la couleur du site.
- Onglets en grille, en barre (en haut ou en bas) ou sur le côté ; barre d'adresse en haut ou en bas.
- Téléphones pliables : disposition propre à l'écran déplié, mode table (page en haut, commandes en bas) et mode livre (onglets à gauche, page à droite).
- Bloqueur de publicités et de traqueurs, comme sur ordinateur : même moteur (adblock-rust), mêmes listes au choix, sites sans blocage ; un bouclier dans la barre d'adresse compte ce qui est bloqué et ouvre le panneau du site.
- Mode sombre des pages, comme sur ordinateur : les cinq algorithmes (Dynamique, Filtre, Filtre+, Statique, Atténué), luminosité, contraste, sépia, niveaux de gris, anti-flash blanc, plage horaire et réglage par site ; raccourci dans le menu.
- Paramètres de pistage (utm_…, fbclid…) retirés des liens suivis.
- Onglets privés, page Nouvel onglet avec raccourcis, suggestions de recherche, recherche dans la page, version pour ordinateur, ajout à l'écran d'accueil, navigateur par défaut.
- Synchronisation : connexion ou création de compte depuis le téléphone, onglets des autres appareils, sessions, instantanés, envoi d'onglets ; même chiffrement de bout en bout que sur ordinateur. Les réglages du bloqueur et du mode sombre passent aussi d'un appareil à l'autre.
- Mises à jour intégrées : l'application trouve la nouvelle version sur GitHub, la télécharge et propose de l'installer.

## 0.4.3 — 2026-12-13

TitanFox se **synchronise sur votre propre serveur** : onglets, historique,
favoris, réglages et applications passent d'un appareil à l'autre,
chiffrés de bout en bout. Le serveur `titanfox-sync` (Windows ou Linux)
est joint à cette version.

### Nouveautés
- *Réglages › Synchronisation* : créer son compte depuis le navigateur (inscription libre ou sur invitation), se connecter, clé de secours en cas d'oubli, code de réinitialisation de l'administrateur.
- Choix détaillé de ce qui est synchronisé : onglets (autres appareils ou miroir), historique et son ancienneté, favoris, réglages, zoom et autorisations des sites, applications installées, instantanés automatiques des onglets, sessions nommées.
- Page *Onglets synchronisés* : les onglets de vos autres appareils (ouvrir, fermer à distance), vos sessions et instantanés à rouvrir ; menu *Envoyer vers <appareil>*.
- Serveur auto-hébergé : un exécutable, une configuration JSON, une base SQLite, page d'administration `/admin` et commandes (comptes, invitations).

### Corrections
- Bitwarden : les fenêtres de l'extension (clé d'accès, déverrouillage) s'affichent dans son popup au lieu d'une fenêtre vide ; la connexion par clé d'accès (passkey) aboutit.

## 0.4.2 — 2026-12-12

Les connexions **« Se connecter avec Google »** et les autres fenêtres de
connexion (OAuth, paiements…) fonctionnent comme dans Chrome et Firefox :
elles s'ouvrent dans une petite fenêtre posée sur la page, qui se ferme
d'elle-même une fois connecté.

### Corrections
- Connexion avec Google (Twitch, etc.) : plus d'onglet vide qui reste bloqué. La page d'origine n'est plus mise en veille pendant la connexion.
- Les fenêtres demandées avec une taille (connexions, paiements, partage) s'ouvrent en fenêtre popup au-dessus du navigateur, les autres en nouvel onglet, toujours liées à la page qui les a ouvertes.
- Bitwarden : *Déverrouiller le compte* depuis le menu de saisie automatique ouvre sa fenêtre de déverrouillage, au lieu d'un onglet noir.
- La zone de page n'affiche plus jamais de barre de titre « TitanFox — contenu » quand une fenêtre s'ouvre ou prend le focus.

## 0.4.1 — 2026-12-12

TitanFox **se met à jour tout seul** : une nouvelle version est trouvée dans
l'heure, téléchargée en arrière-plan et annoncée par une notification ; un
clic sur *Redémarrer* l'installe. Les onglets gagnent aussi en élégance.

### Nouveautés
- Notification de mise à jour en haut à droite : résumé des changements, *Voir plus* pour le détail de chaque version, *Plus tard* pour la fermer.
- Recherche des mises à jour au démarrage puis toutes les heures ; fréquence réglable de 15 min à 24 h (*Réglages › Mises à jour*).
- Téléchargement automatique en arrière-plan (désactivable) : la nouvelle version s'installe au redémarrage, ou au lancement suivant.
- La puce de la barre d'outils suit le téléchargement puis propose *Redémarrer*.
- Une version est publiée automatiquement à chaque modification de la branche principale.

### Améliorations
- Onglets colorés sans dégradé : l'onglet actif, la barre d'outils et la barre de favoris prennent ensemble une teinte unie et légère de la couleur du site ; onglets de fond teintés plus discrètement.
- Le titre et l'icône d'un onglet restent exactement en place, qu'il soit actif ou non.
- Barre de favoris : le même espace au-dessus et en dessous des favoris.

## 0.4.0 — 2026-12-12

TitanFox 0.4.0 passe au **moteur WebView2 (Chromium) par défaut** (avec Servo
toujours commutable en un clic) et introduit le **Mode sombre automatique**
façon Dark Reader avec protection anti-flashs blancs, les **boucliers de
confidentialité** avancés, un **panneau latéral multi-vues** (PC & smartphone),
la nouvelle **page d'accueil Bento Flow**, les **onglets connectés colorés** et
groupables, les **extensions Chrome**, le **gestionnaire de téléchargements**
(HTTP segmenté & torrents) et la **navigation privée**.

### Nouveautés
- **Moteur WebView2 par défaut** : compatibilité web complète dès l'installation, avec bascule à chaud vers Servo dans Réglages › Moteur de rendu.
- **Mode sombre intégré & Anti-flashs blancs** (`Réglages › Features` + bouton lune à côté du bouclier) : 5 algorithmes haute performance (Dynamique, Filtre GPU, Filtre+, Statique, Atténué), détection automatique des sites déjà sombres, mémorisation du mode préféré par site, protection contre les flashs blancs à l'ouverture, et plage horaire d'activation automatique.
- **Confidentialité renforcée (façon Brave Shields)** (`Réglages › Confidentialité`) : blocage des publicités & traqueurs (`adblock-rust`, catalogue de 12 listes + listes personnalisées), prévention du pistage à 4 niveaux, nettoyage automatique des paramètres UTM/fbclid/gclid, mise à niveau HTTPS, protection anti-empreinte (Canvas/WebGL/Audio/Navigator), Global Privacy Control (GPC), Do Not Track, référent strict, blocage des balises `sendBeacon`, blocage optionnel des cookies tiers, scripts tiers et fuites IP WebRTC.
- **Onglet Performances** (`Réglages › Performances`) : mode basse mémoire WebView2, suspension native des onglets en arrière-plan, chargement différé des médias (`loading="lazy"`), blocage de l'autoplay, limitation CPU arrière-plan, accélération matérielle GPU, rasterisation GPU Zero-Copy, préchargement DNS et réduction des animations.
- **Onglets connectés & colorés** : onglet actif fusionné à la barre d'outils par des courbes concaves et un dégradé fluide ; coloration dynamique selon le site (priorité PWA → couleur dominante du favicon → thème de la page) activable dans `Réglages › Apparence`.
- **Groupes d'onglets & sélection multiple** : `Ctrl+clic` et `Maj+clic` pour manipuler plusieurs onglets d'un coup ; groupes façon Chrome (9 couleurs, nommage, repliage, glisser-déposer complet dans la barre ou vers une autre fenêtre) ; détachement et fusion d'onglets entre fenêtres.
- **Panneau latéral à 3 états** (masqué → barre d'icônes → panneau ouvert) : épinglez vos sites ou PWA à gauche en mode *pousser* ou *par-dessus*, en affichage PC redimensionnable ou Mobile (4 tailles + cadre smartphone optionnel), maintien éveillé et mise en avant des notifications/badges.
- **Page d'accueil « Bento Flow »** : tableau de bord Material Design 3 modulaire avec météo en direct (Open-Meteo + prévisions 4 jours), accès rapides personnalisables, horloge & rappel, tâches rapides, statistiques Bouclier & Téléchargements, et panneau de personnalisation des widgets. Nouveau logo TitanFox.
- **Extensions Chrome** (`titanfox://extensions`, bouton Extensions) : installation en un clic depuis le Chrome Web Store, `.crx`/`.zip` ou dossier décompressé ; panneau rapide, épinglage dans la barre d'outils et popups natifs.
- **Gestionnaire de téléchargements** (`titanfox://downloads`, `Ctrl+J`) : téléchargements HTTP multi-segments avec reprise, file d'attente, liens `magnet:` et fichiers `.torrent`.
- **Navigation privée (`Ctrl+Maj+N`)**, **recherche dans la page (`Ctrl+F`)**, **plein écran (`F11`)**, **zoom par site**, **contrôle du son par onglet**, **autorisations des sites**, **impression (`Ctrl+P`) & lecteur PDF**, **renommage & glisser-déposer des favoris**, **clic molette / `Ctrl+clic` en nouvel onglet**, **largeur de barre d'adresse réglable** et **définition comme navigateur par défaut sous Windows**.

### Améliorations & Correctifs
- Démarrage à froid YouTube / SPA fiabilisé (prévention du blocage Service Worker WebView2 et reprise automatique en cas de squelette incomplet).
- Superposition DWM / WebView2 corrigée : info-bulles, menus flottants et panneau latéral en mode par-dessus restent toujours visibles au premier plan avec découpes nettes.
- Connexion Google / OAuth (`window.opener`), exports `blob:` / `data:`, redimensionnement DPI WebView2 et ouverture d'une nouvelle fenêtre en relançant l'icône de la barre des tâches.
- Mise à jour des dépendances Rust de sécurité et de performance (`jiff 1.1`, `base64 0.23`, `windows-sys 0.101`, `rustls 0.23.49`, `aws-lc-rs 1.20`, `tokio 1.54.2`, `mio 1.2.6`, `moxcms 0.8.2`).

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
