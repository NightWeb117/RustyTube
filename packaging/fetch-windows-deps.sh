#!/usr/bin/env bash
# Downloads the official Windows builds that go inside the Windows zip, at fixed versions,
# and checks each one against its known SHA-256 fingerprint (so a changed file is refused).
# Usage: packaging/fetch-windows-deps.sh [DIR]   (default: target/windows-deps)
# To update one: change its URL and fingerprint below, and its version in THIRD_PARTY_NOTICES.md.
set -euo pipefail
cd "$(dirname "$0")/.."
dir="${1:-target/windows-deps}"

# folder  file name  sha256  url
deps=(
"python python-3.14.11-embed-amd64.zip 52b9775fe08eb7344068fb2ea161482cd78fdccbbe921603271cd60aaaec5964 https://www.python.org/ftp/python/3.14.11/python-3.14.11-embed-amd64.zip"
"ytdlp yt-dlp 72dc239eb5d7706361f166198753981d5353ef2d44672d0a5034a57ce595b26d https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp"
"ffmpeg ffmpeg.zip 7916cfabd875b6f89e8f83d203961754a7ad1fd1fee83536167b94c353bbed56 https://github.com/yt-dlp/FFmpeg-Builds/releases/download/autobuild-2026-12-12-07-12/ffmpeg-N-129923-ga50110f517-win64-gpl.zip"
"mpv mpv-dev.7z 9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5 https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-dev-x86_64-20261210-git-afd386480c.7z"
"deno deno.zip efdeb5d780faba02b4af2dddaaae6b360c188f97f0e43774df56e0240b7aeade https://github.com/denoland/deno/releases/download/v2.9.9/deno-x86_64-pc-windows-msvc.zip"
)

for d in "${deps[@]}"; do
    read -r folder file sum url <<<"$d"
    mkdir -p "$dir/$folder"
    path="$dir/$folder/$file"
    if [[ -f "$path" ]] && echo "$sum  $path" | sha256sum -c --status; then
        echo "ok      $folder/$file"
        continue
    fi
    echo "get     $folder/$file"
    curl -fsSL --retry 3 -o "$path.part" "$url"
    if ! echo "$sum  $path.part" | sha256sum -c --status; then
        echo "ERROR: $file doesn't match its fingerprint (it changed or the download broke)" >&2
        rm -f "$path.part"
        exit 1
    fi
    mv "$path.part" "$path"
done
echo "All Windows parts are in $dir"
