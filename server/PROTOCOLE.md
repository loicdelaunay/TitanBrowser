# Protocole de synchronisation TitanFox (version 1)

Ce document décrit ce qu'échangent le navigateur TitanFox et le serveur de
synchronisation `titanfox-sync`. Le serveur ne voit jamais le contenu
synchronisé : tout est chiffré de bout en bout dans le navigateur. Il stocke
des enregistrements opaques, rangés par collection, et prévient les appareils
connectés quand quelque chose change.

## 1. Chiffrement (côté navigateur)

Notations : `HKDF(clé, info)` = HKDF-SHA256 sans sel, 32 octets ;
`scelle(clé, données, aad)` = AES-256-GCM, résultat `nonce (12 o) ‖ chiffré ‖
étiquette (16 o)` ; tous les octets voyagent en Base64 standard dans le JSON.

### Identifiant et mot de passe

- **Identifiant** : adresse e-mail ou nom, 3 à 254 caractères, comparé sans
  tenir compte de la casse (le serveur le normalise : espaces de début et de
  fin retirés, minuscules). Il ne sert pas au chiffrement.
- **Dérivation** : `cléMdp = PBKDF2-HMAC-SHA256(mot de passe UTF-8, sel, itérations, 32 o)`.
  Le sel (16 octets aléatoires) et le nombre d'itérations (600 000 par défaut,
  100 000 au minimum) sont choisis à la création du compte et conservés par le
  serveur, qui les rend avant chaque connexion (`prelogin`).
- `cléAuth = HKDF(cléMdp, "titanfox-sync auth")` : seule cette clé est envoyée
  au serveur. Le serveur n'en garde qu'une empreinte (HMAC-SHA256 avec un sel
  propre au compte).
- `cléEnveloppe = HKDF(cléMdp, "titanfox-sync wrap")` : ne quitte jamais l'appareil.

### Clé maîtresse

- `cléMaîtresse` : 32 octets aléatoires tirés à la création du compte. Elle ne
  change jamais (sauf réinitialisation par l'administrateur).
- `cléEmballée = scelle(cléEnveloppe, cléMaîtresse, "titanfox-sync master key")`,
  conservée par le serveur et rendue à la connexion. Changer de mot de passe
  revient à la réemballer : rien n'est rechiffré.

### Clé de secours

- 20 octets aléatoires, affichés une seule fois à la création du compte en
  Base32 Crockford, par groupes de 4 (`7K2M-Q9XD-…`).
- `cléAuthSecours = HKDF(secours, "titanfox-sync recovery auth")` (empreinte
  conservée par le serveur) et
  `cléEmballéeSecours = scelle(HKDF(secours, "titanfox-sync recovery wrap"), cléMaîtresse, "titanfox-sync master key")`.
- Elle permet de choisir un nouveau mot de passe sans rien perdre (§ 3.5).

### Enregistrements

- `cléEnreg = HKDF(cléMaîtresse, "titanfox-sync records")`,
  `cléIds = HKDF(cléMaîtresse, "titanfox-sync ids")`.
- Contenu : `scelle(cléEnreg, JSON UTF-8, "<collection>/<id>")`. L'AAD lie le
  contenu à sa place : le serveur ne peut pas échanger deux enregistrements.
- Identifiant d'un élément repéré par une clé naturelle (adresse, hôte…) :
  les 32 premiers caractères hexadécimaux de
  `HMAC-SHA256(cléIds, "<collection>\n<clé naturelle>")` : le serveur ne voit
  pas les adresses visitées.

## 2. Règles générales de l'API

- Préfixe : `/api/v1`. Corps et réponses en JSON (noms en camelCase).
- Authentification : en-tête `Authorization: Bearer <jeton>`. Le jeton est
  rendu à la création du compte ou à la connexion ; le serveur n'en garde que
  l'empreinte SHA-256. Durée de vie : `tokenDays` de la configuration,
  prolongée à chaque usage.
- Erreurs : code HTTP et `{ "error": "<code>", "message": "<texte français>" }`.
  Codes : `invalid_request`, `unauthorized`, `forbidden`, `not_found`,
  `registration_closed`, `invite_required`, `invite_invalid`, `login_taken`,
  `account_disabled`, `too_many_devices`, `conflict`, `quota_exceeded`,
  `too_large`, `resync_required`, `rate_limited`.
- Dates : millisecondes depuis le 1ᵉʳ janvier 1970 (UTC).
- Limites de débit par adresse IP sur la connexion, l'inscription et la
  récupération (`rate_limited`, HTTP 429).

## 3. Comptes et appareils

### 3.1 `GET /api/v1/info`

```json
{ "name": "Serveur de la maison", "version": "0.4.3", "protocol": 1, "registration": "invite", "optimize": true }
```

`registration` : `open` (création libre), `invite` (code d'invitation exigé)
ou `closed` (aucune création depuis le navigateur).

### 3.2 `POST /api/v1/prelogin`

`{ "login": "moi@exemple.fr" }` → `{ "kdf": { "algorithm": "pbkdf2-sha256", "iterations": 600000, "salt": "…" } }`.
Pour un identifiant inconnu, le serveur rend un sel stable mais factice : on
ne peut pas savoir ainsi si un compte existe.

### 3.3 `POST /api/v1/accounts` : créer un compte

```json
{
  "login": "moi@exemple.fr",
  "invite": "K7Q2M-9XD4P",
  "kdf": { "algorithm": "pbkdf2-sha256", "iterations": 600000, "salt": "…" },
  "authKey": "…",
  "wrappedKey": "…",
  "recovery": { "authKey": "…", "wrappedKey": "…" },
  "device": { "name": "PC du bureau", "platform": "windows" }
}
```

→ `201 { "accountId": "…", "deviceId": "…", "token": "…" }`.
Erreurs : `registration_closed`, `invite_required`, `invite_invalid`, `login_taken`.

### 3.4 `POST /api/v1/sessions` : se connecter

```json
{ "login": "…", "authKey": "…", "device": { "name": "Portable", "platform": "windows" }, "deviceId": "…" }
```

`deviceId` (facultatif) reprend un appareil déjà connu du compte. →
`{ "accountId", "deviceId", "token", "wrappedKey" }`. Le navigateur déchiffre
alors la clé maîtresse et la garde (protégée par Windows, DPAPI).

`DELETE /api/v1/sessions/current` : se déconnecter ; le jeton et l'appareil
sont supprimés.

### 3.5 Mot de passe oublié : clé de secours

1. `POST /api/v1/recovery/start` `{ "login", "recoveryAuthKey" }` →
   `{ "recoveryWrappedKey", "recoveryToken" }` (jeton valable 10 minutes).
2. Le navigateur déchiffre la clé maîtresse avec la clé de secours, puis
   `POST /api/v1/recovery/finish`
   `{ "recoveryToken", "kdf", "authKey", "wrappedKey", "recovery"?, "device" }` →
   `{ "accountId", "deviceId", "token" }`. Les autres appareils sont
   déconnectés. `recovery` (facultatif) remplace la clé de secours.

### 3.6 Réinitialisation par l'administrateur

L'administrateur génère un code de réinitialisation (valable 24 h).
`POST /api/v1/reset`
`{ "login", "resetCode", "kdf", "authKey", "wrappedKey", "recovery", "device" }` :
le compte reçoit une nouvelle clé maîtresse, **toutes ses données sur le
serveur sont effacées** et ses appareils déconnectés ; ils renverront leurs
données locales en se reconnectant. → `{ "accountId", "deviceId", "token" }`.

### 3.7 Compte connecté

- `GET /api/v1/account` → `{ "accountId", "login", "created", "usage": { "bytes", "records", "quotaBytes" }, "collections": [{ "name", "records", "bytes" }] }`.
- `PUT /api/v1/account/password` `{ "currentAuthKey", "kdf", "authKey", "wrappedKey" }` → 204.
- `PUT /api/v1/account/recovery` `{ "currentAuthKey", "recovery": { "authKey", "wrappedKey" } }` → 204.
- `DELETE /api/v1/account` `{ "authKey" }` → 204 : compte, appareils et données supprimés.

### 3.8 Appareils

- `GET /api/v1/devices` → `[{ "id", "name", "platform", "created", "lastSeen", "current" }]`.
- `PATCH /api/v1/devices/{id}` `{ "name" }` → 204.
- `DELETE /api/v1/devices/{id}` → 204 : l'appareil est déconnecté.

## 4. Enregistrements

Un enregistrement : `collection` (`[a-z0-9_-]{1,32}`), `id`
(`[A-Za-z0-9_-]{1,64}`), `revision`, `modified`, `deleted`, `payload` (chiffré,
Base64, `null` s'il est supprimé) et `device` (appareil qui l'a écrit). Chaque
écriture prend la révision suivante du compte : la révision est l'horloge de
la synchronisation.

- `GET /api/v1/records?since=<révision>&limit=<n>&collection=<nom>…` →
  `{ "records": [...], "revision": <n>, "more": <bool> }`, dans l'ordre des
  révisions. `revision` : où reprendre la prochaine fois. Les suppressions
  (`deleted: true`) sont gardées `tombstoneDays` jours ; au-delà, un `since`
  trop ancien reçoit `410 resync_required` et le navigateur repart de zéro.
- `GET /api/v1/records/{collection}/{id}` → un enregistrement (404 s'il n'existe pas).
- `POST /api/v1/records` :

  ```json
  { "records": [ { "collection": "history", "id": "…", "payload": "…", "ifRevision": 41 } ] }
  ```

  `payload: null` supprime. `ifRevision` (facultatif) : n'écrire que si
  l'enregistrement est encore à cette révision (`0` : s'il n'existe pas) ;
  sinon `status: "conflict"`. → `{ "revision": <n>, "results": [{ "collection", "id", "revision", "status": "ok" | "conflict" }] }`.
  Erreurs : `quota_exceeded`, `too_large` (taille d'un enregistrement ou du lot).
- `DELETE /api/v1/collections/{collection}` → `{ "revision" }` : supprime toute
  la collection (les autres appareils l'apprennent).

## 5. Temps réel : `GET /api/v1/live` (WebSocket)

Ouvert avec le même en-tête `Authorization`. Le serveur envoie des messages
texte JSON :

- `{ "type": "hello", "revision": <n> }` à la connexion ;
- `{ "type": "changed", "revision": <n>, "device": "<appareil auteur>" }`
  après chaque écriture du compte ;
- `{ "type": "signedOut" }` quand l'appareil est déconnecté (puis fermeture).

Le navigateur relit alors `GET /api/v1/records?since=…`. Des pings WebSocket
gardent la connexion ouverte ; à la moindre coupure, le navigateur se
reconnecte et rattrape tout depuis sa dernière révision.

## 6. Collections utilisées par le navigateur

Le contenu ci-dessous est le JSON chiffré ; le serveur ne le connaît pas.

| Collection | Identifiant | Contenu |
|---|---|---|
| `tabs` | id de l'appareil | Onglets ouverts de l'appareil : `{ "device", "platform", "updated", "tabs": [{ "url", "title", "group", "active" }], "groups": [{ "title", "color", "collapsed" }] }` |
| `mirror` | `main` | Onglets partagés du mode miroir : `{ "updated", "device", "tabs": [{ "key", "url", "title", "group" }], "groups": [...] }`, écrit avec `ifRevision` |
| `commands` | aléatoire | Action à distance : `{ "target", "action": "open" \| "close", "url", "from", "created" }`, supprimée par l'appareil visé |
| `history` | HMAC de l'adresse | `{ "url", "title", "visits", "lastVisit" }` |
| `bookmarks` | HMAC de l'adresse | `{ "url", "title", "folder", "position", "created" }` |
| `settings` | `settings` | Réglages partagés (hors réglages propres à l'appareil) |
| `site-zoom` | HMAC de l'hôte | `{ "host", "zoom" }` |
| `site-permissions` | HMAC de « origine type » | `{ "origin", "kind", "allow", "updated" }` |
| `apps` | HMAC de l'adresse de départ | `{ "name", "startUrl", "icon", "themeColor", "gpu" }` |
| `snapshots` | `<appareil>-<date>` | Instantané automatique : `{ "deviceId", "device", "created", "tabs", "groups" }` |
| `sessions` | aléatoire | Session nommée : `{ "name", "created", "updated", "tabs", "groups" }` |
| `extensions` | HMAC de l'identifiant | Extension du Chrome Web Store (ordinateur) : `{ "id", "name", "enabled", "settings" }` ; `settings` : ses réglages synchronisés (`chrome.storage.sync`), absent s'ils ne sont pas connus ou pas synchronisés. Supprimée : désinstallée sur les autres ordinateurs. Les appareils sans extensions (Android) l'ignorent. |
| `passwords` | HMAC de « origine, saut de ligne, identifiant » | Mot de passe du gestionnaire de TitanFox (ordinateur) : `{ "origin", "username", "password", "note", "created", "modified" }`, dates en ms. **Désactivée par défaut** : rien n'est envoyé ni repris tant que l'utilisateur ne l'active pas sur l'appareil. À la lecture, la version au `modified` le plus récent l'emporte ; si c'est celle d'ici, elle est renvoyée. Une suppression cède à une modification locale plus récente que sa date (`modified` de l'enregistrement supprimé). Un coffre recréé vide relit tout et ne supprime rien. Les appareils sans coffre (Android) l'ignorent. |

En cas d'écritures concurrentes, la dernière révision l'emporte, sauf pour
`mirror`, que le navigateur fusionne puis réécrit avec `ifRevision`.

## 7. Optimisation réseau

`POST /api/v1/optimize` (appareil connecté). Disponible si `optimize` vaut
`true` dans `/api/v1/info` ; absent sur les serveurs antérieurs à la 0.5.24.

```json
{ "url": "https://exemple.fr/photo.jpg", "kind": "image", "userAgent": "…", "acceptLanguage": "fr",
  "referer": "https://exemple.fr/", "origin": null, "quality": 50, "maxWidth": 0 }
```

- `kind` : `image`, `document`, `style` ou `script`. TitanFox ne demande que les
  deux premiers : les sites compressent déjà bien les autres.
- `quality` : 10 à 90 ; `maxWidth` : largeur au-delà de laquelle une image est
  réduite (0 : dimensions gardées).

Réponses :

- `200`, type `application/vnd.titanfox.optimized` : un octet (`1` si toute la
  suite est en Brotli, sinon `0`), la taille de l'en-tête sur quatre octets
  (gros-boutiste), l'en-tête JSON, puis le contenu décompressé.
  En-tête : `{ "status": 200, "headers": [["Content-Type", "image/webp"], …], "originalSize": 81234, "location": null }`.
  Pour une page redirigée, `status` vaut 301 à 308 et `location` l'adresse à suivre.
- `204` et `X-TitanFox-Direct: <raison>` : à charger en direct (connexion
  requise, site injoignable, ressource trop grosse…).
- `403 optimize_disabled`, `429 quota_exceeded` : optimisation à suspendre.

Le serveur n'envoie jamais de cookie, et refuse les adresses qui ne sont pas
publiques. Une page qui pose un cookie se charge en direct (`cookie`) : son
formulaire de connexion en a souvent besoin. Même chose pour une
image à ne pas garder (`no-store`, `no-cache`, `private`), comme un captcha ;
pour les autres, `Set-Cookie` est simplement retiré.
