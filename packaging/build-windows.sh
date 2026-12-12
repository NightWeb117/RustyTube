#!/usr/bin/env bash
# Builds the Windows version of RustyTube on Linux: dist/rustytube-VERSION-windows-x64.zip
# Everything it needs comes inside the zip (unzip anywhere and run rustytube.exe):
#   libmpv-2.dll (the video player), a small private Python with yt-dlp, ffmpeg and deno.
# Needs: rustup with the x86_64-pc-windows-gnu target, mingw-w64-gcc, 7z and unzip.
# Usage: packaging/build-windows.sh [DOWNLOADS_DIR]
#   Without a folder, packaging/fetch-windows-deps.sh downloads the parts (fixed versions,
#   checked) into target/windows-deps first. DOWNLOADS_DIR holds them, each in its own folder:
#     python/python-*-embed-amd64.zip   (python.org)
#     ytdlp/yt-dlp                      (github.com/yt-dlp/yt-dlp, the zip "yt-dlp" file)
#     ffmpeg/ffmpeg.zip                 (github.com/yt-dlp/FFmpeg-Builds, win64-gpl)
#     mpv/mpv-dev.7z                    (github.com/shinchiro/mpv-winbuild-cmake, mpv-dev-x86_64)
#     deno/deno.zip                     (github.com/denoland/deno, deno-x86_64-pc-windows-msvc.zip)
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${1:-}" ]]; then
    packaging/fetch-windows-deps.sh target/windows-deps
fi
dl="$(cd "${1:-target/windows-deps}" && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

ver=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
target=x86_64-pc-windows-gnu
name="rustytube-$ver-windows-x64"
stage="target/$name"
out=dist
mkdir -p "$out"

echo "==> Building RustyTube $ver for Windows"
cargo build --release --target "$target"

echo "==> Putting the bundle together"
rm -rf "$stage"
mkdir -p "$stage/tools" "$stage/python"
cp "target/$target/release/rustytube.exe" "$stage/"
7z e -y -o"$stage" "$dl/mpv/mpv-dev.7z" libmpv-2.dll >/dev/null
unzip -q -j "$dl/ffmpeg/ffmpeg.zip" '*/bin/ffmpeg.exe' -d "$stage/tools"
if [[ -f "$dl/deno/deno.zip" ]]; then
    unzip -q -j "$dl/deno/deno.zip" deno.exe -d "$stage/tools"
else
    echo "    (no deno.zip: some YouTube videos won't play without it)"
fi
cp "$dl/ytdlp/yt-dlp" "$stage/tools/yt-dlp"
# tools\yt-dlp.exe: runs the Python below with that zip (so mpv can use yt-dlp too).
cp "target/$target/release/yt-dlp-shim.exe" "$stage/tools/yt-dlp.exe"

# The private Python: its ._pth file lists where Python looks for modules,
# so add yt-dlp's zip there (RustyTube's helper does "import yt_dlp").
unzip -q "$dl"/python/python-*-embed-amd64.zip -d "$stage/python"
pth=$(ls "$stage"/python/python*._pth)
printf '%s\r\n' '..\tools\yt-dlp' >> "$pth"

cp LICENSE "$stage/LICENSE.txt"
cp THIRD_PARTY_LICENSES.txt "$stage/"
cp THIRD_PARTY_NOTICES.md "$stage/THIRD_PARTY_NOTICES.txt"
cat > "$stage/README.txt" <<EOF
RustyTube $ver for Windows
Unofficial YouTube app, not made or endorsed by YouTube or Google.

Run rustytube.exe. Keep the other files and folders next to it.
Signing in to Google needs Firefox installed.
Your settings are kept in %APPDATA%\\rustytube.

Website, help and source code: https://github.com/NightWeb117/RustyTube

RustyTube is free software under the GNU GPL v3 or later (LICENSE.txt).
It comes with NO WARRANTY.

Included programs (each under its own license, unchanged from their authors):
  libmpv-2.dll   mpv          https://mpv.io (GPL)
  python\\        Python       https://python.org (PSF License)
  tools\\yt-dlp   yt-dlp       https://github.com/yt-dlp/yt-dlp (Unlicense)
  tools\\ffmpeg   FFmpeg       https://ffmpeg.org (GPL)
  tools\\deno     Deno         https://deno.com (MIT)
Their exact versions and where to get their source code: THIRD_PARTY_NOTICES.txt
Licenses of the libraries built into rustytube.exe: THIRD_PARTY_LICENSES.txt
EOF
rm -f "$out/$name.zip"
(cd target && 7z a -tzip -mx=9 "../$out/$name.zip" "$name" >/dev/null)

echo
echo "Done:"
ls -lh "$out/$name.zip"
