# Third-party notices

RustyTube itself is licensed under the **GNU General Public License v3.0 or later**
(see [LICENSE](LICENSE)).

## Rust libraries

RustyTube is built with 288 open-source Rust libraries (egui, eframe, ureq, image, ksni,
tray-icon and the libraries they use). They are under MIT, Apache-2.0, BSD, ISC, Zlib,
BSL-1.0, Unicode, CC0 and similar licenses, which can all be used in a GPL-3.0 program.
Their full license texts and authors are in
[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt), which ships with every download.

The built-in fonts come from egui: Ubuntu Light (Ubuntu Font Licence 1.0), Hack
(MIT/Bitstream Vera), Noto Emoji (SIL Open Font License 1.1) and emoji-icon-font (MIT).

## Programs RustyTube uses

On Linux, RustyTube uses these from your distribution; it doesn't include them.
The Windows download includes them, unchanged, exactly as their authors publish them:

| Program | Version in the Windows download | License | Where it comes from | Source code |
|---|---|---|---|---|
| **mpv** (libmpv-2.dll), video player | git afd386480c, built 2026-12-10 | GPL-2.0-or-later (this build includes GPL parts) | [shinchiro/mpv-winbuild-cmake 20261210](https://github.com/shinchiro/mpv-winbuild-cmake/releases/tag/20261210) | [mpv at afd386480c](https://github.com/mpv-player/mpv/tree/afd386480c), [build recipe](https://github.com/shinchiro/mpv-winbuild-cmake/tree/20261210) |
| **FFmpeg** (tools\ffmpeg.exe), saves clips and downloads | N-129923-ga50110f517 | GPL-3.0-or-later (gpl build) | [yt-dlp/FFmpeg-Builds autobuild-2026-12-12-07-12](https://github.com/yt-dlp/FFmpeg-Builds/releases/tag/autobuild-2026-12-12-07-12) | [FFmpeg at a50110f517](https://github.com/FFmpeg/FFmpeg/tree/a50110f517), [build recipe](https://github.com/yt-dlp/FFmpeg-Builds) |
| **yt-dlp** (tools\yt-dlp), finds videos and streams | 2026.12.06 | Unlicense (public domain) | [yt-dlp 2026.12.06](https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.06) | same link |
| **Python** (python\\), runs yt-dlp | 3.14.11 (embeddable) | PSF License 2.0 (license file: python\LICENSE.txt) | [python.org](https://www.python.org/downloads/release/python-31411/) | same link |
| **Deno** (tools\deno.exe), helps yt-dlp with YouTube's player | 2.9.9 | MIT | [deno v2.9.9](https://github.com/denoland/deno/releases/tag/v2.9.9) | same link |

**Source code offer.** mpv and FFmpeg are under the GPL. Their complete source code for
the exact versions above is at the "Source code" links. If any link stops working, open
an issue on this repository and we will provide the source for as long as we offer that
Windows download, and for at least three years after.

## Online services

RustyTube is an unofficial app and is **not affiliated with, endorsed by or sponsored by
YouTube or Google**. It also uses SponsorBlock, Return YouTube Dislike, ntfy.sh (Watch
together) and Discord (optional status). See [PRIVACY.md](PRIVACY.md) for what each one receives.

## Trademarks

YouTube is a trademark of Google LLC. Rust and the Rust logo are trademarks of the Rust
Foundation. Discord is a trademark of Discord Inc. Other names belong to their owners.
RustyTube uses these names only to describe what it works with. It is not affiliated
with, sponsored by or endorsed by any of these companies or the Rust Foundation.
