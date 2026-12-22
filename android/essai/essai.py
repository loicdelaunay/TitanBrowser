#!/usr/bin/env python3
"""Essai de TitanFox sur un appareil ou un émulateur Android (adb).

    python3 android/essai/essai.py <apk> [dossier des captures]

Les tests ordinaires ne font pas tourner la vraie WebView. Ici l'application
est installée et ouvre de vraies pages : réseau local, site en http,
certificat refusé, adresse introuvable, redirection vers un site en http, et
page modifiée par un addon.
"""
import http.server
import re
import subprocess
import sys
import threading
import time
import xml.etree.ElementTree as ET
from pathlib import Path

APK = sys.argv[1]
OUT = Path(sys.argv[2] if len(sys.argv) > 2 else "essai-android")
PACKAGE = "io.github.loicdelaunay.titanfox.debug"
# L'ordinateur, vu de l'émulateur.
LOCAL = "http://10.0.2.2:8123"
CONTINUE = "Continuer quand même"


def adb(*args, check=True, **options):
    return subprocess.run(["adb", *args], check=check, capture_output=True, timeout=120, **options)


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/vers-http":
            self.send_response(302)
            self.send_header("Location", "http://example.org/")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        if self.path == "/redirection":
            # Comme les liens de Gemini : une page qui renvoie toute seule vers l'article.
            self.wfile.write(b"<!doctype html><title>Redirection</title><script>setTimeout(() => { location.href = '/article' }, 400)</script>")
            return
        self.wfile.write("<!doctype html><title>Essai</title><h1>Page locale affichée</h1>".encode())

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


def wait(text, seconds=45):
    """Attend un texte à l'écran ; renvoie tout ce qui s'y trouve."""
    end = time.time() + seconds
    seen = []
    while time.time() < end:
        seen = nodes()
        if find(text, seen):
            return seen
        # Fenêtres d'Android qui peuvent couvrir l'application (émulateur lent).
        for button in ("Wait", "Attendre"):
            if node := find(button, seen):
                adb("shell", "input", "tap", str(node[1]), str(node[2]))
        time.sleep(1.5)
    raise AssertionError(f"« {text} » absent de l'écran, qui montre : {[n[0][:60] for n in seen]}")


def tap(text):
    node = find(text, wait(text, 10))
    adb("shell", "input", "tap", str(node[1]), str(node[2]))


def open_url(url):
    adb("shell", "am", "start", "-W", "-a", "android.intent.action.VIEW", "-d", url, "-p", PACKAGE)


def absent(text):
    assert not find(text, nodes()), f"« {text} » ne devrait pas être à l'écran"


def local_network():
    open_url(f"{LOCAL}/ui/sessions/signin")
    wait("Page locale affichée")
    absent(CONTINUE)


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


def back_to_the_other_app(button):
    adb("shell", "am", "start", "-W", "-n", f"{PACKAGE}/io.github.loicdelaunay.titanfox.essai.CallerActivity", "-d", f"{LOCAL}/redirection")
    wait("Autre application")
    tap(button)
    wait("Page locale affichée")
    time.sleep(2)
    adb("shell", "input", "keyevent", "BACK")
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


def main():
    server = http.server.ThreadingHTTPServer(("0.0.0.0", 8123), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    adb("install", "-r", "-g", APK)
    install_addon()
    adb("logcat", "-c", check=False)
    failures = 0
    for step in (local_network, back_after_a_link, back_after_a_link_with_result, insecure_site, accepted_site_opens_again, redirect_to_http, bad_certificate, unknown_site, page_after_an_error, addon_changes_the_page):
        start = time.time()
        try:
            step()
            print(f"ok     {step.__name__} ({time.time() - start:.0f} s)", flush=True)
        except (AssertionError, subprocess.SubprocessError) as error:
            failures += 1
            print(f"ÉCHEC  {step.__name__} : {error}", flush=True)
            shot(f"echec-{step.__name__}")
            report(step.__name__)
    crashes = adb("logcat", "-d", "-b", "crash", check=False).stdout.decode("utf-8", "replace")
    if PACKAGE in crashes:
        failures += 1
        print("ÉCHEC  plantage de l'application :\n" + crashes[-6000:])
    sys.exit(1 if failures else 0)


main()
