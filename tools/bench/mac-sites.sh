#!/usr/bin/env bash
# Essai sous un vrai macOS de ce que WebKit ne donne pas aux applications et
# que TitanFox fournit : certificat accepté malgré l'avertissement,
# notifications, position. Puis partage d'écran et passkeys, pour information.
# Utilisation : mac-sites.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
mkdir -p "$out"
profile="$(mktemp -d)"; site="$(mktemp -d)"
port=8138
echo "{\"mcp_enabled\": true, \"mcp_port\": $port, \"mcp_notice\": false, \"check_updates\": false, \"addons_auto_update\": false, \"background_prompt_done\": true, \"edge_prompt_done\": true, \"restore_session\": false}" > "$profile/settings.json"
failures=0
# Le résultat d'abord : une commande dans le texte remplacerait « $? ».
check() { if [ "$1" = 0 ]; then echo "ok     $2"; else echo "ÉCHEC  $2"; failures=$((failures + 1)); fi; }
wait_for() { local end=$((SECONDS + $1)); shift; until "$@"; do [ $SECONDS -ge $end ] && return 1; sleep 0.5; done; }
call() {
  curl -s -m 15 "http://127.0.0.1:$port/mcp" -H "Authorization: Bearer $(cat "$profile/mcp-token")" -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["result"]["content"][0]["text"])' 2> /dev/null
}
js() { call eval_js "{\"script\": \"$1\"}" | tr -d '"'; }
titled() { [ "$(js 'document.title')" = "$1" ]; }
said() { case "$(js 'window.etat')" in $1) return 0 ;; esac; return 1; }
shot() { screencapture -x "$out/$1.png"; }

echo "<!doctype html><meta charset=utf-8><title>Sites</title><script>etat = 'rien'</script><button id=b style='position:fixed;inset:0;width:100%;height:100%'>Essai</button>" > "$site/index.html"
echo "<!doctype html><title>Coffre</title>ouvert" > "$site/coffre.html"
cat > "$site/serveur.py" <<'PYTHON'
import http.server, ssl, sys, threading
import os
os.chdir(sys.argv[1])
def serve(port, cert=None):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), http.server.SimpleHTTPRequestHandler)
    if cert:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert)
        server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever).start()
serve(8125)
serve(8126, "un.pem")
serve(8127, "deux.pem")
PYTHON
for name in un deux; do
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=127.0.0.1" -keyout "$site/$name.key" -out "$site/$name.crt" 2> /dev/null
  cat "$site/$name.key" "$site/$name.crt" > "$site/$name.pem"
done
python3 -u "$site/serveur.py" "$site" > "$out/serveur.log" 2>&1 &
server=$!

open -n -a "$app" --stdout "$out/sites.log" --stderr "$out/sites.log" --env "TITANFOX_PROFILE_DIR=$profile" --args "http://127.0.0.1:8125/"
wait_for 60 titled Sites; check $? "la page est ouverte"

# Certificat non reconnu : avertissement, puis accord pour ce serveur seulement.
call navigate '{"url": "https://127.0.0.1:8126/coffre.html"}' > /dev/null
wait_for 20 titled "Connexion non sûre"; check $? "un certificat non reconnu affiche l'avertissement"
sleep 1; shot certificat
js "document.querySelector('a.risk').click(); 1" > /dev/null
wait_for 20 titled Coffre; check $? "« Continuer quand même » ouvre le site"
sleep 1; shot certificat-accepte
call navigate '{"url": "http://127.0.0.1:8125/"}' > /dev/null; wait_for 20 titled Sites
call navigate '{"url": "https://127.0.0.1:8126/coffre.html"}' > /dev/null
wait_for 20 titled Coffre; check $? "l'accord est retenu"
call navigate '{"url": "https://127.0.0.1:8127/coffre.html"}' > /dev/null
wait_for 20 titled "Connexion non sûre"; check $? "un autre certificat demande un autre accord"
grep -q "127.0.0.1:8126" "$profile/certificats.json"; check $? "l'accord est écrit pour 30 jours"

# Notifications : la page a l'API, et la décision du site lui arrive.
call navigate '{"url": "http://127.0.0.1:8125/"}' > /dev/null; wait_for 20 titled Sites
[ "$(js 'typeof Notification + Notification.permission')" = functiondefault ]; check $? "les pages ont l'API Notification"
js "Notification.requestPermission().then((r) => { etat = 'réponse ' + r }); 1" > /dev/null
sleep 2; shot notification-question
sqlite3 "$profile/titanfox.db" ".timeout 5000" "INSERT OR REPLACE INTO site_permissions (origin, kind, allow, updated) VALUES ('http://127.0.0.1:8125', 'notifications', 1, 1), ('http://127.0.0.1:8125', 'geolocation', 1, 1), ('http://127.0.0.1:8125', 'display_capture', 1, 1)"
granted() { [ "$(js 'Notification.permission')" = granted ]; }
wait_for 60 granted; check $? "le site autorisé le sait"
js "n = new Notification('Bonjour', { body: 'Un message du site', tag: 'essai' }); n.onshow = () => { etat = 'affichée' }; n.onerror = () => { etat = 'refusée' }; 1" > /dev/null
wait_for 12 said "affichée"; echo "page : notification → $(js 'window.etat')"
shot notification

# Position : la page reçoit une réponse (les Mac de GitHub n'en ont pas toujours une).
js "etat = 'rien'; navigator.geolocation.getCurrentPosition((p) => { etat = 'position ' + Math.round(p.coords.latitude) }, (e) => { etat = 'erreur ' + e.code }); 1" > /dev/null
wait_for 20 said "[pe]*"; echo "page : position → $(js 'window.etat')"
shot position

# Partage d'écran et passkeys : ce que WebKit accepte.
js "etat = 'rien'; b.onclick = () => navigator.mediaDevices.getDisplayMedia({ video: true }).then((s) => { etat = 'partage ' + s.getVideoTracks()[0].label }, (e) => { etat = 'erreur ' + e.name + ' ' + e.message }); 1" > /dev/null
osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: 300, y: 400 };
  for (const [kind, wait] of [[5, 0.4], [1, 0.1], [2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 0)); delay(wait); }" > /dev/null
sleep 4; shot partage
echo "page : partage d'écran → $(js 'window.etat')"
call navigate '{"url": "http://localhost:8125/"}' > /dev/null; sleep 2
js "etat = 'rien'; b.onclick = () => navigator.credentials.create({ publicKey: { challenge: new Uint8Array(16), rp: { name: 'Essai' }, user: { id: new Uint8Array(8), name: 'a', displayName: 'a' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }] } }).then(() => { etat = 'passkey créée' }, (e) => { etat = 'erreur ' + e.name + ' ' + e.message }); 1" > /dev/null
osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: 300, y: 400 };
  for (const [kind, wait] of [[1, 0.1], [2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 0)); delay(wait); }" > /dev/null
sleep 4; shot passkey
echo "page : passkeys → $(js 'typeof PublicKeyCredential'), $(js 'window.etat')"

pkill -x titanfox; sleep 1
tail -15 "$out/sites.log"
kill "$server"
rm -rf "$profile" "$site"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
