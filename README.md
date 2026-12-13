<p align="center">
  <img src="docs/logo.png" width="128" alt="RustyTube logo">
</p>

<h1 align="center">RustyTube</h1>

<p align="center">
  A fast, lightweight YouTube app for Linux and Windows, written in Rust.<br>
  No browser, no ads in the app, no tracking by the app.
</p>

<p align="center">
  <a href="https://github.com/NightWeb117/RustyTube/releases/latest"><img src="https://img.shields.io/github/v/release/NightWeb117/RustyTube?label=download" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <a href="https://github.com/NightWeb117/RustyTube/actions/workflows/ci.yml"><img src="https://github.com/NightWeb117/RustyTube/actions/workflows/ci.yml/badge.svg" alt="Build status"></a>
</p>

> **RustyTube is an unofficial app.** It is not made, endorsed or supported by YouTube or Google.

![The For You page with the Synthwave theme](docs/screenshots/home.jpg)

## Features

- **Watch anything:** For You, Shorts, Gaming, Live, Movies, search, channels and playlists. Videos play
  in [mpv](https://mpv.io), so playback is smooth and light on your computer.
- **Fast and light:** For You appears the moment the app opens, and RustyTube uses little memory and
  CPU, closing video players you aren't using.
- **Movies:** full movies that are free to watch on YouTube, sorted into categories (Action, Comedy,
  Horror, Sci-Fi, Family, Animation, Classics, Documentaries and more).
- **Shorts:** scroll the mouse wheel (or swipe on a touchpad) for the next short. The next ones are
  loaded while you watch, so they start instantly.
- **Your account (optional):** sign in once to see your subscriptions, likes, Watch later, history and
  playlists. RustyTube never sees your password.
- **Hover previews:** rest the mouse on a thumbnail to see the video play.
- **Live streams** with live chat (and a pop-out chat window).
- **SponsorBlock** skips sponsor segments, and **Return YouTube Dislike** shows estimated dislikes.
- **Downloads and Watch offline,** audio-only mode, a **clip maker** and **transcripts**.
- **Translate** comments, posts and live chat into your language with one click.
- **Picture-in-picture,** a play queue, chapters, subtitles and playback speed.
- **Notification bell** for new videos and live streams from channels you follow.
- **Watch together:** watch in sync with friends over the internet, no account needed.
- **Discord status** shows what you're watching (optional).
- **Block channels** you never want to see, plus "Not interested".
- **Your stats:** how much you watch, and what, plus a **doom scroll counter** for Shorts
  (how many today and in all, time spent, and how far you've scrolled).
- **Themes:** Linux desktop color schemes plus animated themes (Synthwave, Digital Rain,
  Ocean Deep, Lava Lamp, Thunderstorm and more).
- **Make your own theme** in the theme creator (colors, background picture, your own logo and more)
  and **share it** with everyone; themes other people made show up under **Community**
  (see [themes/](themes/README.md)).
- **Tray icon:** keep music playing with the window closed.
- **Automatic updates** on Windows and every Linux package type (see [Download](#download)).

| | |
|---|---|
| ![Watching a video](docs/screenshots/watch.jpg) | ![Theme picker](docs/screenshots/themes.jpg) |
| ![Gaming page with the Digital Rain theme](docs/screenshots/gaming.jpg) | ![Live page with the Ocean Deep theme](docs/screenshots/live.jpg) |
| ![The Movies page with the Tokyo Night theme](docs/screenshots/movies.jpg) | ![Watching a short with the Aurora theme](docs/screenshots/shorts.jpg) |
| ![Your stats with the doom scroll counter (example numbers), Catppuccin Mocha theme](docs/screenshots/stats.jpg) | ![The theme creator with the Night City theme](docs/screenshots/theme-creator.jpg) |

## Download

Get the newest version from the **[Releases page](https://github.com/NightWeb117/RustyTube/releases/latest)**.

| System | File | How to install |
|---|---|---|
| **Windows 10/11** (64-bit) | `rustytube-…-windows-x64-setup.exe` | Run the installer. It adds RustyTube to the Start menu (and your desktop if you like), with no admin rights needed. |
| **Windows, no install** | `rustytube-…-windows-x64.zip` | Unzip it anywhere and run `rustytube.exe`. Everything it needs is inside. |
| **Arch, CachyOS, Manjaro** | `rustytube-…-x86_64.pkg.tar.zst` | `sudo pacman -U rustytube-*.pkg.tar.zst` |
| **Ubuntu, Debian, Mint, Pop!_OS** | `rustytube_…_amd64.deb` | `sudo apt install ./rustytube_*_amd64.deb` |
| **Fedora, openSUSE** | `rustytube-….x86_64.rpm` | `sudo dnf install ./rustytube-*.x86_64.rpm` |
| **Any other Linux** | `rustytube-…-linux-x86_64.tar.gz` | Unpack it, then run `./install.sh` (no sudo needed; it tells you what's missing). |

The Linux versions run on distributions from about 2020 onward (glibc 2.31 or newer).
To put RustyTube on your desktop, use **Settings → Add a shortcut to my desktop**.

**Updates:** from version 0.3.0, RustyTube checks GitHub once a day for a new version and offers to
install it (or installs it by itself; see **Settings → Updates**). It updates the same way you installed
it: the Windows installer or zip, the portable Linux version, or your package tool (pacman, apt, dnf or
zypper, which asks for your password). Every download is checked against the release's `SHA256SUMS.txt`
first. Version 0.2.0 doesn't have this yet, so update from it by hand once.

<details>
<summary><b>Windows: "Windows protected your PC"?</b></summary>

RustyTube isn't digitally signed yet (signing costs money), so Windows warns about it the first time.
Click **More info → Run anyway**. You can check the download against `SHA256SUMS.txt` on the release
page, and the Windows version is built by GitHub from this repository's code (see
[the release workflow](.github/workflows/release.yml)).
</details>

### What it needs on Linux

The packages install these for you. With the portable `.tar.gz`, install them yourself:

- **mpv** (the library, libmpv), **yt-dlp**, **Python 3**, **ffmpeg** and **notify-send**
- **Deno** (recommended): yt-dlp uses it to solve YouTube's player challenges, and without it
  some videos won't play.
- **Firefox** (optional), only for signing in.

| Distribution | Command |
|---|---|
| Arch / CachyOS / Manjaro | `sudo pacman -S mpv yt-dlp python ffmpeg libnotify deno` |
| Fedora | `sudo dnf install mpv-libs yt-dlp python3 ffmpeg-free libnotify` |
| Ubuntu / Debian | `sudo apt install libmpv2 python3 ffmpeg libnotify-bin`, plus yt-dlp from [its releases](https://github.com/yt-dlp/yt-dlp/wiki/Installation) |

> **Keep yt-dlp up to date.** YouTube changes often, and an old yt-dlp is the most common reason
> videos stop loading. Some distributions (especially Debian and Ubuntu) ship old versions; RustyTube's
> Settings page shows your yt-dlp version and how to update it.

## Signing in

Sign-in is optional. RustyTube opens a separate, temporary Firefox window where you sign in to
Google as usual, then keeps its own copy of the login cookie (readable only by you). It never sees
or stores your password. To delete that copy, use **Remove this account from RustyTube** in the
account menu.

**Windows:** you need Firefox installed to sign in.

## Building from source

You need [Rust](https://rustup.rs) (stable).

```bash
git clone https://github.com/NightWeb117/RustyTube
cd RustyTube
cargo build --release
./target/release/rustytube
```

Packages:

- `packaging/build-linux.sh`: `.tar.gz`, `.deb`, `.rpm` and the Arch package. Needs zig,
  cargo-zigbuild, cargo-deb and cargo-generate-rpm (and makepkg for the Arch package).
- `packaging/build-windows.sh`: the Windows zip, cross-built on Linux. Needs mingw-w64, the
  `x86_64-pc-windows-gnu` Rust target, 7z and unzip. It downloads the bundled programs at fixed,
  checked versions.
- `packaging/windows/rustytube.iss`: the Windows installer, made from that zip with
  [Inno Setup](https://jrsoftware.org/isinfo.php) (the release workflow does this on Windows).

Releases are built automatically by GitHub Actions when a version tag (like `v0.2.0`) is pushed.

## Themes

Click **🎨** at the top to pick a theme. To make your own, click **+ Create a theme** and change
colors, the background (gradient, moving, or your own picture), the logo (recolor it, use your own
picture, change the words beside it), corner roundness and size, while the whole app updates as you go.
**🌐 Share** sends your theme to this repository, and once it's approved everyone can pick it under
**Community**. See [themes/README.md](themes/README.md) for details.

## Privacy

RustyTube has no analytics, no telemetry and no account of its own. Your history, settings and
stats stay on your computer. See [PRIVACY.md](PRIVACY.md) for exactly what is sent where.

## Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).
For security problems, see [SECURITY.md](SECURITY.md).

## License

RustyTube is free software: you can share and change it under the terms of the
**GNU General Public License, version 3 or later**. See [LICENSE](LICENSE).
It comes with **no warranty**.

The programs and libraries it uses keep their own licenses. See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).

## Disclaimer

RustyTube is an independent, unofficial project. It is **not affiliated with, endorsed by or
sponsored by YouTube, Google, Discord or the Rust Foundation**. YouTube is a trademark of Google LLC;
Rust and the Rust logo are trademarks of the Rust Foundation. All videos, thumbnails and channel
names shown in RustyTube and in these screenshots belong to their creators.

You are responsible for how you use RustyTube. Using it may not follow YouTube's Terms of Service,
and downloading may not be allowed for some videos where you live. Only download videos you have the
right to keep.

RustyTube shares a name with an unrelated earlier project,
[opensourcecheemsburgers/RustyTube](https://github.com/opensourcecheemsburgers/RustyTube); the two are
not connected.
