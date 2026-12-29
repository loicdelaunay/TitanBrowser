#!/usr/bin/env bash
# Essai sous un vrai macOS du vrai Bitwarden (téléchargé du Chrome Web Store),
# avec un faux compte verrouillé : l'écran de verrouillage doit proposer le mot
# de passe, et le message « sleep » durer dix secondes comme dans Safari.
# Utilisation : mac-extensions.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
here="$(pwd)/tools/bench"
mkdir -p "$out"
profile="$(mktemp -d)"
port=8136
id=nngceckbapebfimnlniiiahkandclblb
cat > "$profile/settings.json" <<JSON
{"webview_extensions": true, "pinned_extensions": ["$id"], "mcp_enabled": true, "mcp_port": $port, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "edge_prompt_done": true, "restore_session": false${REGLAGES:-}}
JSON
failures=0
check() { if [ "$2" = 0 ]; then echo "ok     $1"; else echo "ÉCHEC  $1"; failures=$((failures + 1)); fi; }
wait_for() { local end=$((SECONDS + $1)); shift; until "$@"; do [ $SECONDS -ge $end ] && return 1; sleep 0.5; done; }
call() {
  curl -s -m 10 "http://127.0.0.1:$port/mcp" -H "Authorization: Bearer $(cat "$profile/mcp-token")" -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["result"]["content"][0]["text"])' 2> /dev/null
}

curl -fsSL --retry 4 --retry-delay 3 -m 90 -o "$profile/bitwarden.crx" \
  "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=140.0&acceptformat=crx2,crx3&x=id%3D$id%26uc"
folder="$profile/extensions/$id"
mkdir -p "$folder"
python3 -I - "$profile/bitwarden.crx" "$folder" "$here/bitwarden" <<'PYTHON'
import io, json, pathlib, sys, zipfile
crx, folder, extra = pathlib.Path(sys.argv[1]).read_bytes(), pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
zipfile.ZipFile(io.BytesIO(crx[crx.index(b"PK\x03\x04"):])).extractall(folder)
background = folder / "background.js"
background.write_bytes((extra / "fond.js").read_bytes() + b"\n" + background.read_bytes())
(folder / "essai.js").write_bytes((extra / "coffre.js").read_bytes() + (extra / "page.js").read_bytes())
(folder / "essai-contenu.js").write_bytes((extra / "contenu.js").read_bytes())
(folder / "essai-injecte.js").write_text("globalThis.essaiInjecte = true;")
manifest = json.loads((folder / "manifest.json").read_text())
for script in manifest["content_scripts"]:
    if "content/trigger-autofill-script-injection.js" in script["js"]:
        script["js"].insert(0, "essai-contenu.js")
(folder / "manifest.json").write_text(json.dumps(manifest))
(folder / "essai-cadre.js").write_bytes((extra / "cadre.js").read_bytes())
for frame in (folder / "overlay").glob("*.html"):
    html = frame.read_text()
    frame.write_text(html.replace("<head>", '<head><script src="../essai-cadre.js"></script>', 1))
page = folder / "popup/index.html"
html = page.read_text()
assert "<head>" in html
page.write_text(html.replace("<head>", '<head><script src="../essai.js"></script>', 1))
print("Bitwarden", json.loads((folder / "manifest.json").read_text())["version"])
PYTHON
check "Bitwarden est prêt" $?

titles() { call list_tabs '{}' | grep -o 'ESSAI .*' | head -1; }
shown() { titles | grep -q "$1"; }
start() { open -n -a "$app" --stdout "$out/extensions.log" --stderr "$out/extensions.log" --env "TITANFOX_PROFILE_DIR=$profile"; wait_for 60 ready; }
ready() { [ -n "$(call list_tabs '{}')" ]; }
stop() { kill "$(pgrep -nx titanfox)"; wait_for 15 gone; }
gone() { ! pgrep -x titanfox > /dev/null; }

# Vrai clic de souris sur l'icône de Bitwarden, à gauche de celle des extensions
# (fenêtre de 1024 points de large, collée en haut de l'écran).
press() {
  osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: $1, y: $2 };
    for (const [kind, wait] of [[5, 0.4], [1, 0.1], [2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 0)); delay(wait); }" > /dev/null
}
# Ce que font les processus des pages, quand l'une d'elles est figée.
frozen() {
  local pid
  for pid in $(pgrep -f com.apple.WebKit.WebContent.xpc) $(pgrep -x titanfox); do
    sudo sample "$pid" 1 -mayDie -file "$out/fige-$1-$pid.txt" > /dev/null 2>&1
    echo "--- processus $pid"
    sed -n '/^Call graph/,/^ *[0-9]* Thread_[0-9]*[^D]*$/p' "$out/fige-$1-$pid.txt" | sed 's/^[ +!:|]*//' | tail -22 | cut -c1-150
  done
}
for case in "premier lancement" "avec biométrie"; do
  name="${case%% *}"
  start; check "$case : TitanFox est lancé" $?
  sleep 4 # extension chargée, icône affichée
  press 770 91
  sleep 2
  screencapture -x "$out/bitwarden-$name-popup.png"
  # Une page figée ne revient jamais ; une machine chargée peut prendre son temps.
  opened=$SECONDS
  # Lente : on regarde tout de suite ce que font les processus.
  wait_for 10 shown "ESSAI" || frozen "$name"
  if wait_for 60 shown "ESSAI"; then check "$case : Bitwarden s'ouvre dans un onglet ($((SECONDS - opened)) s)" 0; else check "$case : Bitwarden s'ouvre dans un onglet" 1; fi
  if [ "$name" = premier ]; then sleep 3; titles; stop; continue; fi
  if [ "$(sw_vers -productVersion | cut -d. -f1)" -lt 26 ]; then
    # Le WebKit de macOS 15 refuse WebAssembly aux extensions, malgré leur
    # manifeste : Bitwarden ne peut pas y déchiffrer le coffre.
    echo "passé  $case : mot de passe (macOS $(sw_vers -productVersion), sans WebAssembly pour les extensions)"
  else
    wait_for 15 shown 'password'; check "$case : le mot de passe est demandé" $?
  fi
  wait_for 14 shown '\\*"sleep\\*":[0-9]\{4,5\}'; check "$case : « sleep » dure dix secondes" $?
  titles
  ps -Ao pcpu,comm | sort -rn | grep -i "webkit\|titanfox" | head -4
  screencapture -x "$out/bitwarden-$name.png"
  [ "$name" = avec ] || stop
done

# Déverrouille le coffre, puis remplit une page de connexion en choisissant la
# suggestion de Bitwarden sous le champ.
# État d'un onglet, d'après son titre : <début du titre> <expression Python sur l'état « e »>.
state() {
  call list_tabs '{}' | python3 -c 'import json, sys
tabs = json.load(sys.stdin)
tabs = tabs if isinstance(tabs, list) else tabs["tabs"]
found = [t["title"] for t in tabs if (t.get("title") or "").startswith(sys.argv[1] + " {")]
e = json.loads(found[-1].split(" ", 1)[1])
print(eval(sys.argv[2]))' "$1" "$2" 2> /dev/null
}
is() { [ "$(state "$1" "$2")" = True ]; }
# Vraies frappes de clavier : le texte donné, puis Entrée.
cat > "$profile/taper.swift" <<'SWIFT'
import CoreGraphics
import Foundation
func press(_ code: CGKeyCode, _ text: [UniChar] = []) {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
        if !text.isEmpty { event.keyboardSetUnicodeString(stringLength: text.count, unicodeString: text) }
        event.post(tap: .cghidEventTap)
        usleep(25_000)
    }
}
for letter in CommandLine.arguments[1].utf16 { press(0, [letter]) }
press(36)
SWIFT
swiftc "$profile/taper.swift" -o "$profile/taper"
# Coin de la page à l'écran : bord de la fenêtre et barres de TitanFox.
at() { state "$1" "' '.join(str(round(v)) for v in (6 + e['champ'][0] + 60, 153 + e['champ'][1] + $2))"; }
press $(at ESSAI "e['champ'][2] / 2")
sleep 1
"$profile/taper" essai-titanfox
sleep 1
screencapture -x "$out/bitwarden-saisie.png"
# Sans serveur, Bitwarden reste sur cet écran, mais le coffre s'ouvre : c'est la
# suggestion qui le prouve, plus bas.
sleep 6
screencapture -x "$out/bitwarden-coffre.png"
cp "$here/bitwarden/connexion.html" "$profile/"
# Sans « -m http.server » : il cherche d'abord le nom de la machine, ce qui peut
# prendre plus de vingt secondes sur un Mac.
(cd "$profile" && exec python3 -c 'import http.server, socketserver
socketserver.ThreadingTCPServer(("127.0.0.1", 8199), http.server.SimpleHTTPRequestHandler).serve_forever()') > /dev/null 2>&1 &
server=$!
wait_for 20 curl -sf -o /dev/null http://127.0.0.1:8199/connexion.html; check "le site d'essai répond" $?
open -a "$app" "http://127.0.0.1:8199/connexion.html"
wait_for 20 is FORMULAIRE True; check "la page de connexion s'ouvre" $?
sleep 3
press $(at FORMULAIRE "e['champ'][2] / 2")
wait_for 15 is FORMULAIRE "e['bitwarden'] > 0"; check "Bitwarden s'affiche dans le champ" $?
sleep 3
screencapture -x "$out/bitwarden-suggestion.png"
press $(at FORMULAIRE "e['champ'][2] + 26")
wait_for 10 is FORMULAIRE "e['identifiant'] == 'renard' and e['secret'] == 'mot-de-passe-du-renard'"; check "coffre déverrouillé : la suggestion remplit l'identifiant et le mot de passe" $?
state FORMULAIRE e
echo "témoin : $(call eval_js '{"script": "document.documentElement.dataset.essai"}')"
screencapture -x "$out/bitwarden-rempli.png"
# Le popup au-dessus de ce site : la liste du coffre attend les champs de la page.
press 770 91
listed() { call eval_js '{"script": "document.documentElement.dataset.essai"}' | grep -q 'liste.*Essai TitanFox.*journal'; }
wait_for 12 listed || frozen liste
wait_for 60 listed; check "le popup affiche le contenu du coffre" $?
screencapture -x "$out/bitwarden-liste.png"
echo "témoin : $(call eval_js '{"script": "document.documentElement.dataset.essai"}')"
js() { call eval_js "$(python3 -c 'import json,sys; print(json.dumps({"script": sys.argv[1]}))' "$1")"; }
clic() { js "(()=>{const w=$1;const t=document.createTreeWalker(document.body,4);const hits=[];while(t.nextNode()){const v=t.currentNode.nodeValue.trim();if(w.some(x=>v.startsWith(x))){const e=t.currentNode.parentElement.closest('a,button,[role=menuitem],[role=button],li')||t.currentNode.parentElement;if(e.getClientRects().length)hits.push(e)}}const e=hits[0];if(!e)return 'rien';e.click();return e.tagName+' '+(e.href||'')+' '+(e.target||'')+' sur '+hits.length})()"; }

etat() { local t=$SECONDS r; r="$(js "location.href.slice(0,110)+' | '+document.title+' | '+document.body.innerText.slice(0,120).replace(/\\n/g,' / ')")"; echo "gmail $1 ($((SECONDS - t)) s) : ${r:-SANS REPONSE}"; [ -n "$r" ] || frozen "gmail-$1"; screencapture -x "$out/gmail-$1.png"; ps -Ao pid,pcpu,rss,comm | grep -E "WebContent|titanfox" | grep -v grep | awk '{print "gmail     ", $1, $2, $3, substr($4, length($4) - 30)}' | head -6; }
osascript -e 'tell application "System Events" to key code 53' 2> /dev/null
call open_tab '{"url": "https://accounts.google.com/ServiceLogin?service=mail"}' > /dev/null; sleep 9
etat depart; echo "gmail clic $(clic '["Créer un compte","Create account"]')"; sleep 4
etat creer; echo "gmail clic $(clic '["Pour mon usage personnel","For my personal use"]')"; sleep 9
etat perso
r="$(js "(()=>{const r=document.querySelector('input[name=firstName]').getBoundingClientRect();return Math.round(6+r.x+60)+' '+Math.round(153+r.y+r.height/2)})()" | tr -d '"')"; echo "gmail champ $r"
press $r; sleep 3; etat champ
"$profile/taper" Renard; sleep 9; etat suivant; sleep 12; etat attente
kill $server
stop
cp "$profile"/logs/* "$out/" 2> /dev/null
# Plantages de la page ou de TitanFox pendant l'essai : où, et pourquoi.
sleep 3
python3 -I - "$HOME/Library/Logs/DiagnosticReports" "$out" "$profile/settings.json" <<'PYTHON'
import json, pathlib, shutil, sys
reports, out, since = map(pathlib.Path, sys.argv[1:])
for report in sorted(reports.glob("*.ips")):
    if report.stat().st_mtime < since.stat().st_mtime:
        continue
    try:
        crash = json.loads(report.read_text().split("\n", 1)[1])
        if not any(name in crash.get("procName", "") for name in ("WebKit", "titanfox")):
            continue
        shutil.copy(report, out)
        print("plantage :", crash["procName"], crash.get("exception"), crash.get("termination"), crash.get("asi"))
        images = crash["usedImages"]
        for frame in crash["threads"][crash["faultingThread"]]["frames"][:14]:
            print("   ", images[frame["imageIndex"]].get("name"), frame.get("symbol", hex(frame["imageOffset"])))
    except Exception as error:
        print("rapport illisible :", report.name, error)
PYTHON
rm -rf "$profile"
if [ "$failures" = 0 ]; then echo "Tout va bien."; else echo "$failures ÉCHEC(S)"; exit 1; fi
