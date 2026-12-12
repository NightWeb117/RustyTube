# Community themes

Every theme in this folder shows up in RustyTube under **🎨 Themes → Community**, for everyone.

## Make and share a theme (no coding needed)

1. In RustyTube, open **🎨 Themes** and click **＋ Create a theme**.
2. Pick a name and your colours. RustyTube changes as you go, so you can see how it looks.
3. Click **🌐 Save and share…**. Your browser opens GitHub with your theme already filled in.
4. Sign in to GitHub (a free account), then click **Commit changes… → Propose changes → Create pull request**.
5. An automatic check makes sure the theme works and its text is easy to read. Once it's
   approved, it appears under Community in everyone's RustyTube.

You can also share a theme you made earlier: in **Your themes**, click **🌐 Share** under it.

## The theme file

A theme is a small JSON file. It only holds colours, so it can't do anything harmful.

```json
{
  "name": "Cherry Blossom",
  "author": "your nickname",
  "description": "Soft pinks on a deep plum night.",
  "style": "dark",
  "colors": {
    "background": "#1c1219",
    "surface": "#2e1d29",
    "text": "#fbe9f1",
    "subtext": "#c9a3b6",
    "accent": "#ff7eb6",
    "link": "#ffb3d1"
  }
}
```

| Field | What it is |
|---|---|
| `name` | Up to 40 characters, not the name of a built-in theme |
| `author` | Optional, up to 40 characters |
| `description` | Optional, up to 200 characters (shown when you point at the theme) |
| `style` | `dark`, `light` or `animated` |
| `animation` | For `animated` only: one of `Aurora`, `Synthwave`, `Rusty Embers`, `Starry Night`, `SCP Containment`, `Digital Rain`, `Ocean Deep`, `Snowfall`, `Lava Lamp`, `Thunderstorm` |
| `colors.background` | The page behind everything |
| `colors.surface` | Cards, buttons, menus and pop-up windows |
| `colors.text` | Normal text |
| `colors.subtext` | Grey text: view counts, dates, hints |
| `colors.accent` | Highlights, the progress bar and selected things |
| `colors.link` | Links and channel names |

File names use lowercase letters, numbers and `-`, like `cherry-blossom-by-yourname.json`.

## Rules

- Text must be readable: the check needs a contrast of at least 4.5 for `text` (on `background`
  and `surface`) and 3 for `subtext`.
- Keep names and descriptions friendly. Themes with offensive names or descriptions won't be accepted.
- By sharing a theme you agree it can be used by everyone under RustyTube's license (GPL-3.0-or-later).

To use a theme file someone sent you without sharing it: **🎨 Themes → 📂 Themes folder**, put the
`.json` file there and reopen Themes.
