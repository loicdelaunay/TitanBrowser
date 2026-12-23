# Addon YouTube

- **Télécharger** (**Alt+T**, ou la flèche dans les commandes du lecteur ; sur ordinateur) :
  - **MP4** dans toutes les qualités de la vidéo, telle quelle ou compressée : H.264 ou H.265, légère, moyenne ou forte, ou à une taille précise (10, 25, 50, 100 Mo…), avec le débit du son au choix ;
  - **MP3** de 64 à 320 kbit/s ou variable, avec titre, chaîne et miniature ; mono pour la voix.
- **Shorts** masqués partout ; un lien vers un Short s'ouvre dans le lecteur habituel.
- **SponsorBlock** : les séquences sponsorisées sont passées, « Revoir » y ramène. Autopromotion, intros, écrans de fin… au choix.
- **Lecteur** : qualité et vitesse au démarrage, lecture qui ne s'interrompt plus toute seule.
- **Mode concentration** (**Alt+J**) : sans suggestions, commentaires ni accueil.

Les séquences viennent de [SponsorBlock](https://sponsor.ajay.app). Le service ne
reçoit que quatre caractères de l'empreinte de la vidéo : il renvoie toutes celles
qui y correspondent, et l'addon garde la bonne.

Pour YouTube Music, voir l'addon [YouTube Music](../youtube-music/README.md).

## Téléchargement : ce qu'il faut savoir

- La première fois, TitanFox installe [yt-dlp](https://github.com/yt-dlp/yt-dlp), [ffmpeg](https://ffmpeg.org) et [deno](https://deno.com) (environ 100 Mo), dont il vérifie l'empreinte. yt-dlp se met ensuite à jour seul.
- Les vidéos arrivent dans les téléchargements de TitanFox : pause, reprise, dossier habituel.
- Quand YouTube exige une connexion (vidéo privée, réservée aux membres ou à un âge, « prouvez que vous n'êtes pas un robot »), la fenêtre propose **Utiliser ma session YouTube**, et TitanFox vous demande confirmation. Le téléchargement se fait alors au nom de votre compte : YouTube peut limiter ou suspendre un compte qui télécharge beaucoup.
- Votre session n'est jamais utilisée sans cet accord. Elle reste sur l'ordinateur : TitanFox la confie à yt-dlp dans un fichier que vous seul pouvez lire, effacé aussitôt. Ni la page ni l'addon ne la voient.
- *Toujours utiliser ma session YouTube* évite la question. Désactivé par défaut, il s'active dans la question elle-même ou dans *Réglages › Addons*, et se retire quand vous voulez.
- Si YouTube refuse encore, TitanFox n'insiste pas : attendez un peu avant de réessayer.
- Un MP3 à 320 kbit/s ne sonne pas mieux que l'original (130 à 160 kbit/s) ; 192 suffit.
- Ne téléchargez que ce que vous avez le droit de garder : vos vidéos, celles sous licence libre, ou avec l'accord de l'auteur. Les conditions de YouTube interdisent le reste.
