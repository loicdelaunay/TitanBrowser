#!/usr/bin/env python3
"""Version et notes de la publication automatique (workflow « Release »).

Numéro de version :
  - celui de shell/Cargo.toml s'il dépasse la dernière version publiée
    (étiquettes vX.Y.Z) : on choisit soi-même 0.5.0 en le changeant ici ;
  - sinon la dernière version publiée + 1 au dernier chiffre (0.4.1 → 0.4.2,
    0.5.0-beta.2 → 0.5.0-beta.3).

Notes de version :
  - la section « ## X.Y.Z — date » de CHANGELOG.md si elle existe ;
  - sinon la liste des commits depuis la version précédente, ajoutée en tête
    de CHANGELOG.md pour que l'exécutable l'embarque (le dépôt n'est pas
    modifié : seule la copie de la publication l'est).

Écrit dans le dossier donné (par défaut « release ») : CHANGELOG.md, notes.md
et version.txt. Sorties du pas (GITHUB_OUTPUT) : skip, version, tag,
prerelease, previous.

Essai local : python3 .github/scripts/release_info.py /tmp/release
"""

import datetime
import os
import re
import subprocess
import sys
from pathlib import Path

VERSION_RE = re.compile(r"v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?")


class Version:
    def __init__(self, text):
        match = VERSION_RE.fullmatch(text.strip())
        if not match:
            raise ValueError(f"version invalide : {text!r}")
        self.major, self.minor, self.patch = (int(match.group(i)) for i in (1, 2, 3))
        self.pre = match.group(4)

    def key(self):
        # Une préversion précède la version finale ; « beta.10 » suit « beta.2 ».
        if self.pre is None:
            pre = (1,)
        else:
            parts = tuple((0, int(p), "") if p.isdigit() else (1, 0, p) for p in self.pre.split("."))
            pre = (0, parts)
        return (self.major, self.minor, self.patch, pre)

    def next(self):
        if self.pre is None:
            return Version(f"{self.major}.{self.minor}.{self.patch + 1}")
        parts = self.pre.split(".")
        if parts[-1].isdigit():
            parts[-1] = str(int(parts[-1]) + 1)
        else:
            parts.append("1")
        return Version(f"{self.major}.{self.minor}.{self.patch}-{'.'.join(parts)}")

    def __str__(self):
        core = f"{self.major}.{self.minor}.{self.patch}"
        return f"{core}-{self.pre}" if self.pre else core


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def output(**values):
    lines = "".join(f"{key}={value}\n" for key, value in values.items())
    target = os.environ.get("GITHUB_OUTPUT")
    if target:
        with open(target, "a", encoding="utf-8") as file:
            file.write(lines)
    sys.stdout.write(lines)


def published_versions():
    versions = []
    for tag in git("tag", "--list", "v*").split():
        try:
            versions.append((Version(tag), tag))
        except ValueError:
            pass
    return sorted(versions, key=lambda item: item[0].key())


def declared_version():
    text = Path("shell/Cargo.toml").read_text(encoding="utf-8-sig")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        sys.exit("version introuvable dans shell/Cargo.toml")
    return Version(match.group(1))


def changelog_section(changelog, version):
    """Section de `version` dans CHANGELOG.md, sans son titre."""
    lines, found = [], False
    for line in changelog.splitlines():
        if line.startswith("## "):
            if found:
                break
            words = line[3:].split()
            try:
                found = bool(words) and Version(words[0]).key() == version.key()
            except ValueError:
                pass
        elif found:
            lines.append(line)
    return "\n".join(lines).strip() if found else None


def commit_subjects(previous_tag):
    span = [f"{previous_tag}..HEAD"] if previous_tag else ["-n", "30", "HEAD"]
    subjects = []
    for subject in git("log", "--no-merges", "--format=%s", *span).splitlines():
        subject = subject.strip()
        if subject and not subject.lower().startswith("merge "):
            subjects.append(subject)
    return subjects


def main():
    out_dir = Path(sys.argv[1] if len(sys.argv) > 1 else "release")

    # Ce commit a déjà sa version (workflow relancé) : rien à publier.
    already = [tag for tag in git("tag", "--points-at", "HEAD", "--list", "v*").split() if VERSION_RE.fullmatch(tag)]
    if already:
        print(f"Ce commit est déjà publié : {already[0]}")
        output(skip="true")
        return

    published = published_versions()
    latest, latest_tag = published[-1] if published else (None, None)
    declared = declared_version()
    if latest is None or declared.key() > latest.key():
        version = declared
    else:
        version = latest.next()

    changelog_path = Path("CHANGELOG.md")
    changelog = changelog_path.read_text(encoding="utf-8-sig")
    notes = changelog_section(changelog, version)
    if notes is None:
        subjects = commit_subjects(latest_tag) or ["Corrections et améliorations."]
        if len(subjects) == 1:
            summary = subjects[0]
        elif latest is not None:
            summary = f"{len(subjects)} changements depuis la version {latest}."
        else:
            summary = f"{len(subjects)} changements."
        bullets = "\n".join(f"- {subject}" for subject in subjects)
        notes = f"{summary}\n\n### Changements\n{bullets}"
        date = datetime.date.today().isoformat()
        section = f"## {version} — {date}\n\n{notes}\n\n"
        # En tête du journal, avant la première version.
        index = changelog.find("\n## ")
        changelog = changelog + "\n\n" + section if index < 0 else changelog[: index + 1] + section + changelog[index + 1 :]

    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "CHANGELOG.md").write_text(changelog, encoding="utf-8")
    (out_dir / "notes.md").write_text(notes + "\n", encoding="utf-8")
    (out_dir / "version.txt").write_text(f"{version}\n", encoding="utf-8")
    print(f"Version {version} (déclarée {declared}, dernière publiée {latest or 'aucune'})")
    print(notes)
    output(
        skip="false",
        version=version,
        tag=f"v{version}",
        prerelease=str(version.pre is not None).lower(),
        previous=latest_tag or "",
    )


if __name__ == "__main__":
    main()
