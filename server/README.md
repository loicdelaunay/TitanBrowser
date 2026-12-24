# TitanFox Sync : serveur de synchronisation auto-hébergé

Un seul exécutable, un fichier de configuration JSON et une base SQLite : de
quoi synchroniser TitanFox entre vos appareils sans dépendre de personne.

- **Onglets** : voir et ouvrir les onglets de vos autres appareils, ou garder
  partout les mêmes onglets (mode miroir), en temps réel.
- **Sauvegardes d'onglets** : instantanés automatiques et sessions nommées,
  restaurables sur n'importe quel appareil.
- **Historique, favoris, réglages, zoom et autorisations des sites,
  applications installées.**
- **Chiffrement de bout en bout** : tout est chiffré dans le navigateur ; le
  serveur et son administrateur ne voient ni les adresses ni les titres.

Le navigateur choisit dans *Réglages › Synchronisation* ce qu'il synchronise
et peut y créer son compte. Le protocole est décrit dans
[PROTOCOLE.md](PROTOCOLE.md).

## Installation

Téléchargez l'exécutable de votre système dans la
[dernière version de TitanFox](https://github.com/loicdelaunay/TitanBrowser/releases/latest) :
`titanfox-sync-windows-x64.exe` ou `titanfox-sync-linux-x64`. Rien d'autre à
installer.

```bash
./titanfox-sync-linux-x64
```

Au premier lancement, il crée à côté de lui `titanfox-sync.json` et
`titanfox-sync.db`, puis affiche un **code d'invitation** pour créer votre
premier compte depuis TitanFox. Il écoute par défaut sur le port 8787.

Pour l'administration web, définissez un mot de passe puis ouvrez `/admin` :

```bash
./titanfox-sync-linux-x64 admin password
```

### Service Linux (systemd)

```ini
# /etc/systemd/system/titanfox-sync.service
[Unit]
Description=TitanFox Sync
After=network-online.target

[Service]
ExecStart=/opt/titanfox-sync/titanfox-sync-linux-x64
WorkingDirectory=/opt/titanfox-sync
User=titanfox
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Sous Windows, l'exécutable se lance tel quel, ou comme service avec
`sc.exe create` ou NSSM.

## Configuration (`titanfox-sync.json`)

Les commentaires `//` sont permis. Les chemins relatifs partent du dossier du
fichier.

```jsonc
{
  "name": "Serveur TitanFox",          // nom affiché dans le navigateur
  "urls": ["http://0.0.0.0:8787"],     // adresses d'écoute
  "certificate": {                     // HTTPS sans proxy (facultatif)
    "path": "",                        // .pfx/.p12, ou certificat .pem
    "keyPath": "",                     // clé privée .pem
    "password": ""                     // mot de passe du .pfx
  },
  "proxy": {
    "enabled": false,                  // derrière Caddy, Nginx, Traefik…
    "trusted": ["127.0.0.1", "::1"]    // adresses du proxy
  },
  "database": "titanfox-sync.db",
  "registration": "invite",            // open, invite ou closed
  "admin": { "enabled": true, "passwordHash": "" },
  "limits": {
    "quotaMegabytes": 200,             // espace par compte (0 : illimité)
    "maxRecordKilobytes": 1024,
    "maxDevices": 20,                  // appareils par compte
    "tombstoneDays": 90,               // conservation des suppressions
    "maxAccounts": 0,                  // 0 : illimité
    "authRequestsPerMinute": 20        // connexions par minute et par IP
  },
  "optimize": {                        // optimisation réseau (voir plus bas)
    "mode": "auto",                    // auto (sauf si l'inscription est « open »), on ou off
    "maxResourceMegabytes": 20,        // au-delà, le navigateur charge en direct
    "dailyMegabytes": 5000,            // volume par compte et par jour (0 : illimité)
    "allowPrivateAddresses": false     // laisser à false : protège votre réseau local
  },
  "tokenDays": 180,                    // un appareil inutilisé est déconnecté après ce délai
  "logLevel": "Information"
}
```

### Optimisation réseau

Avec « Activer l'optimisation réseau », le navigateur demande les images et les
pages à ce serveur, qui les télécharge, réduit les images (WebP) et compresse le
reste. Utile quand l'appareil a une mauvaise connexion et le serveur une bonne.

- Aucun cookie ne passe par le serveur : ce qui demande un compte se charge en
  direct. Rien n'est gardé ni journalisé, mais le serveur voit les adresses et
  le contenu de ce qu'il réduit, contrairement aux données synchronisées.
- Les sites voient l'adresse IP du serveur. En « auto », la fonction est donc
  coupée si n'importe qui peut créer un compte.
- Les adresses du réseau local sont refusées.
- Sans HTTPS devant le serveur, ces échanges circulent en clair.

### Création de compte

- `open` : n'importe qui atteignant le serveur peut créer un compte depuis TitanFox.
- `invite` (par défaut) : un code d'invitation est demandé. Créez-en depuis
  `/admin` ou avec `titanfox-sync invites create --uses 5 --days 30`.
- `closed` : aucune création depuis le navigateur.

### HTTPS

Indispensable dès que le serveur sort du réseau local. Deux possibilités :

1. **Derrière un proxy** (recommandé, certificats Let's Encrypt automatiques
   avec Caddy) : laissez le serveur en HTTP sur `127.0.0.1:8787` et activez
   `proxy.enabled`. Exemple de `Caddyfile` :

   ```
   sync.exemple.fr {
       reverse_proxy 127.0.0.1:8787
   }
   ```

   Le proxy doit laisser passer les WebSocket (`/api/v1/live`) ; c'est le cas
   de Caddy et de Traefik par défaut. Avec Nginx, ajoutez
   `proxy_http_version 1.1;`, `proxy_set_header Upgrade $http_upgrade;` et
   `proxy_set_header Connection "upgrade";`.

2. **Certificat direct** : `"urls": ["https://0.0.0.0:8443"]` et le chemin du
   certificat dans `certificate`.

## Administration

Page web `/admin` (protégée par le mot de passe d'administration) ou commandes :

```text
titanfox-sync users list
titanfox-sync users disable <identifiant>     désactive (appareils déconnectés)
titanfox-sync users enable <identifiant>
titanfox-sync users delete <identifiant>      supprime le compte et ses données
titanfox-sync users reset <identifiant>       code de réinitialisation (24 h)
titanfox-sync invites list | create [--uses N] [--days J] [--note texte] | delete <code>
titanfox-sync admin password
titanfox-sync init | version | help
```

Toutes acceptent `--config chemin` (ou la variable `TITANFOX_SYNC_CONFIG`).

### Mot de passe oublié

Les données étant chiffrées par le navigateur, l'administrateur ne peut pas
les lire ni changer un mot de passe à la place de quelqu'un.

1. **Clé de secours** (affichée à la création du compte) : dans TitanFox,
   *Mot de passe oublié* permet d'en choisir un nouveau sans rien perdre.
2. **En dernier recours**, `users reset` (ou le bouton *Réinitialiser*) donne un
   code valable 24 h. Avec ce code, le navigateur repart d'une nouvelle clé :
   les données du serveur sont effacées, puis renvoyées par les appareils qui
   en ont une copie.

## Sauvegarde

Arrêtez le serveur et copiez `titanfox-sync.db` (avec `-wal` et `-shm` s'ils
existent), ou à chaud : `sqlite3 titanfox-sync.db ".backup sauvegarde.db"`.

## Compiler

Avec le SDK .NET 10 :

```bash
dotnet test server/TitanFoxSync.slnx
dotnet publish server/src/TitanFoxSync -c Release -r linux-x64 -o publication
dotnet publish server/src/TitanFoxSync -c Release -r win-x64 -o publication
```

Chaque publication de TitanFox joint les deux exécutables à sa Release, avec
le même numéro de version.
