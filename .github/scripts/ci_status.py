#!/usr/bin/env python3
"""Les tests de la publication ont-ils déjà été passés par la CI ?

Le workflow « Release » compile et publie le commit poussé sur main. Ce
commit est presque toujours la fusion de develop (`git merge --no-ff`) : son
arbre (le contenu des fichiers) est celui du commit de develop fusionné, que
le workflow « CI » vient de tester. Si une exécution réussie de « CI » existe
pour un commit au même arbre, rejouer les tests ne vérifie rien de plus.

Commits candidats : HEAD et ses parents dont l'arbre est celui de HEAD.
Sortie du pas (GITHUB_OUTPUT) : tested=true|false, et run=<adresse de
l'exécution> quand elle existe.

Prudence : en cas de doute (API indisponible, aucun candidat, CI en cours ou
en échec), tested=false et la publication lance les tests elle-même.

Essai local (sans jeton : tested=false) : python3 .github/scripts/ci_status.py
"""

import json
import os
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request

WORKFLOW = "ci.yml"


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.strip()


def output(**values):
    lines = "".join(f"{key}={value}\n" for key, value in values.items())
    target = os.environ.get("GITHUB_OUTPUT")
    if target:
        with open(target, "a", encoding="utf-8") as file:
            file.write(lines)
    sys.stdout.write(lines)


def candidates(head="HEAD"):
    """HEAD et ses parents de même arbre (fusion de develop dans main)."""
    tree = git("rev-parse", f"{head}^{{tree}}")
    commits = git("rev-list", "--parents", "-n", "1", head).split()
    found = [commits[0]]
    for parent in commits[1:]:
        if git("rev-parse", f"{parent}^{{tree}}") == tree:
            found.append(parent)
    return found


def successful_run(runs):
    """Première exécution terminée avec succès, sinon None."""
    for run in runs:
        if run.get("status") == "completed" and run.get("conclusion") == "success":
            return run
    return None


def ci_runs(sha):
    api = os.environ.get("GITHUB_API_URL", "https://api.github.com")
    repo = os.environ["GITHUB_REPOSITORY"]
    query = urllib.parse.urlencode({"head_sha": sha, "status": "success", "per_page": 20})
    request = urllib.request.Request(
        f"{api}/repos/{repo}/actions/workflows/{WORKFLOW}/runs?{query}",
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {os.environ['GITHUB_TOKEN']}",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response).get("workflow_runs", [])


def main():
    if not os.environ.get("GITHUB_TOKEN") or not os.environ.get("GITHUB_REPOSITORY"):
        print("Pas de jeton GitHub : les tests seront lancés.")
        output(tested="false")
        return
    try:
        for sha in candidates():
            run = successful_run(ci_runs(sha))
            if run:
                print(f"CI réussie pour {sha} (même arbre que la publication) : {run.get('html_url')}")
                output(tested="true", run=run.get("html_url", ""))
                return
            print(f"Aucune CI réussie pour {sha}.")
    except (OSError, urllib.error.URLError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"Vérification impossible ({error}) : les tests seront lancés.")
    output(tested="false")


if __name__ == "__main__":
    main()
