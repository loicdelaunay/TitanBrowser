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
{"webview_extensions": true, "mcp_enabled": true, "mcp_port": $port, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "edge_prompt_done": true, "restore_session": false}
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

start; check "TitanFox est lancé" $?
sleep 9 # le faux compte est posé
stop
for case in "sans biométrie" "avec biométrie"; do
  start
  wait_for 30 shown "ESSAI"; check "$case : la page de Bitwarden s'ouvre" $?
  wait_for 20 shown 'password'; check "$case : le mot de passe est demandé" $?
  wait_for 14 shown '\\*"sleep\\*":[0-9]\{4,5\}'; check "$case : « sleep » dure dix secondes" $?
  titles
  ps -Ao pcpu,comm -r | head -4
  screencapture -x "$out/bitwarden-${case%% *}.png"
  stop
done
cp "$profile"/logs/*.log "$out/" 2> /dev/null
rm -rf "$profile"
if [ "$failures" = 0 ]; then echo "Tout va bien."; else echo "$failures ÉCHEC(S)"; exit 1; fi
