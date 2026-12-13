#!/usr/bin/env python3
"""Checks every theme in themes/ the same way RustyTube does, so only themes that work
(and are readable) get merged. Needs Pillow for pictures (pip install pillow).
Run: python3 .github/scripts/validate_themes.py"""
import json
import pathlib
import re
import sys

ANIMATIONS = ["Aurora", "Synthwave", "Rusty Embers", "Starry Night", "SCP Containment", "Digital Rain",
              "Ocean Deep", "Snowfall", "Lava Lamp", "Thunderstorm"]
BUILT_IN = ["Dark", "Light", "Follow system (KDE)", "Breeze Dark", "Breeze Light", "CachyOS", "Arch",
            "Adwaita Dark", "Catppuccin Mocha", "Catppuccin Latte", "Nord", "Dracula", "Gruvbox", "Tokyo Night",
            "Solarized Dark", "Solarized Light", "Classic YouTube"] + ANIMATIONS
KEYS = {"name", "author", "description", "style", "animation", "colors", "more_colors", "background", "logo", "corners", "size"}
COLORS = ["background", "surface", "text", "subtext", "accent", "link"]
MORE_COLORS = {"window", "hover", "border", "field", "error", "titles"}
BACKGROUND = {"kind", "top", "bottom", "image", "dim", "panels"}
LOGO = {"gear", "gear2", "center", "play", "image", "spin", "word1", "word2", "word1_color", "word2_color"}
IMAGE_NAME = re.compile(r"([a-z0-9_-]+)\.(logo|background)\.(png|jpg|jpeg|webp)")
# kind: (largest file, largest width, largest height)
IMAGE_LIMITS = {"logo": (300 * 1024, 256, 256), "background": (1536 * 1024, 1920, 1080)}
HEX = re.compile(r"#[0-9a-fA-F]{6}")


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
        problems.append("style must be dark or light")

    def section(key, allowed):
        v = t.get(key, {})
        if not isinstance(v, dict):
            problems.append(f"{key} must be an object")
            return {}
        if set(v) - allowed:
            problems.append(f"{key}: unknown fields {', '.join(sorted(set(v) - allowed))}")
        return v

    more, bg, logo = section("more_colors", MORE_COLORS), section("background", BACKGROUND), section("logo", LOGO)
    for where, sec, keys in (("more_colors", more, MORE_COLORS), ("background", bg, {"top", "bottom"}),
                             ("logo", logo, {"gear", "gear2", "center", "play", "word1_color", "word2_color"})):
        for k in keys:
            v = sec.get(k, "")
            if v != "" and not (isinstance(v, str) and HEX.fullmatch(v)):
                problems.append(f"{where}.{k} must look like #1a2b3c")
    kind = bg.get("kind", "") or ("animation" if style == "animated" else "solid")
    if kind not in ("solid", "gradient", "animation", "picture"):
        problems.append("background.kind must be solid, gradient, animation or picture")
    anim = t.get("animation", "")
    if anim and (kind != "animation" or anim not in ANIMATIONS):
        problems.append(f"animation must be one of: {', '.join(ANIMATIONS)} (with a moving background)")
    if kind == "animation" and style == "light":
        problems.append("moving backgrounds need the dark style")
    for key, lo, hi, default in (("dim", 0.2, 0.9, 0.45), ("panels", 0.2, 1.0, 0.5)):
        v = bg.get(key, default)
        if not isinstance(v, (int, float)) or not lo <= v <= hi:
            problems.append(f"background.{key} must be between {lo} and {hi}")
    for key, lo, hi in (("corners", 0.0, 2.0), ("size", 0.85, 1.3)):
        v = t.get(key, 1.0)
        if not isinstance(v, (int, float)) or not lo <= v <= hi:
            problems.append(f"{key} must be between {lo} and {hi}")
    if not isinstance(logo.get("spin", True), bool):
        problems.append("logo.spin must be true or false")
    words = ""
    for k in ("word1", "word2"):
        v = logo.get(k, "")
        if not isinstance(v, str) or len(v) > 16 or any(ord(ch) < 32 for ch in v):
            problems.append(f"logo.{k}: text of at most 16 characters")
        else:
            words += v
    w = "".join(ch for ch in words.lower() if ch.isalnum())
    if "youtube" in w or "google" in w:
        problems.append("the words beside the logo can't say YouTube or Google")
    # Pictures: named <this file>.logo.png / <this file>.background.jpg, next to it, small and real.
    stem = path.name[:-5]
    images = []
    if logo.get("image"):
        images.append(("logo", logo["image"]))
    if kind == "picture":
        if not bg.get("image"):
            problems.append("a picture background needs background.image")
        else:
            images.append(("background", bg["image"]))
    elif bg.get("image"):
        problems.append("background.image is only for a picture background")
    for want, name in images:
        m = IMAGE_NAME.fullmatch(name) if isinstance(name, str) else None
        if not m or m.group(1) != stem or m.group(2) != want:
            problems.append(f"{want} picture must be named {stem}.{want}.png (or .jpg / .webp)")
            continue
        problems += check_image(path.parent / name, want)
        USED.add(name)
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
    if len(rgb) == 6 and kind == "gradient":
        for k in ("top", "bottom"):
            c = bg.get(k) or colors.get("background" if k == "top" else "surface")
            if isinstance(c, str) and HEX.fullmatch(c) and contrast(rgb["text"], tuple(int(c[i:i + 2], 16) for i in (1, 3, 5))) < 3:
                problems.append(f"text is hard to read on the gradient's {k} colour")
    if len(rgb) == 6 and isinstance(more.get("titles"), str) and HEX.fullmatch(more["titles"]):
        if contrast(tuple(int(more["titles"][i:i + 2], 16) for i in (1, 3, 5)), rgb["background"]) < 3:
            problems.append("video titles are hard to read on the background")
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


USED = set()


def check_image(p, kind):
    if not p.exists():
        return [f"{p.name} is missing (upload it too)"]
    size_limit, w_limit, h_limit = IMAGE_LIMITS[kind]
    if p.stat().st_size > size_limit:
        return [f"{p.name} is bigger than {size_limit // 1024} KB (make it in RustyTube's theme creator, which shrinks it)"]
    try:
        from PIL import Image
        with Image.open(p) as im:
            im.verify()
        with Image.open(p) as im:
            if im.width > w_limit or im.height > h_limit:
                return [f"{p.name} is {im.width}×{im.height}; at most {w_limit}×{h_limit}"]
    except ImportError:
        sys.exit("Pillow is needed to check pictures: pip install pillow")
    except Exception:
        return [f"{p.name} isn't a working PNG, JPEG or WebP picture"]
    return []


def main():
    files = sorted(pathlib.Path("themes").glob("*"))
    bad = 0
    names = {}
    for f in files:
        if f.name == "README.md":
            continue
        if f.suffix != ".json":
            if not IMAGE_NAME.fullmatch(f.name):
                print(f"✖ {f.name}: only theme files (.json) and their pictures belong in themes/")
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
    for f in files:
        if IMAGE_NAME.fullmatch(f.name) and f.name not in USED:
            print(f"✖ {f.name}: no theme uses this picture")
            bad += 1
    if bad:
        sys.exit(f"\n{bad} theme file(s) need fixing.")
    print(f"\nAll {len(names)} themes are fine.")


if __name__ == "__main__":
    main()
