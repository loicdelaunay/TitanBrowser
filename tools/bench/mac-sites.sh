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
# Clic de la souris à un endroit de l'écran.
click() {
  osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: $1, y: $2 };
    for (const [kind, wait] of [[5, 0.4], [1, 0.1], [2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 0)); delay(wait); }" > /dev/null
}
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
cat > "$site/video.html" <<'HTML'
<!doctype html><title>Video</title><video id=v src=essai.mp4 muted loop playsinline style="width:640px;height:360px"></video><script>v.play()</script>
HTML
# Dix secondes de couleur unie, par les outils d'Apple.
cat > "$site/video.swift" <<'SWIFT'
import AVFoundation
let out = URL(fileURLWithPath: CommandLine.arguments[1])
let writer = try! AVAssetWriter(outputURL: out, fileType: .mp4)
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 640, AVVideoHeightKey: 360])
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: nil)
writer.add(input); writer.startWriting(); writer.startSession(atSourceTime: .zero)
for index in 0..<100 {
    var buffer: CVPixelBuffer?
    CVPixelBufferCreate(nil, 640, 360, kCVPixelFormatType_32BGRA, nil, &buffer)
    CVPixelBufferLockBaseAddress(buffer!, [])
    memset(CVPixelBufferGetBaseAddress(buffer!)!, Int32(60 + index), CVPixelBufferGetDataSize(buffer!))
    CVPixelBufferUnlockBaseAddress(buffer!, [])
    while !input.isReadyForMoreMediaData { usleep(1000) }
    adaptor.append(buffer!, withPresentationTime: CMTime(value: CMTimeValue(index), timescale: 10))
}
input.markAsFinished()
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
done.wait()
SWIFT
swift "$site/video.swift" "$site/essai.mp4" 2>&1 | head -5
cat > "$site/serveur.py" <<'PYTHON'
import http.server, os, socketserver, ssl, sys, threading
os.chdir(sys.argv[1])
socketserver.TCPServer.allow_reuse_address = True
def serve(port, cert=None):
    # Pas `HTTPServer` : il cherche le nom de la machine sur le réseau, et macOS
    # affiche alors une question par-dessus tout.
    server = socketserver.ThreadingTCPServer(("127.0.0.1", port), http.server.SimpleHTTPRequestHandler)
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

wait_for 30 curl -s -o /dev/null http://127.0.0.1:8125/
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

# Application témoin : ces Mac montrent-ils la question des notifications ?
witness="$site/Temoin.app/Contents"; mkdir -p "$witness/MacOS"
cat > "$site/temoin.swift" <<'SWIFT'
import AppKit
import UserNotifications
UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { granted, error in
    try? "répond : \(granted) \(error?.localizedDescription ?? "")".write(toFile: "/tmp/titanfox-temoin.txt", atomically: true, encoding: .utf8)
    exit(0)
}
NSApplication.shared.setActivationPolicy(.regular)
DispatchQueue.main.asyncAfter(deadline: .now() + 9) { exit(1) }
NSApplication.shared.run()
SWIFT
swiftc "$site/temoin.swift" -o "$witness/MacOS/temoin"
plutil -create xml1 "$witness/Info.plist"
for pair in CFBundleIdentifier:io.github.loicdelaunay.temoin CFBundleExecutable:temoin CFBundlePackageType:APPL CFBundleName:Temoin; do plutil -insert "${pair%%:*}" -string "${pair#*:}" "$witness/Info.plist"; done
codesign --force --sign - "$site/Temoin.app"; rm -f /tmp/titanfox-temoin.txt
open -n "$site/Temoin.app"; sleep 5; shot temoin; sleep 6
echo "page : application témoin → $(cat /tmp/titanfox-temoin.txt 2> /dev/null || echo 'sans réponse de macOS')"
osascript -l JavaScript -e "ObjC.import('AppKit'); \$.NSRunningApplication.runningApplicationsWithBundleIdentifier('io.github.loicdelaunay.titanfox').objectAtIndex(0).activateWithOptions(3)" > /dev/null; sleep 1

# Notifications : la page a l'API, et la décision du site lui arrive.
call navigate '{"url": "http://127.0.0.1:8125/"}' > /dev/null; wait_for 20 titled Sites
[ "$(js 'typeof Notification + Notification.permission')" = functiondefault ]; check $? "les pages ont l'API Notification"
js "Notification.requestPermission().then((r) => { etat = 'réponse ' + r }); 1" > /dev/null
sleep 2; shot notification-question
sqlite3 "$profile/titanfox.db" ".timeout 5000" "INSERT OR REPLACE INTO site_permissions (origin, kind, allow, updated) VALUES ('http://127.0.0.1:8125', 'notifications', 1, 1), ('http://127.0.0.1:8125', 'geolocation', 1, 1), ('http://127.0.0.1:8125', 'display_capture', 1, 1)"
granted() { [ "$(js 'Notification.permission')" = granted ]; }
wait_for 60 granted; check $? "le site autorisé le sait"
js "n = new Notification('Bonjour', { body: 'Un message du site', tag: 'essai' }); n.onshow = () => { etat = 'affichée' }; n.onerror = () => { etat = 'refusée' }; 1" > /dev/null
sleep 3
# Centre de notifications ouvert (clic sur l'heure) : la question de macOS y est.
click 985 11; sleep 2; shot notification-macos; click 985 11
defaults read com.apple.ncprefs 2> /dev/null | grep -A12 -i titanfox | head -14
# Question de macOS, une fois pour toutes : « Autoriser » est dans le menu de sa bannière.
wait_for 12 said "affichée"; echo "page : notification → $(js 'window.etat')"
shot notification
log show --last 1m --style compact --predicate 'process == "usernoted" OR process == "NotificationCenter"' 2> /dev/null | grep -i titanfox | tail -8

# Position : la page reçoit une réponse (les Mac de GitHub n'en ont pas toujours une).
js "etat = 'rien'; navigator.geolocation.getCurrentPosition((p) => { etat = 'position ' + Math.round(p.coords.latitude) }, (e) => { etat = 'erreur ' + e.code }); 1" > /dev/null
wait_for 20 said "[pe]*"; echo "page : position → $(js 'window.etat')"
shot position

# Partage d'écran et passkeys : ce que WebKit accepte.
js "etat = 'rien'; b.onclick = () => navigator.mediaDevices.getDisplayMedia({ video: true }).then((s) => { etat = 'partage ' + s.getVideoTracks()[0].label }, (e) => { etat = 'erreur ' + e.name + ' ' + e.message }); 1" > /dev/null
click 300 400
sleep 3; shot partage; sleep 5; shot partage-ensuite
echo "page : partage d'écran → $(js 'window.etat')"
# Le sélecteur de macOS couvre tout l'écran, même une fois TitanFox fermé : il
# prendrait les clics et les touches des essais suivants.
osascript -l JavaScript -e "ObjC.import('CoreGraphics'); for (const down of [true, false]) { \$.CGEventPost(0, \$.CGEventCreateKeyboardEvent(\$(), 53, down)); delay(0.1); }" > /dev/null
sleep 2; shot partage-ferme
call navigate '{"url": "http://localhost:8125/"}' > /dev/null; sleep 2
js "etat = 'rien'; b.onclick = () => navigator.credentials.create({ publicKey: { challenge: new Uint8Array(16), rp: { name: 'Essai' }, user: { id: new Uint8Array(8), name: 'a', displayName: 'a' }, pubKeyCredParams: [{ type: 'public-key', alg: -7 }] } }).then(() => { etat = 'passkey créée' }, (e) => { etat = 'erreur ' + e.name + ' ' + e.message }); 1" > /dev/null
click 300 400
sleep 4; shot passkey
echo "page : passkeys → $(js 'typeof PublicKeyCredential'), $(js 'window.etat')"

# Image dans l'image : une vraie vidéo de la page, par la commande du menu.
call navigate '{"url": "http://127.0.0.1:8125/video.html"}' > /dev/null; wait_for 20 titled Video; sleep 2
echo "page : vidéo → $(js "[v.readyState, v.duration, 'webkitSetPresentationMode' in HTMLVideoElement.prototype, document.pictureInPictureEnabled, typeof __tfPip, window.__titanfoxRuntimeInstalled, typeof __tfApplyState].join(' ')")"
echo "page : script → $(js "(() => { try { const s = window.__TF_INITIAL_STATE__; return JSON.stringify(s && s.performance).replaceAll(String.fromCharCode(34), '') } catch (e) { return String(e) } })()")"
js "__tfPip.toggle()" > /dev/null; sleep 2; shot image-dans-image
[ "$(js 'v.webkitPresentationMode')" = picture-in-picture ]; check $? "la vidéo se détache dans une fenêtre"
js "__tfPip.toggle()" > /dev/null; sleep 2
[ "$(js 'v.webkitPresentationMode')" = inline ]; check $? "et revient dans la page"

# Profils : chacun a son stockage.
js "localStorage.setItem('profil', 'principal'); document.cookie = 'profil=principal; max-age=9999'; 1" > /dev/null
id=0123456789abcdef0123456789abcdef
mkdir -p "$profile/profiles/$id"
echo "[{\"id\":\"main\",\"name\":\"Principal\",\"color\":1},{\"id\":\"$id\",\"name\":\"Travail\",\"color\":25000}]" > "$profile/profiles.json"
sed "s/$port/8139/" "$profile/settings.json" | python3 -c 'import json,sys; s=json.load(sys.stdin); s["mcp_port"]=8139; print(json.dumps(s))' > "$profile/profiles/$id/settings.json"
open -n -a "$app" --stdout "$out/profil.log" --stderr "$out/profil.log" --env "TITANFOX_PROFILE_DIR=$profile" --args "--profile=$id" "http://127.0.0.1:8125/"
main="$profile"; port=8139; profile="$profile/profiles/$id"
wait_for 60 titled Sites; check $? "un second profil s'ouvre à côté"
[ "$(js "'[' + localStorage.getItem('profil') + document.cookie + ']'")" = "[null]" ]; check $? "il ne voit pas les données du premier"
sleep 1; shot profil
js "localStorage.setItem('profil', 'travail'); 1" > /dev/null
port=8138; profile="$main"
[ "$(js "localStorage.getItem('profil')")" = principal ]; check $? "et ne les change pas"

pkill -x titanfox; sleep 2
# DNS chiffré : avec un vrai service, puis avec un service qui n'existe pas (rien
# ne doit alors s'ouvrir, sinon les pages ne passent pas par le relais). Une autre
# adresse à chaque fois : la première resterait lisible depuis le cache.
for doh in https://cloudflare-dns.com/dns-query https://127.0.0.1:9/dns-query; do
  echo "{\"mcp_enabled\": true, \"mcp_port\": $port, \"mcp_notice\": false, \"check_updates\": false, \"addons_auto_update\": false, \"background_prompt_done\": true, \"edge_prompt_done\": true, \"restore_session\": false, \"network\": {\"dns\": \"strict\", \"doh_url\": \"$doh\"}}" > "$profile/settings.json"
  open -n -a "$app" --stdout "$out/dns.log" --stderr "$out/dns.log" --env "TITANFOX_PROFILE_DIR=$profile" --args "http://127.0.0.1:8125/"
  wait_for 60 titled Sites
  if [ "$doh" = https://127.0.0.1:9/dns-query ]; then page=https://www.example.org/; else page=https://example.com/; fi
  call navigate "{\"url\": \"$page\"}" > /dev/null
  if [ "$doh" = https://cloudflare-dns.com/dns-query ]; then
    wait_for 20 titled "Example Domain"; check $? "les pages s'ouvrent avec le DNS chiffré"
  else
    sleep 8; if titled "Example Domain"; then check 1 "sans le service choisi, rien ne s'ouvre"; else check 0 "sans le service choisi, rien ne s'ouvre"; fi
    shot dns-strict
  fi
  pkill -x titanfox; sleep 2
done
tail -15 "$out/sites.log"
kill "$server"
rm -rf "$profile" "$site"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
