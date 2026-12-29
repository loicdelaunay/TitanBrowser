#!/usr/bin/env bash
# Essai sous un vrai macOS : moteurs de recherche ajoutés, raccourcis changés,
# liste de lecture, enregistrement des pages et lecture à voix haute, avec de
# vraies frappes et un vrai clic droit.
# Utilisation : mac-outils.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
mkdir -p "$out"
profile="$(mktemp -d)"
site="$(mktemp -d)"
saved="$profile/recus"
mkdir -p "$saved"
port=8138
web=8139
base="http://127.0.0.1:$web"
cat > "$profile/settings.json" <<JSON
{"mcp_enabled": true, "mcp_port": $port, "mcp_notice": false, "check_updates": false, "addons_auto_update": false,
 "background_prompt_done": true, "edge_prompt_done": true, "restore_session": false, "download_dir": "$saved",
 "custom_search": {"engines": [{"id": 1, "name": "Essai", "url": "$base/recherche.html?q=%s", "keyword": "w"}]},
 "shortcuts": {"show_history": ["cmd-k"]}}
JSON
paragraph="Les randonneurs retrouvent ce matin les douze kilomètres du sentier, refait à neuf par des bénévoles qui y ont passé deux étés entiers. "
{
  echo "<!doctype html><html lang=fr><meta charset=utf-8><title>Le sentier des crêtes</title><article><h1>Le sentier des crêtes rouvre</h1>"
  for _ in 1 2 3 4 5 6; do echo "<p>$paragraph$paragraph$paragraph</p>"; done
  echo "</article>"
} > "$site/article.html"
echo "<!doctype html><title>Recherche</title>résultats" > "$site/recherche.html"
echo "<!doctype html><title>Accueil</title>accueil" > "$site/accueil.html"
# Pas `http.server` seul : il cherche le nom de la machine sur le réseau, et
# macOS affiche alors une question par-dessus tout.
(cd "$site" && exec python3 -c "import http.server, socketserver; socketserver.ThreadingTCPServer(('127.0.0.1', $web), http.server.SimpleHTTPRequestHandler).serve_forever()") > /dev/null 2>&1 &
server=$!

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
tabs() { call list_tabs '{}' | python3 -c "import json,sys; tabs = json.load(sys.stdin); print($1)" 2> /dev/null; }
address() { tabs "next(t['url'] for t in tabs if t['active'])"; }
is_at() { [ "$(address)" = "$1" ]; }
visit() { call navigate "{\"url\": \"$1\"}" > /dev/null; sleep 2; }
# Touches : code, puis modificateurs (1048576 : ⌘).
cat > "$profile/touches.swift" <<'SWIFT'
import CoreGraphics
import Foundation
func post(_ code: UInt64, _ down: Bool, _ flags: UInt64) {
    let event = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: down)!
    event.flags = CGEventFlags(rawValue: flags)
    event.post(tap: .cghidEventTap)
    usleep(80_000)
}
// ⌘ est enfoncée puis relâchée, comme au clavier : sinon macOS la croit
// tenue, et la touche suivante devient un raccourci.
for word in CommandLine.arguments.dropFirst() {
    let parts = word.split(separator: ",").map { UInt64($0)! }
    if parts[1] != 0 { post(55, true, parts[1]) }
    post(parts[0], true, parts[1])
    post(parts[0], false, parts[1])
    if parts[1] != 0 { post(55, false, 0) }
}
usleep(300_000)
SWIFT
swiftc "$profile/touches.swift" -o "$profile/touches"
keys() { "$profile/touches" "$@"; }
command=1048576
press() { # bouton (gauche 1,2 ; droit 3,4), dans la page
  osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: 420, y: 420 };
    for (const [kind, wait] of [[5, 0.4], [$1, 0.1], [$2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, $3)); delay(wait); }" > /dev/null
}

open -n -a "$app" --stdout "$out/outils.log" --stderr "$out/outils.log" --env "TITANFOX_PROFILE_DIR=$profile" --args "$base/article.html"
wait_for 60 is_at "$base/article.html"; check $? "la page est ouverte"
sleep 3

# --- Moteurs de recherche ---
visit "w baie de somme"
is_at "$base/recherche.html?q=baie+de+somme"; check $? "un mot-clé cherche avec le moteur ajouté ($(address))"

# --- Raccourcis, la page ayant le clavier ---
visit "$base/article.html"
press 1 2 0
echo "page : $(js "[!!window.__titanfoxBridge, !!window.__tfKeys, typeof window.ipc].join()")"
js "window.vues = []; addEventListener('keydown', (e) => window.vues.push(e.key + '/' + e.metaKey), true); 1" > /dev/null
keys 40,$command
wait_for 10 is_at "titanfox://history"; check $? "⌘K, choisi, ouvre l'historique ($(address))"
is_at "titanfox://history" || echo "page : touches vues $(js "window.vues.join(' ')")"
keys 18,$command
wait_for 10 is_at "$base/article.html"; check $? "⌘1 mène au premier onglet ($(address))"
press 1 2 0
keys 19,$command
wait_for 10 is_at "titanfox://history"; check $? "⌘2, depuis la page, au deuxième ($(address))"
keys 18,$command
sleep 1

# --- Touches ⌘ que TitanFox n'utilise pas : la page d'abord, puis le menu Édition ---
press 1 2 0
js "window.gras = []; addEventListener('keydown', (e) => { if (e.metaKey && e.key === 'b') { e.preventDefault(); window.gras.push('b'); } }); getSelection().selectAllChildren(document.querySelector('h1')); 1" > /dev/null
keys 11,$command
[ "$(js "window.gras.join()")" = b ]; check $? "⌘B arrive une fois à la page ($(js "window.gras.join()"))"
printf vide | pbcopy
keys 8,$command
copied() { [ "$(pbpaste)" = "Le sentier des crêtes rouvre" ]; }
wait_for 5 copied; check $? "⌘C copie toujours la sélection ($(pbpaste))"
js "const champ = document.body.appendChild(document.createElement('input')); champ.id = 'champ'; champ.focus(); 1" > /dev/null
keys 9,$command
[ "$(js "document.getElementById('champ').value")" = "Le sentier des crêtes rouvre" ]; check $? "⌘V colle une seule fois ($(js "document.getElementById('champ').value"))"
js "document.getElementById('champ').remove(); 1" > /dev/null

# --- Liste de lecture : clic droit, entrée choisie en tapant son début (macOS
# ajoute parfois « Services » en bas du menu) ---
press 3 4 1
sleep 1
keys 37,0 34,0 15,0
sleep 1; screencapture -x "$out/outils-menu.png"
keys 36,0
kept() { sqlite3 "$profile/titanfox.db" "SELECT url || ' ' || title FROM reading_list" 2> /dev/null; }
is_kept() { [ "$(kept)" = "$base/article.html Le sentier des crêtes" ]; }
wait_for 10 is_kept; check $? "« Lire plus tard », au clic droit, garde la page ($(kept))"
call open_tab '{"url": "titanfox://reading-list"}' > /dev/null
sleep 1; screencapture -x "$out/outils-liste-de-lecture.png"
keys 18,$command
sleep 1

# --- Enregistrer la page ---
press 1 2 0
js "window.garde = (e) => { if (e.key === 's') e.preventDefault(); }; addEventListener('keydown', window.garde); 1" > /dev/null
js "window.vues = [document.hasFocus()]; addEventListener('keydown', (e) => setTimeout(() => window.vues.push([e.key, e.code, e.metaKey, e.isTrusted, e.defaultPrevented].join('/'))), true); 1" > /dev/null
keys 1,$command
sleep 3
[ -z "$(ls "$saved")" ]; check $? "⌘S gardé par un site qui s'en sert"
[ -z "$(ls "$saved")" ] || echo "page : touches vues $(js "window.vues.join(' ')")"
js "removeEventListener('keydown', window.garde); 1" > /dev/null
keys 1,$command
archive="$saved/Le sentier des crêtes.webarchive"
has_archive() { [ -s "$archive" ]; }
wait_for 20 has_archive; check $? "⌘S enregistre la page complète, sous son titre"
sleep 1; screencapture -x "$out/outils-enregistree.png"
textutil -convert txt -stdout "$archive" 2> /dev/null | grep -q "randonneurs"; check $? "l'archive se relit"
[ "$(ls "$saved" | wc -l | tr -d ' ')" = 1 ]; check $? "une seule fois ($(ls "$saved" | tr '\n' ' '))"

# --- Lecture à voix haute ---
voices="$(js 'speechSynthesis.getVoices().length')"
echo "voix : $voices"
call shortcut '{"name": "read_aloud"}' > /dev/null
speaks() { [ "$(js '!!(window.__tfAloud && window.__tfAloud.active() && speechSynthesis.speaking)')" = true ]; }
wait_for 10 speaks; check $? "la lecture à voix haute commence"
sleep 1; screencapture -x "$out/outils-voix.png"
call shortcut '{"name": "reader_mode"}' > /dev/null
sleep 2; screencapture -x "$out/outils-voix-lecture.png"
marked="$(js "(window.CSS && CSS.highlights ? CSS.highlights.has('titanfox-voix') : true) || !!document.querySelector('dialog').firstElementChild.shadowRoot.querySelector('.spoken')")"
[ "$marked" = true ]; check $? "la phrase lue est surlignée dans le mode lecture ($marked)"
visit "$base/accueil.html"
quiet() { [ "$(js 'speechSynthesis.speaking || !!window.__tfAloud')" = false ]; }
wait_for 5 quiet; check $? "changer de page arrête la voix"
sleep 1; screencapture -x "$out/outils-voix-arretee.png"

pkill -x titanfox; sleep 1
kill "$server" 2> /dev/null
tail -5 "$out/outils.log"
rm -rf "$profile" "$site"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
