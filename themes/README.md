# Community themes

Every theme in this folder shows up in RustyTube under **🎨 Themes → Community**, for everyone.

## Make a theme (no coding needed)

In RustyTube, open **🎨 Themes** and click **+ Create a theme**. The whole app changes as you go,
so you see exactly what you're making. The creator has five tabs:

| Tab | What you can change |
|---|---|
| **Colours** | The six main colours (background, cards, text, grey text, accent, links), with a readability check. Under *More colours*: pop-up windows, the colour things turn when you point at them, borders, the search box, errors and video titles. |
| **Background** | A plain colour, a gradient, one of the moving backgrounds, or **your own picture** (with darkening, so text stays readable). Also how see-through the side and top bars are. |
| **Logo** | Recolour the gear and play button, or use **your own picture** as the logo. Change the words beside it (normally "Rusty" and "Tube") and their colours. Choose whether it spins while loading. |
| **Shape & size** | Corner roundness, from square to very round, and the size of everything (85% to 130%). |
| **Name** | The name, who made it, a short description, Dark or Light style, and *Start from* to copy another theme. |

To use a picture, click **Choose a picture…** or drop one onto the creator window. RustyTube
shrinks it (logos to 256×256, backgrounds to at most 1920×1080) so it stays small to share.

## Share it

1. Click **🌐 Save and share…** (or **🌐 Share** under a theme in *Your themes*).
2. **Themes without pictures:** your browser opens GitHub with the theme filled in.
   **Themes with pictures:** a folder with the theme's files opens, along with GitHub's upload page.
   Drag all the files from the folder onto the page.
3. Sign in to GitHub (a free account) and click **Propose changes → Create pull request**.
4. An automatic check makes sure the theme works, its text is readable and its pictures are small.
   Once it's approved, it appears under Community in everyone's RustyTube.

## The theme file

A theme is a small JSON file, plus up to two pictures named after it. It holds no code, so it
can't do anything harmful. Only `name` and `colors` are needed; everything else is optional.

```json
{
  "name": "Night City",
  "author": "RustyTube",
  "description": "Glowing windows over a city at night.",
  "style": "dark",
  "colors": {
    "background": "#120c22", "surface": "#241a3a", "text": "#f4eefe",
    "subtext": "#b9acd6", "accent": "#ffb347", "link": "#ffd27a"
  },
  "more_colors": { "titles": "#ffe3b0" },
  "background": { "kind": "picture", "image": "night-city-by-rustytube.background.jpg", "dim": 0.4, "panels": 0.45 },
  "logo": { "gear": "#ffb347", "gear2": "#ff6a3d", "center": "#ffe3b0", "play": "#120c22", "word1": "Night", "word2": "Tube" },
  "corners": 0.0,
  "size": 1.1
}
```

| Field | What it is |
|---|---|
| `name` | Up to 40 characters, not the name of a built-in theme |
| `author`, `description` | Optional, up to 40 and 200 characters |
| `style` | `dark` or `light` |
| `colors` | `background`, `surface` (cards, buttons, windows), `text`, `subtext` (grey text), `accent`, `link`, all like `#1a2b3c` |
| `more_colors` | Optional: `window`, `hover`, `border`, `field` (search box), `error`, `titles` |
| `background.kind` | `solid`, `gradient` (with `top` and `bottom` colours), `animation` (with a top-level `animation`: `Aurora`, `Synthwave`, `Rusty Embers`, `Starry Night`, `SCP Containment`, `Digital Rain`, `Ocean Deep`, `Snowfall`, `Lava Lamp` or `Thunderstorm`; dark style only) or `picture` (with `image`) |
| `background.dim` | How much a picture is darkened (lightened in light themes): 0.2 to 0.9 |
| `background.panels` | How solid the side and top bars are over the background: 0.2 to 1 |
| `logo` | Optional: gear colours `gear` and `gear2`, `center`, `play`; `image` for your own logo picture; `spin` (true/false); `word1`, `word2` (up to 16 characters) and `word1_color`, `word2_color` |
| `corners` | 0 (square) to 2 (very round); 1 is normal |
| `size` | 0.85 to 1.3; 1 is normal |

File names use lowercase letters, numbers and `-`: `night-city-by-yourname.json`, with pictures
`night-city-by-yourname.logo.png` and `night-city-by-yourname.background.jpg`. Logos can be at
most 256×256 and 300 KB; backgrounds at most 1920×1080 and 1.5 MB.

## Rules

- Text must be readable: the check needs a contrast of at least 4.5 for `text` (on `background`,
  `surface` and pop-up windows) and 3 for `subtext`, gradients and video titles.
- Only use pictures you made yourself or are allowed to share, and keep them friendly. No
  logos or trademarks of other companies, and the words beside the logo can't say YouTube or Google.
- Themes with offensive names, words or pictures won't be accepted.
- By sharing a theme you agree it can be used by everyone under RustyTube's license
  (GPL-3.0-or-later).

To use a theme file someone sent you without sharing it: **🎨 Themes → 📂 Themes folder**, put the
`.json` file (and its pictures) there, then reopen Themes.
