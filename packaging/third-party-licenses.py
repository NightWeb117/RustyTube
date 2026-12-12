#!/usr/bin/env python3
"""Writes THIRD_PARTY_LICENSES.txt: every Rust library built into RustyTube (Linux and
Windows), with its license text. Most of those licenses (MIT, BSD, Apache...) ask that
their text ships with the program, so the build scripts put this file in every package.

Run from the project folder after `cargo fetch`:  python3 packaging/third-party-licenses.py
"""
import collections
import glob
import json
import os
import re
import subprocess

SPDX_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "licenses")  # standard license texts

TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu"]
LICENSE_FILES = ("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE", "COPYRIGHT")


def packages():
    found = {}
    for target in TARGETS:
        out = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
            check=True, capture_output=True, text=True,
        ).stdout
        meta = json.loads(out)
        used = {n["id"] for n in meta["resolve"]["nodes"]}
        for p in meta["packages"]:
            if p["id"] in used and p["source"]:  # skip RustyTube itself
                found[(p["name"], p["version"])] = p
    return [found[k] for k in sorted(found)]


def license_texts(p):
    folder = os.path.dirname(p["manifest_path"])
    texts = []
    for f in sorted(glob.glob(os.path.join(folder, "*"))):
        name = os.path.basename(f).upper()
        if os.path.isfile(f) and name.startswith(LICENSE_FILES):
            with open(f, encoding="utf-8", errors="replace") as fh:
                texts.append((os.path.basename(f), fh.read().strip()))
    # Font licenses (egui's built-in fonts keep theirs in fonts/*.txt).
    for f in sorted(glob.glob(os.path.join(folder, "fonts", "*.txt"))):
        with open(f, encoding="utf-8", errors="replace") as fh:
            texts.append(("fonts/" + os.path.basename(f), fh.read().strip()))
    if p.get("license_file"):
        f = os.path.join(folder, p["license_file"])
        if os.path.isfile(f) and all(os.path.basename(f) != n for n, _ in texts):
            with open(f, encoding="utf-8", errors="replace") as fh:
                texts.append((os.path.basename(f), fh.read().strip()))
    return texts


def main():
    pkgs = packages()
    # Many libraries share the exact same license text: print each text once, listing who uses it.
    groups = collections.OrderedDict()
    missing = []
    for p in pkgs:
        texts = license_texts(p)
        if not any(not n.startswith("fonts/") for n, _ in texts):
            missing.append(p)
        for name, text in texts:
            groups.setdefault(text, []).append(f"{p['name']} {p['version']}")

    lines = [
        "Third-party licenses for the Rust libraries built into RustyTube",
        "================================================================",
        "",
        "RustyTube itself is GPL-3.0-or-later (see LICENSE). It is built with the libraries",
        "below, each under its own license. Programs that come with the Windows version",
        "(mpv, FFmpeg, Python, yt-dlp, Deno) are listed in THIRD_PARTY_NOTICES.md.",
        "",
        f"{len(pkgs)} libraries:",
        "",
    ]
    width = max(len(f"{p['name']} {p['version']}") for p in pkgs)
    for p in pkgs:
        lines.append(f"  {p['name'] + ' ' + p['version']:<{width}}  {p.get('license') or '(see text below)'}")
    # Libraries without a license file: their authors, plus the standard text of the license
    # they chose (for "A OR B" the first one, which RustyTube uses them under).
    standard = collections.OrderedDict()
    for p in missing:
        expr = (p.get("license") or "").replace("/", " OR ")
        ids = re.findall(r"[A-Za-z0-9.\-]+(?: WITH [A-Za-z0-9.\-]+)?", expr.split(" OR ")[0])
        ids = [i for i in ids if i not in ("AND", "OR")]
        authors = ", ".join(a.split(" <")[0] for a in p.get("authors") or []) or f"the {p['name']} authors"
        for i in ids:
            standard.setdefault(i, []).append(f"{p['name']} {p['version']} (Copyright (c) {authors})")
    for lic, users in standard.items():
        path = os.path.join(SPDX_DIR, lic.split(" WITH ")[0] + ".txt")
        with open(path, encoding="utf-8") as fh:
            text = fh.read().strip()
        groups.setdefault(text, []).extend(users)
    for text, users in groups.items():
        lines += ["", "-" * 78, "Used by: " + ", ".join(users), "-" * 78, "", text]
    with open("THIRD_PARTY_LICENSES.txt", "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    print(f"THIRD_PARTY_LICENSES.txt: {len(pkgs)} libraries, {len(groups)} different license texts, "
          f"{len(missing)} given the standard text of their license")


if __name__ == "__main__":
    main()
