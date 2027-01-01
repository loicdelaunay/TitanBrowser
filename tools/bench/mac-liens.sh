#!/usr/bin/env bash
# Essai sous un vrai macOS : TitanFox reçoit les liens des autres applications,
# qu'il soit fermé ou déjà ouvert, et figure parmi les navigateurs du système.
# Dans l'autre sens, une page ouvre une application (`claude://`…), avec
# l'accord de l'utilisateur. Puis l'icône des sites. Enfin, un téléchargement s'affiche sur le Dock.
# Utilisation : mac-liens.sh <TitanFox.app> <dossier des captures>
set -uo pipefail
app="$(cd "$1" && pwd)"
out="$2"
mkdir -p "$out"
data="$HOME/Library/Application Support/TitanFox"
if [ -e "$data" ]; then echo "profil déjà présent dans $data : essai annulé"; exit 1; fi
mkdir -p "$data"
echo '{"mcp_enabled": true, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "edge_prompt_done": true, "restore_session": false}' > "$data/settings.json"

site="$(mktemp -d)"
for page in froid chaud fichier; do echo "<!doctype html><meta charset=utf-8><title>Page $page</title><h1>Page $page</h1>" > "$site/$page.html"; done
# Une page qui rend la main à une application, comme après une connexion :
# par un script, par un cadre invisible et par une nouvelle fenêtre.
echo "<!doctype html><title>Retour</title><script>setTimeout(() => { location.href = 'titanfox-essai://script?code=1' }, 500)</script>" > "$site/script.html"
echo "<!doctype html><title>Cadre</title><iframe hidden src='titanfox-essai://cadre'></iframe>" > "$site/cadre.html"
echo "<!doctype html><title>Fenetre</title><script>setTimeout(() => window.open('titanfox-essai://fenetre'), 500)</script>" > "$site/fenetre.html"
echo "<!doctype html><title>Inconnue</title><script>location.href = 'titanfox-inconnu://rien'</script>" > "$site/inconnue.html"
# Fichier fabriqué par la page (comme Google Cloud Shell), et fichier réservé
# à qui a le cookie du site.
echo "<!doctype html><title>Export</title><script>setTimeout(() => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['fabrique'])); a.download = 'titanfox-export.json'; document.body.append(a); a.click(); }, 500)</script>" > "$site/export.html"
echo "<!doctype html><title>Reserve</title><script>document.cookie = 'session=ouverte; path=/'; setTimeout(() => { location.href = '/titanfox-reserve.bin' }, 500)</script>" > "$site/reserve.html"
echo "<!doctype html><title>Formulaire</title><form method=post action=/titanfox-reponse.csv><input name=mois value=mars></form><script>setTimeout(() => document.forms[0].submit(), 500)</script>" > "$site/formulaire.html"
# Icônes du site : annoncée (rouge), réservée à qui a le cookie (verte), puis
# changée par la page (bleue).
svg() { echo "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8' fill='$1'/></svg>"; }
svg '#ff0000' > "$site/rouge.svg"
echo "<!doctype html><title>Rouge</title><link rel=icon href=/rouge.svg><h1>Rouge" > "$site/rouge.html"
echo "<!doctype html><title>Vert</title><script>document.cookie = 'session=ouverte; path=/'</script><link rel='shortcut icon' type=image/svg+xml href=/titanfox-reserve.svg><h1>Vert" > "$site/vert.html"
echo "<!doctype html><title>Bleu</title><link rel=icon href=/rouge.svg><h1>Bleu</h1><script>setTimeout(() => { document.querySelector('link').href = \"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'%3E%3Crect width='8' height='8' fill='%230000ff'/%3E%3C/svg%3E\" }, 2000)</script>" > "$site/bleu.html"
cat > "$site/serveur.py" <<'PYTHON'
import base64
import http.server
class Site(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/titanfox-reserve.svg" and "session=ouverte" in (self.headers.get("Cookie") or ""):
            body = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8' fill='#00ff00'/></svg>"
            self.send_response(200)
            self.send_header("Content-Type", "image/svg+xml")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            return self.wfile.write(body)
        if self.path.startswith("/prive"):
            known = "Basic " + base64.b64encode("renard:terrier é".encode()).decode()
            if self.headers.get("Authorization") != known:
                body = b"<!doctype html><title>Refus</title>refus"
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="Terrier", charset="UTF-8"')
            elif self.path == "/prive.csv":
                body = b"prive"
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Disposition", 'attachment; filename="titanfox-prive.csv"')
            else:
                body = b"<!doctype html><title>Prive ouvert</title>ouvert"
                self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            return self.wfile.write(body)
        if not self.path.startswith("/titanfox-reserve.bin"):
            return super().do_GET()
        allowed = "session=ouverte" in (self.headers.get("Cookie") or "")
        body = b"reserve" if allowed else b"refuse"
        self.send_response(200 if allowed else 403)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", 'attachment; filename="titanfox-reserve.bin"')
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", 'attachment; filename="titanfox-reponse.csv"')
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
http.server.ThreadingHTTPServer(("127.0.0.1", 8123), Site).serve_forever()
PYTHON
(cd "$site" && exec python3 -u serveur.py) > "$out/serveur.log" 2>&1 &
server=$!
failures=0
check() { if [ "$2" = 0 ]; then echo "ok     $1"; else echo "ÉCHEC  $1"; failures=$((failures + 1)); fi; }
# Attend au plus $1 secondes que la commande réussisse.
wait_for() { local limit=$1; shift; for _ in $(seq "$limit"); do "$@" > /dev/null 2>&1 && return 0; sleep 1; done; return 1; }
asked() { grep -q "GET /$1.html" "$out/serveur.log"; }
# Titres et adresses des onglets, par le serveur MCP de TitanFox.
pages() {
  curl -s -m 10 -H "Authorization: Bearer $(cat "$data/mcp-token")" -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_pages","arguments":{}}}' http://127.0.0.1:47800/mcp
}
shown() { pages | grep -q "$1"; }

/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
cat > "$site/navigateurs.swift" <<'SWIFT'
import AppKit
for app in NSWorkspace.shared.urlsForApplications(toOpen: URL(string: "https://exemple.fr/")!) { print(app.path) }
SWIFT
swift "$site/navigateurs.swift" > "$out/navigateurs.txt" 2>&1
grep -q "TitanFox.app" "$out/navigateurs.txt"; check "macOS compte TitanFox parmi les navigateurs" $?

open -a "$app" "http://127.0.0.1:8123/froid.html"
wait_for 60 asked froid; check "fermé : le lien lance TitanFox et s'ouvre" $?
wait_for 20 shown "8123/froid.html"; check "fermé : le lien est dans un onglet" $?
screencapture -x "$out/froid.png"
open -a "$app" "http://127.0.0.1:8123/chaud.html"
wait_for 30 asked chaud; check "ouvert : le lien s'ouvre" $?
wait_for 20 shown "8123/chaud.html"; check "ouvert : le lien est dans un onglet" $?
open -a "$app" "$site/fichier.html"
wait_for 20 shown "fichier.html"; check "une page de l'ordinateur s'ouvre" $?
sleep 2
screencapture -x "$out/chaud.png"
pages > "$out/pages.json"; cat "$out/pages.json"; echo
[ "$(pages | grep -o "8123/froid.html" | wc -l | tr -d ' ')" = 1 ]; check "aucun lien ouvert deux fois" $?
[ "$(pgrep -x titanfox | wc -l | tr -d ' ')" = 1 ]; check "un seul TitanFox tourne" $?

# Application d'essai, qui note les liens reçus.
received="$site/recus.txt"; touch "$received"
# Rangée comme une vraie : macOS peut ignorer celles des dossiers temporaires.
mkdir -p "$HOME/Applications"
helper="$HOME/Applications/TitanFoxEssai.app"
osacompile -o "$helper" -e 'on open location lien' -e "do shell script \"echo \" & quoted form of lien & \" >> $received\"" -e 'end open location' -e 'on run' -e 'end run'
/usr/libexec/PlistBuddy -c "Add :CFBundleIdentifier string io.github.loicdelaunay.titanfox.essai" -c "Add :CFBundleURLTypes array" -c "Add :CFBundleURLTypes:0 dict" \
  -c "Add :CFBundleURLTypes:0:CFBundleURLName string essai" -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes array" \
  -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string titanfox-essai" "$helper/Contents/Info.plist"
codesign --force --sign - "$helper"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$helper"
cat > "$site/ouvre.swift" <<'SWIFT'
import AppKit
print(NSWorkspace.shared.urlForApplication(toOpen: URL(string: "titanfox-essai://")!)?.path ?? "aucune")
SWIFT
swiftc "$site/ouvre.swift" -o "$site/ouvre"
known() { "$site/ouvre" | grep -q TitanFoxEssai.app; }
wait_for 20 known; check "macOS connaît l'application d'essai" $?
got() { grep -q "$1" "$received"; }
base="http://127.0.0.1:8123"
permission() { sqlite3 "$data/titanfox.db" ".timeout 5000" "$1"; }

open -a "$app" "$base/script.html"
sleep 5
screencapture -x "$out/demande.png"
if got script; then check "sans accord, aucune application n'est lancée" 1; else check "sans accord, aucune application n'est lancée" 0; fi
# La réponse « Toujours », comme si l'utilisateur l'avait donnée.
permission "INSERT OR REPLACE INTO site_permissions (origin, kind, allow, updated) VALUES ('$base', 'app:titanfox-essai', 1, 1)"
open -a "$app" "$base/script.html?accord"
wait_for 20 got "titanfox-essai://script"; check "avec accord, la page ouvre l'application" $?
open -a "$app" "$base/cadre.html"
wait_for 20 got "titanfox-essai://cadre"; check "depuis un cadre invisible" $?
open -a "$app" "$base/fenetre.html"
wait_for 20 got "titanfox-essai://fenetre"; check "depuis une nouvelle fenêtre" $?
open -a "$app" "$base/inconnue.html"
sleep 4
screencapture -x "$out/inconnue.png"
cat "$received"

# Couleur du premier point de l'icône enregistrée pour le site.
icon() {
  sqlite3 "$data/titanfox.db" ".timeout 5000" "SELECT hex(png) FROM favicons WHERE host = '127.0.0.1'" | python3 -c '
import sys, zlib
png, at, data = bytes.fromhex(sys.stdin.read().strip()), 8, b""
while at < len(png):
    size = int.from_bytes(png[at:at + 4], "big")
    if png[at + 4:at + 8] == b"IDAT": data += png[at + 8:at + 8 + size]
    at += size + 12
print(zlib.decompress(data)[1:4].hex())' 2> /dev/null
}
colored() { [ "$(icon)" = "$1" ]; }
open -a "$app" "$base/rouge.html"
wait_for 20 colored ff0000; check "l'icône annoncée par le site est prise" $?
sleep 1
screencapture -x "$out/icone.png"
open -a "$app" "$base/vert.html"
wait_for 20 colored 00ff00; check "une icône réservée aux connectés aussi" $?
open -a "$app" "$base/bleu.html"
wait_for 20 colored 0000ff; check "l'icône changée par la page est suivie" $?
echo "icône : $(icon)"
sleep 1
screencapture -x "$out/icones.png"

# Site protégé par mot de passe (« htaccess ») : vraies frappes de clavier.
cat > "$site/taper.swift" <<'SWIFT'
import CoreGraphics
import Foundation
func press(_ code: CGKeyCode, _ text: [UniChar] = []) {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
        // Sans quoi une touche ⌘ d'avant compterait encore : ⌘Tab au lieu de Tab.
        event.flags = []
        if !text.isEmpty { event.keyboardSetUnicodeString(stringLength: text.count, unicodeString: text) }
        event.post(tap: .cghidEventTap)
        usleep(25_000)
    }
}
// Identifiant, tabulation, mot de passe, Entrée.
for letter in CommandLine.arguments[1].utf16 { press(0, [letter]) }
usleep(300_000)
press(48)
usleep(300_000)
for letter in CommandLine.arguments[2].utf16 { press(0, [letter]) }
usleep(300_000)
// « Se souvenir de ces identifiants » : la case suit le mot de passe.
if CommandLine.arguments.count > 3 { press(48); usleep(300_000); press(49); usleep(500_000) }
press(36)
// Le programme s'arrête : la dernière frappe doit d'abord être remise.
usleep(500_000)
SWIFT
swiftc "$site/taper.swift" -o "$site/taper"
open -a "$app" "$base/prive.html"
sleep 4; screencapture -x "$out/identifiants.png"
"$site/taper" renard faux
sleep 3; screencapture -x "$out/identifiants-refuses.png"
if shown "Prive ouvert"; then check "un mauvais mot de passe est refusé" 1; else check "un mauvais mot de passe est refusé" 0; fi
"$site/taper" renard "terrier é" garder
wait_for 20 shown "Prive ouvert"; check "le site protégé s'ouvre avec le bon" $?
open -a "$app" "$base/prive.csv"

holds() { [ "$(cat "$HOME/Downloads/$1" 2> /dev/null)" = "$2" ]; }
wait_for 20 holds titanfox-prive.csv prive; check "un fichier du site protégé se télécharge" $?
open -a "$app" "$base/export.html"
wait_for 20 holds titanfox-export.json fabrique; check "un fichier fabriqué par la page est enregistré" $?
open -a "$app" "$base/reserve.html"
wait_for 20 holds titanfox-reserve.bin reserve; check "un fichier réservé aux connectés est téléchargé" $?
open -a "$app" "$base/formulaire.html"
wait_for 20 holds titanfox-reponse.csv mois=mars; check "la réponse à un formulaire est enregistrée" $?
sleep 1
screencapture -x "$out/telechargements.png"
rm -f "$HOME/Downloads/"titanfox-export*.json "$HOME/Downloads/"titanfox-reserve*.bin "$HOME/Downloads/"titanfox-reponse*.csv "$HOME/Downloads/"titanfox-prive*.csv

# TitanFox relancé : WebKit a tout oublié, le coffre non.
pkill -x titanfox; sleep 3
if grep -aq "terrier é" "$data/"passwords*; then check "rien en clair dans le coffre" 1; else check "rien en clair dans le coffre" 0; fi
open -a "$app" "$base/prive.html?relance"
wait_for 40 shown "Prive ouvert"; check "relancé, TitanFox se connecte seul au site protégé" $?
screencapture -x "$out/identifiants-relance.png"

pkill -x titanfox
rm -rf "$helper"
kill "$server"
tail -40 "$data/logs/"*.log 2> /dev/null
cp "$data/logs/"*.log "$out/" 2> /dev/null
rm -rf "$data"
if [ "$failures" -gt 0 ]; then echo "$failures ÉCHEC(S)"; exit 1; fi
echo "Tout va bien."
