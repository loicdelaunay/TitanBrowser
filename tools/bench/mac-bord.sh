#!/usr/bin/env bash
# Essai sous un vrai macOS du mode « bord à bord » : la fenêtre couvre tout
# l'écran, barre des menus comprise, puis rend l'écran tel quel. L'encoche est
# simulée (`TITANFOX_ENCOCHE`) : les machines d'essai n'en ont pas.
# Utilisation : mac-bord.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
mkdir -p "$out"
profile="$(mktemp -d)"
port=8135
cat > "$profile/settings.json" <<JSON
{"mcp_enabled": true, "mcp_port": $port, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "restore_session": false, "edge_dock_asked": true}
JSON
failures=0
# Le résultat d'abord : une commande dans le texte (« $(state) ») remplacerait « $? ».
check() { if [ "$1" = 0 ]; then echo "ok     $2"; else echo "ÉCHEC  $2"; failures=$((failures + 1)); fi; }
wait_for() { local end=$((SECONDS + $1)); shift; until "$@"; do [ $SECONDS -ge $end ] && return 1; sleep 0.5; done; }
call() {
  curl -s -m 10 "http://127.0.0.1:$port/mcp" -H "Authorization: Bearer $(cat "$profile/mcp-token")" -H "Content-Type: application/json" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["result"]["content"][0]["text"])' 2> /dev/null
}
# État : « true 1920 1080 ».
state() { call get_state '{}' | python3 -c 'import json,sys; s=json.load(sys.stdin); print(str(s["edge_to_edge"]).lower(), *(round(v) for v in s["window_size"]))' 2> /dev/null; }
screen="$(osascript -l JavaScript -e 'ObjC.import("AppKit"); const f = $.NSScreen.mainScreen.frame.size; `${f.width} ${f.height}`')"
echo "écran : $screen"
covers() { [ "$(state)" = "true $screen" ]; }
ready() { [ -n "$(state)" ]; }
back() { [ "$(state)" = "$before" ]; }
# Barres des menus à l'écran, selon le système (fenêtres de son niveau).
cat > "$profile/menus.swift" <<'SWIFT'
import AppKit
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
let menus = windows.filter { ($0[kCGWindowLayer as String] as? Int) == Int(CGWindowLevelForKey(.mainMenuWindow)) }
// « fenetres » : taille des fenêtres ordinaires de TitanFox à l'écran.
if CommandLine.arguments.contains("fenetres") {
    for window in windows where window[kCGWindowOwnerName as String] as? String == "TitanFox" && window[kCGWindowLayer as String] as? Int == 0 {
        let bounds = window[kCGWindowBounds as String] as! [String: Double]
        print(Int(bounds["Width"]!), Int(bounds["Height"]!))
    }
    exit(0)
}
// « dock » : hauteur prise par le Dock ; « niveau » : devant quoi se tient la fenêtre de TitanFox.
if CommandLine.arguments.contains("dock") {
    let screen = NSScreen.main!
    print(Int(screen.visibleFrame.minY - screen.frame.minY))
    exit(0)
}
if CommandLine.arguments.contains("niveau") {
    print(windows.filter { $0[kCGWindowOwnerName as String] as? String == "TitanFox" }.compactMap { $0[kCGWindowLayer as String] as? Int }.max() ?? -1)
    exit(0)
}
// « souris x y » ; « touche code drapeaux [bas|haut] » : vraies saisies.
let words = CommandLine.arguments
if words.count > 3, words[1] == "souris" {
    for step in stride(from: 9.0, through: 0, by: -3) {
        CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: CGPoint(x: Double(words[2])! + step, y: Double(words[3])!), mouseButton: .left)!.post(tap: .cghidEventTap)
        usleep(30_000)
    }
    exit(0)
}
if words.count > 3, words[1] == "touche" {
    for down in words.count > 4 ? [words[4] == "bas"] : [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(words[2])!, keyDown: down)!
        event.flags = CGEventFlags(rawValue: UInt64(words[3])!)
        event.post(tap: .cghidEventTap)
        usleep(40_000)
    }
    exit(0)
}
// « recherche » : celle de macOS est-elle ouverte ?
if words.contains("recherche") {
    print(windows.contains { $0[kCGWindowOwnerName as String] as? String == "Spotlight" && $0[kCGWindowLayer as String] as? Int == 23 } ? 1 : 0)
    exit(0)
}
let front = NSWorkspace.shared.frontmostApplication?.localizedName ?? "?"
print(menus.count, front)
SWIFT
swiftc "$profile/menus.swift" -o "$profile/menus"
menus() { "$profile/menus" | cut -d' ' -f1; }
hidden() { [ "$(menus)" = 0 ]; }
visible() { [ "$(menus)" -ge 1 ]; }
# Fenêtres de TitanFox qui couvrent tout l'écran, et les autres.
full() { [ "$("$profile/menus" fenetres | grep -cx "$screen")" = "$1" ]; }
others() { [ "$("$profile/menus" fenetres | grep -vcx "$screen")" = "$1" ]; }
# Vrai clic de souris, à $1,$2 du coin de l'écran.
press() {
  osascript -l JavaScript -e "ObjC.import('CoreGraphics'); const p = { x: $1, y: $2 };
    for (const [kind, wait] of [[5, 0.4], [1, 0.1], [2, 0.1]]) { \$.CGEventPost(0, \$.CGEventCreateMouseEvent(\$(), kind, p, 0)); delay(wait); }" > /dev/null
}
front() { [ "$("$profile/menus" | cut -d' ' -f2-)" = "$1" ]; }
page() { call list_tabs '{}' | grep -q "Bord à bord"; }

echo '<!doctype html><meta charset=utf-8><title>Bord à bord</title><body style="margin:0;background:#cde"><h1>Haut de la page</h1>' > "$profile/page.html"
start() { open -n -a "$app" --stdout "$out/bord.log" --stderr "$out/bord.log" --env "TITANFOX_PROFILE_DIR=$profile" "$@"; }
start --env "TITANFOX_ENCOCHE=$(( ${screen%% *} / 2 - 100 )),200,33" --args "file://$profile/page.html"
wait_for 60 ready; check $? "TitanFox est lancé"
pid=$(pgrep -nx titanfox)
wait_for 10 front TitanFox; check $? "TitanFox est devant"
visible; check $? "la barre des menus est là ($("$profile/menus"))"
wait_for 20 page; check $? "la page est ouverte"
sleep 2
before="$(state)"
echo "fenêtre : $before"
screencapture -x "$out/bord-proposition.png"
call shortcut '{"name":"edge_to_edge"}' > /dev/null
wait_for 15 covers; check $? "la fenêtre couvre tout l'écran ($(state))"
sleep 3
screencapture -x "$out/bord-a-bord.png"
wait_for 5 covers; check $? "elle y reste"
hidden; check $? "la barre des menus a disparu ($("$profile/menus"))"
open -a Finder; sleep 2
visible; check $? "une autre application la retrouve ($("$profile/menus"))"
osascript -e "tell application \"$app\" to activate"; sleep 2
hidden; check $? "elle repart quand TitanFox revient devant ($("$profile/menus"))"
call shortcut '{"name":"fullscreen"}' > /dev/null; sleep 2
screencapture -x "$out/bord-plein-ecran.png"
covers; check $? "F11 garde tout l'écran"
call shortcut '{"name":"fullscreen"}' > /dev/null; sleep 1
call shortcut '{"name":"edge_to_edge"}' > /dev/null
wait_for 15 back; check $? "la fenêtre retrouve sa taille ($(state))"
sleep 2
visible; check $? "la barre des menus revient ($("$profile/menus"))"
screencapture -x "$out/bord-sortie.png"
call shortcut '{"name":"edge_to_edge"}' > /dev/null
wait_for 15 covers; check $? "le mode se remet"
call open_tab '{}' > /dev/null; sleep 1
# Boutons de la fenêtre : réduire (pastille jaune), puis retour depuis le Dock.
press 38 20
wait_for 8 full 0; check $? "réduire range la fenêtre dans le Dock ($("$profile/menus" fenetres | tr '\n' ' '))"
sleep 1
visible; check $? "la barre des menus revient, fenêtre réduite ($("$profile/menus"))"
screencapture -x "$out/bord-reduit.png"
open -a "$app"
wait_for 10 full 1; check $? "elle revient du Dock"
wait_for 5 hidden; check $? "sans barre des menus ($("$profile/menus"))"
covers; check $? "toujours tout l'écran ($(state))"
# Pastille verte : quitter le mode.
press 58 20
wait_for 10 back; check $? "la pastille verte rend la fenêtre d'avant ($(state))"
call shortcut '{"name":"edge_to_edge"}' > /dev/null
wait_for 15 covers; check $? "et on y revient"
kill -0 $pid; check $? "TitanFox tourne toujours"
kill $pid; sleep 3
# Relancé, il reprend le mode tout seul.
start
wait_for 60 covers; check $? "au lancement suivant, tout l'écran"
sleep 2
hidden; check $? "sans barre des menus non plus ($("$profile/menus"))"
screencapture -x "$out/bord-sans-encoche.png"
# Une application web, avec son propre réglage.
sqlite3 "$profile/titanfox.db" ".timeout 5000" "INSERT INTO apps(id, name, start_url, icon_png, created) VALUES(77, 'Essai', 'file://$profile/page.html', x'', 0)"
start --args --app=77
wait_for 15 others 1; check $? "l'application web s'ouvre en fenêtre ordinaire"
sleep 2
visible; check $? "avec la barre des menus, même si le navigateur est bord à bord ($("$profile/menus"))"
screencapture -x "$out/bord-application-avant.png"
osascript -e 'tell application "System Events" to keystroke "e" using {control down, command down}'
wait_for 10 full 2; check $? "⌃⌘E : elle passe bord à bord"
sleep 2
hidden; check $? "sans barre des menus ($("$profile/menus"))"
screencapture -x "$out/bord-application.png"
python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); s=s.get("settings", s); print(s["edge_apps"]); sys.exit(0 if len(s["edge_apps"])==1 and s["edge_to_edge"] else 1)' "$profile/settings.json"; check $? "son réglage est retenu"
# Pastille rouge : fermer l'application, pas le navigateur.
press 18 20
wait_for 8 full 1; check $? "la pastille rouge la ferme"
ready; check $? "le navigateur reste ouvert"
start --args --app=77
wait_for 15 full 2; check $? "rouverte, elle est bord à bord"
pkill -x titanfox; sleep 2
# Icônes du Dock qui grossissent sous la souris (machine d'essai seulement).
if [ -n "${CI:-}" ]; then
  defaults write com.apple.dock magnification -bool true
  defaults write com.apple.dock largesize -int 110
  killall Dock; sleep 3
fi
# Le Dock gardé : la fenêtre s'arrête à son bord, et passe devant la barre des
# menus tant qu'elle a le clavier.
python3 -c 'import json,sys; p=sys.argv[1]; s=json.load(open(p)); s.get("settings", s)["edge_keep_dock"]=True; json.dump(s, open(p, "w"))' "$profile/settings.json"
# Mesuré à chaque fois : le Dock rétrécit quand l'icône de TitanFox s'y ajoute.
dock() { "$profile/menus" dock; }
above_dock() { [ "$(state)" = "true ${screen%% *} $(( ${screen##* } - $(dock) ))" ]; }
level() { [ "$("$profile/menus" niveau)" "$1" 0 ]; }
start
wait_for 60 ready
sleep 2; [ "$(dock)" -gt 0 ]; check $? "le Dock est affiché ($(dock) points)"
wait_for 15 above_dock; check $? "Dock gardé : la fenêtre s'arrête à son bord ($(state))"
wait_for 8 level -gt; check $? "elle passe devant la barre des menus ($("$profile/menus" niveau))"
sleep 2; [ "$(dock)" -gt 0 ] && above_dock; check $? "le Dock reste affiché, la fenêtre à son bord ($(dock) points)"
screencapture -x "$out/bord-dock.png"
# Le Dock et la recherche de macOS sont sous la barre des menus : la fenêtre
# leur laisse la place, puis la reprend.
mouse() { "$profile/menus" souris "$1" "$2"; }
key() { "$profile/menus" touche "$@"; }
mouse $(( ${screen%% *} / 2 )) $(( ${screen##* } - 20 ))
wait_for 4 level -eq; check $? "souris sur le Dock : la fenêtre passe derrière ($("$profile/menus" niveau))"
sleep 1; screencapture -x "$out/bord-dock-souris.png"
mouse $(( ${screen%% *} / 2 )) 300
wait_for 4 level -gt; check $? "souris revenue dans la page : elle reprend sa place ($("$profile/menus" niveau))"
key 49 1048576
searching() { [ "$("$profile/menus" recherche)" = 1 ]; }
wait_for 8 searching; check $? "⌘Espace ouvre la recherche de macOS"
wait_for 4 level -eq; check $? "recherche ouverte : la fenêtre passe derrière ($("$profile/menus" niveau))"
sleep 1; screencapture -x "$out/bord-recherche.png"
key 53 0; closed() { ! searching; }; wait_for 5 closed || key 53 0
wait_for 6 level -gt; check $? "recherche fermée : elle reprend sa place ($("$profile/menus" niveau))"
key 55 1048576 bas; key 48 1048576; sleep 1
level -eq; check $? "⌘Tab : la fenêtre passe derrière ($("$profile/menus" niveau))"
screencapture -x "$out/bord-tab.png"
key 53 1048576; key 55 0 haut
wait_for 6 level -gt; check $? "⌘Tab refermé : elle reprend sa place ($("$profile/menus" niveau))"
open -a Finder; sleep 2
level -eq; check $? "une autre application n'est pas recouverte ($("$profile/menus" niveau))"
screencapture -x "$out/bord-dock-finder.png"
osascript -e "tell application \"$app\" to activate"
wait_for 8 level -gt; check $? "elle repasse devant la barre des menus"
call shortcut '{"name":"fullscreen"}' > /dev/null
wait_for 10 covers; check $? "F11 prend aussi la place du Dock ($(state))"
call shortcut '{"name":"fullscreen"}' > /dev/null
wait_for 10 above_dock; check $? "et la rend ($(state))"
sleep 1; wait_for 4 level -gt; check $? "après F11, elle est de nouveau devant la barre des menus ($("$profile/menus" niveau))"
sleep 1
press 58 20
left() { [ "$(state | cut -d' ' -f1)" = false ]; }
wait_for 10 left; check $? "la pastille verte reçoit le clic, là où sont les menus ($(state))"
wait_for 8 level -eq; check $? "la fenêtre reprend sa place ordinaire"
screencapture -x "$out/bord-dock-sortie.png"
pkill -x titanfox; sleep 1
tail -5 "$out/bord.log"
rm -rf "$profile"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
