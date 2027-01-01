#!/usr/bin/env python3
"""Essai de TitanFox sur un appareil ou un émulateur Android (adb).

    python3 android/essai/essai.py <apk> [dossier des captures] [titanfox-sync]

Les tests ordinaires ne font pas tourner la vraie WebView. Ici l'application
est installée et ouvre de vraies pages : réseau local, site en http,
certificat refusé, adresse introuvable, redirection vers un site en http,
page modifiée par un addon ou par un script utilisateur, mot de passe
enregistré puis rempli, capture de page et notification d'un site. Avec l'exécutable du serveur de synchronisation,
essaie aussi l'optimisation réseau : un relais note ce que l'application demande.
"""
import base64
import http.client
import http.server
import json
import os
import re
import subprocess
import sys
import threading
import time
import xml.etree.ElementTree as ET
from pathlib import Path

APK = sys.argv[1]
OUT = Path(sys.argv[2] if len(sys.argv) > 2 else "essai-android")
SYNC = sys.argv[3] if len(sys.argv) > 3 else None
PACKAGE = "io.github.loicdelaunay.titanfox.debug"
# L'ordinateur, vu de l'émulateur.
LOCAL = "http://10.0.2.2:8123"
# Le même, par « adb reverse » : un site sûr pour Chromium, comme en https (notifications).
SECURE = "http://localhost:8123"
CONTINUE = "Continuer quand même"
PAGES = {
    "/connexion": """<!doctype html><title>Connexion</title><h1>Connexion</h1><h2>Rien</h2>
<form action="/bienvenue"><p><label for="u">Compte du terrier</label><br><input id="u" name="login" autocomplete="username">
<p><label for="p">Code du terrier</label><br><input id="p" name="mdp" type="password"><p><button>Entrer</button></form>
<script>setInterval(() => { document.querySelector('h2').textContent = u.value ? `${u.value} avec ${p.value.length} signes` : 'Rien'; }, 300);
document.querySelector('form').addEventListener('submit', () => { p.name = ''; });</script>""",
    "/bienvenue": "<!doctype html><title>Bienvenue</title><h1>Bienvenue au terrier</h1>",
    "/longue": """<!doctype html><title>Longue</title><meta name="viewport" content="width=device-width"><style>body{margin:0}nav{position:fixed;top:0;background:#fc0;width:100%}
section{height:90vh;font-size:40px;padding-top:40px}section:nth-child(odd){background:#cde}</style><nav>Barre fixe</nav>
<script>for (let i = 1; i <= 6; i++) document.write(`<section>Partie ${i}</section>`)</script>""",
    "/notification": """<!doctype html><title>Notification</title><h1>Pas encore</h1><button style="font-size:30px">Prévenir</button>
<script>document.querySelector('button').onclick = async () => {
  const answer = await Notification.requestPermission();
  const note = new Notification('Message du terrier', { body: 'Bonjour', tag: 'essai' });
  note.onshow = () => { document.querySelector('h1').textContent = `Notification ${answer}`; };
  note.onclick = () => { document.querySelector('h1').textContent = 'Notification touchée'; };
};</script>""",
}
USER_SCRIPT = """// ==UserScript==
// @name        Script du terrier
// @version     1.0
// @author      Renard
// @match       http://localhost/script*
// @grant       GM_getValue
// @grant       GM_setValue
// ==/UserScript==
const visits = GM_getValue('visites', 0) + 1;
GM_setValue('visites', visits);
document.querySelector('h1').textContent = `Script actif, visite ${visits}`;
"""
# Relais entre l'application et le serveur de synchronisation, et ce qu'il a vu passer.
RELAY = 8124
SYNC_PORT = 8125
asked = []
relay_delay = 0.0
IMAGES = "https://raw.githubusercontent.com/loicdelaunay/TitanBrowser/main/"
PICTURES = [IMAGES + name for name in ("shell/assets/macos/TitanFox-1024.png", "docs/screenshots/panneau-telephone.webp", "docs/screenshots/cote-a-cote.webp")]
AD = "https://securepubads.g.doubleclick.net/tag/essai.png"
COUNT = """<script>
const start = Date.now();
const count = () => {
  const shown = [...document.querySelectorAll('.photo')].filter((image) => image.complete && image.naturalWidth > 0);
  document.querySelector('h1').textContent = `${shown.length} photos affichées`;
};
setInterval(count, 500);
</script>"""


def adb(*args, check=True, **options):
    return subprocess.run(["adb", *args], check=check, capture_output=True, timeout=120, **options)


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/vers-http":
            self.send_response(302)
            self.send_header("Location", "http://example.org/")
            self.end_headers()
            return
        if self.path == "/script.js":
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript")
            self.end_headers()
            self.wfile.write(b"document.querySelector('h2').textContent = Date.now() - start < 6000 ? 'Script rapide' : `Script lent ${Date.now() - start}`;")
            return
        if self.path.partition("?")[0] == "/prive" and self.headers.get("Authorization") != "Basic " + base64.b64encode(b"renard:terrier").decode():
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="Terrier"')
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write("<!doctype html><h1>Accès refusé</h1>".encode())
            return
        if self.path == "/essai.user.js":
            self.send_response(200)
            self.send_header("Content-Type", "text/javascript; charset=utf-8")
            self.end_headers()
            self.wfile.write(USER_SCRIPT.encode())
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        if page := PAGES.get(self.path.partition("?")[0]):
            self.wfile.write(page.encode())
            return
        if self.path.partition("?")[0] == "/prive":
            self.wfile.write("<!doctype html><title>Privé</title><h1>Espace privé ouvert</h1>".encode())
            return
        if self.path.startswith("/images"):
            photos = "".join(f'<img class="photo" width="110" src="{url}">' for url in PICTURES)
            self.wfile.write(f'<!doctype html><title>Images</title><h1>Images</h1>{photos}<img src="{AD}"><img src="/image-locale">{COUNT}'.encode())
            return
        if self.path.startswith("/lentes"):
            photos = "".join(f'<img class="photo" width="40" src="{PICTURES[1]}?n={n}&{self.path.partition('?')[2]}">' for n in range(40))
            self.wfile.write(f'<!doctype html><title>Lentes</title><h1>Images</h1><h2>Script attendu</h2>{photos}{COUNT}<script src="/script.js" defer></script>'.encode())
            return
        if self.path == "/redirection":
            # Comme les liens de Gemini : une page qui renvoie toute seule vers l'article.
            self.wfile.write(b"<!doctype html><title>Redirection</title><script>setTimeout(() => { location.href = '/article' }, 400)</script>")
            return
        self.wfile.write("<!doctype html><title>Essai</title><h1>Page locale affichée</h1>".encode())

    def log_message(self, *_):
        pass


class Relay(http.server.BaseHTTPRequestHandler):
    """Entre l'application et le vrai serveur : note les demandes d'optimisation."""

    def forward(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        optimize = self.path == "/api/v1/optimize"
        if optimize:
            time.sleep(relay_delay)
        connection = http.client.HTTPConnection("127.0.0.1", SYNC_PORT, timeout=60)
        headers = {name: value for name, value in self.headers.items() if name.lower() in ("authorization", "content-type")}
        try:
            connection.request(self.command, self.path, body or None, headers)
            reply = connection.getresponse()
            content = reply.read()
        except OSError:
            # Serveur éteint : la connexion se coupe, sans réponse.
            self.close_connection = True
            return
        if optimize:
            asked.append({**json.loads(body), "status": reply.status, "received": len(content), "cookie": self.headers.get("Cookie")})
        self.send_response(reply.status)
        for name in ("Content-Type", "X-TitanFox-Direct"):
            if value := reply.getheader(name):
                self.send_header(name, value)
        if reply.status != 204:
            self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = forward

    def log_message(self, *_):
        pass


def nodes():
    """Textes à l'écran (interface et page) et leur milieu."""
    # Effacé d'abord : si l'écran bouge sans cesse, la copie échoue et l'ancienne tromperait.
    adb("shell", "rm", "-f", "/sdcard/ecran.xml", check=False)
    adb("shell", "uiautomator", "dump", "/sdcard/ecran.xml", check=False)
    raw = adb("exec-out", "cat", "/sdcard/ecran.xml", check=False).stdout.decode("utf-8", "replace")
    try:
        tree = ET.fromstring(raw[raw.index("<?xml") :])
    except (ValueError, ET.ParseError):
        return []
    found = []
    for node in tree.iter("node"):
        bounds = [int(v) for v in re.findall(r"-?\d+", node.get("bounds", ""))]
        text = node.get("text") or node.get("content-desc")
        if text and len(bounds) == 4:
            found.append((text, (bounds[0] + bounds[2]) // 2, (bounds[1] + bounds[3]) // 2))
    return found


def find(text, seen):
    return next((node for node in seen if text.lower() in node[0].lower()), None)


def close_system_dialog(seen):
    """Ferme « … ne répond pas » (émulateur lent), qui couvre l'application et reçoit ses touches."""
    node = next((node for node in seen if node[0] in ("Wait", "Attendre")), None)
    if node:
        adb("shell", "input", "tap", str(node[1]), str(node[2]))
    return node is not None


def press_back():
    """Touche Retour, une fois sûr que c'est l'application qui la recevra."""
    end = time.time() + 30
    while time.time() < end and close_system_dialog(nodes()):
        time.sleep(1.5)
    adb("shell", "input", "keyevent", "BACK")


def wait(text, seconds=45):
    """Attend un texte à l'écran ; renvoie tout ce qui s'y trouve."""
    end = time.time() + seconds
    seen = []
    while time.time() < end:
        seen = nodes()
        if find(text, seen):
            return seen
        close_system_dialog(seen)
        time.sleep(1.5)
    raise AssertionError(f"« {text} » absent de l'écran, qui montre : {[n[0][:60] for n in seen]}")


def visit(url, text, seconds=25):
    """Ouvre une page et attend son texte. L'outil qui lit l'écran rate parfois une page pourtant affichée : rouverte une fois."""
    open_url(url)
    try:
        return wait(text, seconds)
    except AssertionError:
        print(f"       « {text} » non lu, page rouverte", flush=True)
        open_url(url)
        return wait(text, seconds)


def tap_exact(text, seconds=10):
    """Touche ce texte précis (« Enregistrer », pas « Enregistrer le mot de passe ? »)."""
    end = time.time() + seconds
    while True:
        seen = nodes()
        if node := next((node for node in seen if node[0] == text), None):
            break
        assert time.time() < end, f"« {text} » absent de l'écran, qui montre : {[n[0][:60] for n in seen]}"
        time.sleep(1)
    adb("shell", "input", "tap", str(node[1]), str(node[2]))


def tap(text):
    node = find(text, wait(text, 10))
    adb("shell", "input", "tap", str(node[1]), str(node[2]))


def fill(field, text):
    """Écrit dans un champ, une fois qu'il a le clavier : plus tôt, les lettres se perdent."""
    tap_exact(field)
    time.sleep(2)
    adb("shell", "input", "text", text)
    time.sleep(1)


def open_url(url):
    # Le renvoi se perd quand adb se reconnecte.
    if url.startswith(SECURE):
        adb("reverse", "tcp:8123", "tcp:8123")
    adb("shell", "am", "start", "-W", "-a", "android.intent.action.VIEW", "-d", url, "-p", PACKAGE)


def absent(text):
    assert not find(text, nodes()), f"« {text} » ne devrait pas être à l'écran"


def local_network():
    open_url(f"{LOCAL}/ui/sessions/signin")
    wait("Page locale affichée")
    absent(CONTINUE)


def password_protected_site():
    """Identifiants demandés par le serveur (« htaccess ») : refusés, puis acceptés ; annulé, la page de refus."""
    open_url(f"{LOCAL}/prive")
    wait("Connexion à")
    wait("Terrier", 5)
    shot("identifiants")
    for password in ("faux", "terrier"):
        # Les champs, pas les messages qui en parlent.
        fill("Identifiant", "renard")
        fill("Mot de passe", password)
        tap("Se connecter")
        if password == "faux":
            wait("mot de passe refusé")
    wait("Espace privé ouvert")


def remembered_login():
    """Le moteur a tout oublié, pas TitanFox : sans https, il propose les identifiants ; un toucher suffit."""
    adb("shell", "am", "force-stop", PACKAGE)
    time.sleep(1)
    open_url(f"{LOCAL}/prive?garder")
    wait("Connexion à", 60)
    fill("Identifiant", "renard")
    fill("Mot de passe", "terrier")
    tap("Se souvenir de ces identifiants")
    time.sleep(1)
    shot("identifiants-case")
    tap("Se connecter")
    wait("Espace privé ouvert")
    time.sleep(2)
    adb("shell", "am", "force-stop", PACKAGE)
    time.sleep(1)
    open_url(f"{LOCAL}/prive?retour")
    wait("Connexion à", 60)
    wait("renard", 5)
    shot("identifiants-proposes")
    tap("Se connecter")
    wait("Espace privé ouvert")


def login_stays_with_its_tab():
    """Une page ouverte par une autre application n'est pas cachée par la question d'un autre onglet.

    Avant la connexion : le moteur retient ensuite les identifiants.
    """
    open_url(f"{LOCAL}/prive?autre")
    wait("Connexion à")
    open_url(f"{LOCAL}/ui/sessions/signin")
    wait("Page locale affichée")
    absent("Connexion à")


def insecure_site():
    open_url("http://example.com/")
    wait("Ce site n'est pas sécurisé")
    shot("http-avertissement")
    absent("Example Domain")
    tap(CONTINUE)
    wait("Example Domain")
    absent(CONTINUE)


def accepted_site_opens_again():
    open_url("http://example.com/?encore")
    wait("Example Domain")
    absent(CONTINUE)


def redirect_to_http():
    open_url(f"{LOCAL}/vers-http")
    wait("Ce site n'est pas sécurisé")


def bad_certificate():
    open_url("https://self-signed.badssl.com/")
    wait("Connexion non fiable")
    shot("certificat")
    tap(CONTINUE)
    # Texte de la page elle-même, une fois l'avertissement parti.
    end = time.time() + 45
    while time.time() < end and find("Connexion non fiable", nodes()):
        time.sleep(1)
    absent("Connexion non fiable")
    wait("self-signed")


def unknown_site():
    open_url("https://nom-qui-n-existe-pas.invalid/")
    wait("Site introuvable")
    absent(CONTINUE)
    shot("introuvable")
    tap("Retour")
    time.sleep(3)
    absent("Site introuvable")


def install_addon():
    """Addon posé dans les données de l'application (APK de test), comme s'il avait été installé."""
    files = {
        "addon.json": '{"id":"essai","name":"Essai","version":"1","pages":[{"matches":["http://10.0.2.2/addon*"],"js":["a.js"]}]}',
        "a.js": """(async () => {
  const early = document.readyState;
  await titan.storage.set('vu', 'gardé');
  const kept = await titan.storage.get('vu');
  await titan.dom.ready();
  document.querySelector('h1').textContent = ['Addon', titan.platform, early, kept].join(' ');
})();""",
    }
    folder = "files/profile/addons/essai"
    adb("shell", "run-as", PACKAGE, "mkdir", "-p", folder)
    for name, text in files.items():
        subprocess.run(["adb", "shell", f"run-as {PACKAGE} sh -c 'cat > {folder}/{name}'"], input=text.encode(), check=True, timeout=60)


def addon_changes_the_page():
    open_url(f"{LOCAL}/addon")
    wait("Addon android loading gardé")
    shot("addon")


def password_saved_then_filled():
    """Connexion, « Enregistrer », puis retour : l'identifiant est proposé et rempli au toucher."""
    open_url(f"{SECURE}/connexion")
    seen = wait("Compte du terrier")
    time.sleep(3)
    # Téléphone qui a déjà un gestionnaire : TitanFox demande qui s'en charge.
    if find("Utiliser TitanFox", nodes()):
        tap("Utiliser TitanFox")
        time.sleep(2)
        open_url(f"{SECURE}/connexion?choisi")
        seen = wait("Compte du terrier")
    assert not find("TitanFox · localhost", seen), "liste ouverte sans avoir touché le champ"
    fill("Compte du terrier", "renard")
    fill("Code du terrier", "terrier")
    wait("renard avec 7 signes", 15)
    tap_exact("Entrer")
    wait("Bienvenue au terrier")
    wait("Enregistrer le mot de passe", 20)
    shot("mot-de-passe-enregistrer")
    time.sleep(1)
    tap_exact("Enregistrer")
    wait("Mot de passe enregistré", 15)
    open_url(f"{SECURE}/connexion?encore")
    wait("Rien")
    tap("Compte du terrier")
    wait("TitanFox · localhost", 15)
    shot("mot-de-passe-liste")
    # Un geste dans la demi-seconde qui suit l'ouverture ne compte pas.
    time.sleep(1)
    tap_exact("renard")
    wait("renard avec 7 signes", 15)


def page_captured():
    """Toute une page, plus haute que l'écran : l'image du presse-papiers est à sa taille."""
    open_url(f"{SECURE}/longue")
    wait("Partie 1")
    time.sleep(1)
    tap_exact("Menu")
    tap("Capturer la page")
    tap("Toute la page")
    wait("Capture copiée", 60)
    shot("capture-apercu")
    name = adb("shell", "run-as", PACKAGE, "ls", "-t", "cache/captures").stdout.decode().split()[0]
    image = adb("exec-out", "run-as", PACKAGE, "cat", f"cache/captures/{name}").stdout
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "capture-page.png").write_bytes(image)
    assert image.startswith(b"\x89PNG"), image[:40]
    width, height = int.from_bytes(image[16:20], "big"), int.from_bytes(image[20:24], "big")
    print(f"       {width} × {height}", flush=True)
    # Six parties de 90 % de l'écran, à la largeur de l'écran.
    assert width >= 700 and height > 4 * width, f"image de {width} × {height}"
    wait("Partie 1", 15)


def site_notification():
    """Accord demandé, notification affichée ; la toucher ramène à la page, qui l'apprend."""
    open_url(f"{SECURE}/notification")
    wait("Pas encore")
    tap_exact("Prévenir")
    wait("les notifications", 15)
    shot("notification-accord")
    tap_exact("Autoriser")
    wait("Notification granted", 20)
    shown = adb("shell", "dumpsys", "notification", "--noredact").stdout.decode("utf-8", "replace")
    assert "Message du terrier" in shown, "notification absente"
    adb("shell", "input", "keyevent", "HOME")
    time.sleep(1)
    adb("shell", "cmd", "statusbar", "expand-notifications")
    wait("Message du terrier", 20)
    shot("notification")
    tap("Message du terrier")
    wait("Notification touchée", 20)


def user_script_installed():
    """Une adresse en .user.js montre le script ; accepté, il agit et garde ses données."""
    open_url(f"{SECURE}/essai.user.js")
    seen = wait("Installer ce script")
    assert find("localhost/script", seen) and find("Renard", seen), "sites ou auteur absents"
    shot("script-utilisateur")
    tap_exact("Installer")
    # Le message ne reste que quelques secondes : l'émulateur, s'il rame, le
    # manque. Ce sont les visites qui prouvent que le script est là.
    try:
        wait("Script du terrier 1.0", 12)
    except AssertionError:
        print("       message d'installation non vu", flush=True)
    visits = []
    for turn in (1, 2):
        seen = visit(f"{SECURE}/script?{turn}", "Script actif, visite")
        visits.append(int(re.search(r"visite (\d+)", find("Script actif", seen)[0]).group(1)))
    assert visits[1] > visits[0] >= 1, f"données du script perdues : {visits}"


def sync_account():
    adb("shell", "am", "start", "-W", "-n", f"{PACKAGE}/io.github.loicdelaunay.titanfox.essai.AccountActivity", "-d", f"http://10.0.2.2:{RELAY}")
    wait("Compte prêt", 60)
    adb("shell", "input", "keyevent", "BACK")


def optimized_images():
    open_url(f"{LOCAL}/images")
    wait("3 photos affichées")
    shot("optimisation")
    served = [request for request in asked if request["status"] == 200]
    assert sorted(request["url"] for request in served) == sorted(PICTURES), f"demandes : {asked}"
    assert len(asked) == len(served), f"ni la publicité ni l'image locale ne devaient être demandées : {asked}"
    assert not any(request["cookie"] for request in asked), "cookie envoyé au serveur"
    print(f"       {sum(request['received'] for request in served) // 1024} Ko reçus", flush=True)


def many_slow_images():
    """Beaucoup d'images qui attendent : le reste de la page, et la suivante, passent quand même."""
    global relay_delay
    relay_delay = 3.0
    # Première page : l'application découvre que le serveur est devenu lent.
    open_url(f"{LOCAL}/lentes?decouverte")
    wait("40 photos affichées", 90)
    print(f"       {next((text for text, *_ in nodes() if text.startswith('Script')), '?')}", flush=True)
    asked.clear()
    open_url(f"{LOCAL}/lentes?connue")
    wait("Script rapide")
    wait("40 photos affichées", 90)
    print(f"       {sum('?n=' in request['url'] for request in asked)} des 40 images demandées au serveur", flush=True)
    open_url(f"{LOCAL}/lentes?quittee")
    time.sleep(1)
    start = time.time()
    open_url(f"{LOCAL}/apres-lentes")
    wait("Page locale affichée", 30)
    print(f"       page suivante après {time.time() - start:.0f} s", flush=True)
    relay_delay = 0.0


def without_the_server():
    sync_server.terminate()
    sync_server.wait(20)
    open_url(f"{LOCAL}/images?eteint")
    wait("3 photos affichées")


def back_to_the_other_app(button):
    adb("shell", "am", "start", "-W", "-n", f"{PACKAGE}/io.github.loicdelaunay.titanfox.essai.CallerActivity", "-d", f"{LOCAL}/redirection")
    wait("Autre application")
    tap(button)
    wait("Page locale affichée")
    time.sleep(2)
    press_back()
    # Elle revient, et elle reste.
    wait("Autre application", 15)
    time.sleep(3)
    wait("Autre application", 5)
    absent("Page locale affichée")
    # Rouverte plus tard, c'est toujours elle, pas TitanFox.
    adb("shell", "input", "keyevent", "HOME")
    time.sleep(1)
    adb("shell", "am", "start", "-n", f"{PACKAGE}/io.github.loicdelaunay.titanfox.essai.CallerActivity", "-f", "0x20000000")
    wait("Autre application", 15)
    absent("Page locale affichée")
    adb("shell", "input", "keyevent", "BACK")


def back_after_a_link():
    back_to_the_other_app("Ouvrir simplement")


def back_after_a_link_with_result():
    back_to_the_other_app("Ouvrir et attendre")


def page_after_an_error():
    open_url(f"{LOCAL}/apres")
    wait("Page locale affichée")
    absent("Site introuvable")


def status_bar_visible():
    windows = adb("shell", "dumpsys", "window", check=False).stdout.decode("utf-8", "replace")
    states = re.findall(r"[tT]ype=statusBars[^\n]*?[vV]isible=(true|false)", windows)
    assert states, "état de la barre d'état introuvable"
    return states[0] == "true"


def status_bar(visible, seconds=10):
    end = time.time() + seconds
    while time.time() < end:
        if status_bar_visible() == visible:
            return
        time.sleep(1)
    raise AssertionError(f"barre d'état {'absente' if visible else 'encore là'}")


def proposal():
    """La proposition attend que l'avis de mise à jour soit fermé (l'application d'essai se croit ancienne)."""
    open_url(f"{LOCAL}/")
    try:
        wait("Plus tard", 25)
    except AssertionError:
        pass
    else:
        # Une fois la mise à jour téléchargée, « Installer » prend sa place.
        try:
            wait("Installer", 40)
        except AssertionError:
            pass
        time.sleep(1)
        tap("Plus tard")
    wait("Nouveau : bord à bord", 20)


def cutout(name):
    """Découpe de caméra simulée par Android : « tall » au centre, « hole » dans le coin gauche."""
    for other in ("tall", "hole"):
        adb("shell", "cmd", "overlay", "enable" if other == name else "disable", f"com.android.internal.display.cutout.emulation.{other}", check=False)
    time.sleep(4)


def bar_position(label):
    node = next((node for node in nodes() if node[0] == label), None)
    assert node and node[2] < 200, f"« {label} » n'est pas en haut de l'écran : {node}"
    return node[1]


def edge_to_edge():
    """La proposition, puis la barre de TitanFox autour de la caméra (découpe simulée par Android)."""
    cutout("tall")
    proposal()
    status_bar(True)
    shot("bord-proposition")
    tap("Essayer")
    status_bar(False)
    time.sleep(2)
    shot("bord-a-bord")
    # De part et d'autre de la caméra (écran de 1080 points).
    assert bar_position("Bloqueur et mode sombre de ce site") < 540 < bar_position("Menu"), "la barre n'est pas coupée par la caméra"
    # Un menu est une fenêtre à part : la barre d'état ne doit pas revenir.
    tap("Menu")
    wait("Réglages", 10)
    time.sleep(1)
    shot("bord-menu")
    status_bar(False)
    press_back()
    # Une autre application, puis retour.
    adb("shell", "am", "start", "-W", "-a", "android.settings.SETTINGS")
    status_bar(True)
    open_url(f"{LOCAL}/")
    wait("Page locale affichée")
    status_bar(False)
    absent("Nouveau : bord à bord")
    shot("bord-retour")
    # Caméra dans le coin : toute la barre à sa droite.
    cutout("hole")
    status_bar(False)
    bar_position("Menu")
    shot("bord-coin")
    cutout(None)


def declined():
    """« Non merci » : la barre d'état reste, et la question ne revient pas."""
    proposal()
    tap("Non merci")
    time.sleep(1)
    absent("Nouveau : bord à bord")
    status_bar(True)


def report(name):
    """Où en est l'application : fenêtres, journal, et ce que fait son fil principal."""
    def shell(command):
        return adb("shell", command, check=False).stdout.decode("utf-8", "replace")

    adb("root", check=False)
    adb("wait-for-device", check=False)
    pid = shell(f"pidof {PACKAGE}").strip()
    shell(f"kill -3 {pid}")
    time.sleep(3)
    trace = shell("cat $(ls -t /data/anr/* | head -1)")
    main_thread = trace[trace.find('"main"') :][:5000]
    parts = {
        "processeur": shell("top -b -n 1 -m 12"),
        "fil principal": main_thread,
        "activités": "\n".join(line for line in shell("dumpsys activity activities").splitlines() if re.search(r"ResumedActivity|\* Task|Hist|topResumed", line)),
        "journal": shell(f"logcat -d --pid={pid} -t 200"),
    }
    OUT.mkdir(parents=True, exist_ok=True)
    text = "\n\n".join(f"===== {title}\n{body}" for title, body in parts.items())
    (OUT / f"echec-{name}.txt").write_text(text)
    print(text[:9000], flush=True)


def shot(name):
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.png").write_bytes(adb("exec-out", "screencap", "-p").stdout)


def start_sync_server():
    """Le vrai serveur, avec une base neuve."""
    home = OUT / "serveur"
    home.mkdir(parents=True, exist_ok=True)
    config = home / "titanfox-sync.json"
    config.write_text(json.dumps({"urls": [f"http://127.0.0.1:{SYNC_PORT}"], "registration": "open", "optimize": {"mode": "on"}}))
    Path(SYNC).chmod(0o755)
    process = subprocess.Popen([str(Path(SYNC).resolve()), "--config", str(config.resolve())])
    threading.Thread(target=http.server.ThreadingHTTPServer(("0.0.0.0", RELAY), Relay).serve_forever, daemon=True).start()
    return process


sync_server = None


def run(steps):
    """Lance les étapes l'une après l'autre ; renvoie le nombre d'échecs."""
    failures = 0
    for step in steps:
        start = time.time()
        try:
            step()
            print(f"ok     {step.__name__} ({time.time() - start:.0f} s)", flush=True)
        except (AssertionError, subprocess.SubprocessError) as error:
            failures += 1
            print(f"ÉCHEC  {step.__name__} : {error}", flush=True)
            shot(f"echec-{step.__name__}")
            report(step.__name__)
    return failures


def troubles():
    """Plantages et blocages de TitanFox pendant l'essai, dits par le système."""
    crashes = adb("logcat", "-d", "-b", "crash", check=False).stdout.decode("utf-8", "replace")
    if PACKAGE in crashes:
        print("ÉCHEC  plantage de l'application :\n" + crashes[-6000:])
    log = adb("logcat", "-d", "-s", "ActivityManager:E", check=False).stdout.decode("utf-8", "replace")
    frozen = [line for line in log.splitlines() if f"ANR in {PACKAGE}" in line]
    if frozen:
        print("ÉCHEC  l'application ne répondait plus :\n" + "\n".join(frozen))
    return (PACKAGE in crashes) + bool(frozen)


def main():
    global sync_server
    server = http.server.ThreadingHTTPServer(("0.0.0.0", 8123), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    adb("install", "-r", "-g", APK)
    adb("reverse", "tcp:8123", "tcp:8123")
    adb("logcat", "-c", check=False)
    # L'écran d'accueil de l'émulateur se bloque parfois, et Android le dit
    # par-dessus tout. TitanFox, lui, est surveillé dans le journal (`troubles`).
    adb("shell", "settings", "put", "global", "hide_error_dialogs", "1")
    if os.environ.get("ETAPE"):
        sys.exit(1 if run([globals()[name] for name in os.environ["ETAPE"].split(",")]) + troubles() else 0)
    install_addon()
    optimize_steps = ()
    if SYNC:
        sync_server = start_sync_server()
        optimize_steps = (sync_account, optimized_images, many_slow_images, without_the_server)
    failures = run((declined, local_network, login_stays_with_its_tab, password_protected_site, back_after_a_link, back_after_a_link_with_result, insecure_site, accepted_site_opens_again, redirect_to_http, bad_certificate, unknown_site, page_after_an_error, addon_changes_the_page, user_script_installed, password_saved_then_filled, page_captured, site_notification, remembered_login, *optimize_steps))
    # Application neuve : la proposition revient, acceptée cette fois.
    adb("uninstall", PACKAGE)
    adb("install", "-g", APK)
    failures += run((edge_to_edge,))
    failures += troubles()
    sys.exit(1 if failures else 0)


main()
