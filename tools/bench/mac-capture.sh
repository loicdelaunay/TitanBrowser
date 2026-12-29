#!/usr/bin/env bash
# Essai sous un vrai macOS de « Capturer la page » : le presse-papiers est relu
# comme le ferait une autre application, et comparé à la page capture.html.
# Utilisation : mac-capture.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"
profile="$(mktemp -d)"
port=8137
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
# « <largeur> <hauteur> <bande>… » de l'image du presse-papiers, aux points
# donnés en pixels CSS ; la couleur dit le numéro de la bande.
cat > "$profile/lire.swift" <<'SWIFT'
import AppKit
let words = CommandLine.arguments
if words[1] == "vider" { NSPasteboard.general.clearContents(); exit(0) }
guard let png = NSPasteboard.general.data(forType: .png), let image = NSBitmapImageRep(data: png) else { print("rien"); exit(0) }
let scale = Double(words[1])!
var out = ["\(Int((Double(image.pixelsWide) / scale).rounded()))", "\(Int((Double(image.pixelsHigh) / scale).rounded()))"]
for word in words.dropFirst(2) {
    let place = word.split(separator: ",").map { Int(Double($0)! * scale) }
    guard place[0] < image.pixelsWide, place[1] < image.pixelsHigh, let color = image.colorAt(x: place[0], y: place[1]) else { out.append("dehors"); continue }
    let parts = [color.redComponent, color.greenComponent, color.blueComponent]
    if parts.allSatisfy({ $0 < 0.08 }) { out.append("noir") }
    else if parts.allSatisfy({ $0 > 0.96 }) { out.append("blanc") }
    else { out.append("\((parts[0] > 0.5 ? 1 : 0) + (parts[1] > 0.5 ? 2 : 0) + (parts[2] > 0.5 ? 4 : 0))") }
}
print(out.joined(separator: " "))
SWIFT
swiftc "$profile/lire.swift" -o "$profile/lire"

open -n -a "$app" --stdout "$out/capture.log" --stderr "$out/capture.log" --env "TITANFOX_PROFILE_DIR=$profile" --args "file://$here/capture.html"
ready() { [ "$(js 'document.title')" = Capture ]; }
wait_for 60 ready; check $? "la page est ouverte"
sleep 2
size="$(js "innerWidth + ' ' + innerHeight")"
scale="$(js 'devicePixelRatio')"
echo "page : $size, échelle $scale"
read_back() { "$profile/lire" "$scale" "$@"; }
copied() { [ "$(read_back)" != rien ]; }
capture() { "$profile/lire" vider; call capture_page "{\"area\": \"$1\"}" > /dev/null; }

js "scrollTo({ top: 230, behavior: 'instant' }); 1" > /dev/null
capture visible
wait_for 20 copied
found="$(read_back 20,20 20,80 20,180)"
[ "$found" = "$size noir 3 4" ]; check $? "la page visible est copiée ($found)"
sleep 1; screencapture -x "$out/capture-visible.png"

place() { js "[Math.round(scrollY), document.getElementById('barre').getAttribute('style'), document.body.children.length].join()"; }
before="$(place)"
capture full
wait_for 40 copied
found="$(read_back 20,20 20,150 20,450 20,750 20,1050 20,1350 20,1650 20,1950 20,2250 20,2550 20,2850)"
[ "$found" = "${size%% *} 3000 noir 1 4 7 2 5 0 3 6 1 4" ]; check $? "toute la page est copiée, sans couture ni barre répétée ($found)"
sleep 2
[ "$(place)" = "$before" ]; check $? "la page est revenue où elle était"
screencapture -x "$out/capture-page.png"

capture element
sleep 1; screencapture -x "$out/capture-choix.png"
js "choisir('carte'); 1" > /dev/null
wait_for 20 copied
found="$(read_back 5,5 195,115)"
[ "$found" = "200 120 blanc blanc" ]; check $? "un élément est copié seul ($found)"
capture element; sleep 1
js "choisir('longue'); 1" > /dev/null
wait_for 30 copied
found="$(read_back 5,5 30,750 55,1495)"
[ "$found" = "60 1500 noir noir noir" ]; check $? "un élément plus haut que l'écran aussi ($found)"

# Par le menu, comme une personne : clic droit, dernière entrée, premier choix.
js "scrollTo({ top: 0, behavior: 'instant' }); 1" > /dev/null
osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: 260, y: 330 };
  for (const [kind, wait] of [[5, 0.4], [3, 0.1], [4, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 1)); delay(wait); }" > /dev/null
sleep 1
keys() { osascript -l JavaScript -e "ObjC.import('CoreGraphics'); for (const key of [$1]) for (const down of [true, false]) { \$.CGEventPost(0, \$.CGEventCreateKeyboardEvent(\$(), key, down)); delay(0.15); }" > /dev/null; }
"$profile/lire" vider
keys 126,124
sleep 1; screencapture -x "$out/capture-menu.png"
keys 36
wait_for 40 copied
found="$(read_back 20,20)"
[ "$found" = "${size%% *} 3000 noir" ]; check $? "« Capturer la page » est dans le menu du clic droit ($found)"

pkill -x titanfox; sleep 1
tail -5 "$out/capture.log"
rm -rf "$profile"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
