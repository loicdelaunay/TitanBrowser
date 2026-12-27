#!/usr/bin/env bash
# Essai sous un vrai macOS du vrai Bitwarden (téléchargé du Chrome Web Store),
# avec un faux compte verrouillé : l'écran de verrouillage doit proposer le mot
# de passe, et le message « sleep » durer dix secondes comme dans Safari.
# Utilisation : mac-extensions.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"
profile="$(mktemp -d)"
port=8136
id=nngceckbapebfimnlniiiahkandclblb
cat > "$profile/settings.json" <<JSON
{"webview_extensions": true, "pinned_extensions": ["$id"], "mcp_enabled": true, "mcp_port": $port, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "edge_prompt_done": true, "restore_session": false}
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
(folder / "essai.js").write_bytes((extra / "page.js").read_bytes())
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
for case in "premier lancement" "sans biométrie" "avec biométrie"; do
  name="${case%% *}"
  start; check "$case : TitanFox est lancé" $?
  sleep 4 # extension chargée, icône affichée
  press 770 91
  sleep 2
  screencapture -x "$out/bitwarden-$name-popup.png"
  # Une page figée ne revient jamais ; une machine chargée peut prendre son temps.
  opened=$SECONDS
  if wait_for 60 shown "ESSAI"; then check "$case : Bitwarden s'ouvre dans un onglet ($((SECONDS - opened)) s)" 0; else check "$case : Bitwarden s'ouvre dans un onglet" 1; frozen "$name"; fi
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
  stop
done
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
