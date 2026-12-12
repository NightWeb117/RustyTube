#!/usr/bin/env python3
"""Checks every theme in themes/ the same way RustyTube does, so only themes that work
(and are readable) get merged. Run: python3 .github/scripts/validate_themes.py"""
import json
import pathlib
import re
import sys

ANIMATIONS = ["Aurora", "Synthwave", "Rusty Embers", "Starry Night", "SCP Containment", "Digital Rain",
              "Ocean Deep", "Snowfall", "Lava Lamp", "Thunderstorm"]
BUILT_IN = ["Dark", "Light", "Follow system (KDE)", "Breeze Dark", "Breeze Light", "CachyOS", "Arch",
            "Adwaita Dark", "Catppuccin Mocha", "Catppuccin Latte", "Nord", "Dracula", "Gruvbox", "Tokyo Night",
            "Solarized Dark", "Solarized Light", "Classic YouTube"] + ANIMATIONS
KEYS = {"name", "author", "description", "style", "animation", "colors"}
COLORS = ["background", "surface", "text", "subtext", "accent", "link"]


def lum(c):
    def ch(v):
        v /= 255
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4
    return 0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])


def contrast(a, b):
    x, y = lum(a), lum(b)
    return (max(x, y) + 0.05) / (min(x, y) + 0.05)


def check(path):
    problems = []
    if not re.fullmatch(r"[a-z0-9_-]+\.json", path.name):
        problems.append("file name: use only lowercase letters, numbers and - (like cherry-blossom.json)")
    if path.stat().st_size > 8192:
        return ["the file is bigger than 8 KB"]
    try:
        t = json.loads(path.read_text(encoding="utf-8"))
    except Exception as e:
        return [f"not valid JSON: {e}"]
    if not isinstance(t, dict):
        return ["the file must be one JSON object"]
    extra = set(t) - KEYS
    if extra:
        problems.append(f"unknown fields: {', '.join(sorted(extra))}")
    name = t.get("name")
    if not isinstance(name, str) or not name.strip():
        problems.append("missing name")
        name = ""
    elif len(name.strip()) > 40 or any(ord(ch) < 32 for ch in name):
        problems.append("name: at most 40 characters, one line")
    if name.strip().lower() in (b.lower() for b in BUILT_IN):
        problems.append("name is taken by a built-in theme")
    for key, limit in (("author", 40), ("description", 200)):
        v = t.get(key, "")
        if not isinstance(v, str) or len(v) > limit or (key == "author" and any(ord(ch) < 32 for ch in v)):
            problems.append(f"{key}: text of at most {limit} characters")
    style = t.get("style", "dark")
    if style not in ("dark", "light", "animated"):
        problems.append("style must be dark, light or animated")
    anim = t.get("animation", "")
    if anim and (style != "animated" or anim not in ANIMATIONS):
        problems.append(f"animation must be one of: {', '.join(ANIMATIONS)} (and style animated)")
    colors = t.get("colors")
    if not isinstance(colors, dict):
        return problems + ["missing colors"]
    if set(colors) != set(COLORS):
        problems.append(f"colors needs exactly: {', '.join(COLORS)}")
    rgb = {}
    for k in COLORS:
        v = colors.get(k, "")
        if not isinstance(v, str) or not re.fullmatch(r"#[0-9a-fA-F]{6}", v):
            problems.append(f"colors.{k} must look like #1a2b3c")
        else:
            rgb[k] = tuple(int(v[i:i + 2], 16) for i in (1, 3, 5))
    if len(rgb) == 6:
        if min(contrast(rgb["text"], rgb["background"]), contrast(rgb["text"], rgb["surface"])) < 4.5:
            problems.append("text is hard to read on the background or surface (contrast under 4.5)")
        if contrast(rgb["subtext"], rgb["background"]) < 3:
            problems.append("subtext is hard to read on the background (contrast under 3)")
        white, black = (255, 255, 255), (0, 0, 0)
        is_light_bg = contrast(black, rgb["background"]) >= contrast(white, rgb["background"])
        if style == "light" and not is_light_bg:
            problems.append("a light theme needs a light background")
        if style != "light" and is_light_bg:
            problems.append("a dark or animated theme needs a dark background")
    return problems


def main():
    files = sorted(pathlib.Path("themes").glob("*"))
    bad = 0
    names = {}
    for f in files:
        if f.name == "README.md":
            continue
        if f.suffix != ".json":
            print(f"✖ {f.name}: only .json theme files belong in themes/")
            bad += 1
            continue
        problems = check(f)
        try:
            n = json.loads(f.read_text(encoding="utf-8")).get("name", "").strip().lower()
            if n and n in names:
                problems.append(f"the name is already used by {names[n]}")
            names[n] = f.name
        except Exception:
            pass
        if problems:
            bad += 1
            print(f"✖ {f.name}:")
            for p in problems:
                print(f"    - {p}")
        else:
            print(f"✔ {f.name}")
    if bad:
        sys.exit(f"\n{bad} theme file(s) need fixing.")
    print(f"\nAll {len(names)} themes are fine.")


if __name__ == "__main__":
    main()
