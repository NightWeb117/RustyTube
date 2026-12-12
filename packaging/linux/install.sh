#!/usr/bin/env bash
# RustyTube portable installer: puts RustyTube in your home folder (no sudo needed)
# and adds it to your app menu. Run it from the unpacked folder:  ./install.sh
# To remove it again:  ./install.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
bin="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "$bin/rustytube" "$apps/rustytube.desktop"
    for s in 16 32 48 64 128 256 512; do rm -f "$icons/${s}x${s}/apps/rustytube.png"; done
    echo "RustyTube removed. (Your settings stay in ~/.local/share/rustytube; delete that folder too if you like.)"
    exit 0
fi

mkdir -p "$bin" "$apps"
install -m755 "$here/rustytube" "$bin/rustytube"
sed "s|^Exec=.*|Exec=$bin/rustytube|" "$here/rustytube.desktop" > "$apps/rustytube.desktop"
for s in 16 32 48 64 128 256 512; do
    install -Dm644 "$here/icons/${s}x${s}/apps/rustytube.png" "$icons/${s}x${s}/apps/rustytube.png"
done
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$icons" >/dev/null 2>&1 || true
echo "RustyTube is installed. Find it in your app menu, or run: $bin/rustytube"

# What RustyTube needs from your distro:
missing=()
ldconfig -p 2>/dev/null | grep 'libmpv\.so' >/dev/null || missing+=("mpv (its library, libmpv)")
command -v yt-dlp >/dev/null || missing+=("yt-dlp")
command -v python3 >/dev/null || missing+=("python3")
command -v ffmpeg >/dev/null || missing+=("ffmpeg")
command -v notify-send >/dev/null || missing+=("notify-send (libnotify)")
if ((${#missing[@]})); then
    echo
    echo "Still needed: ${missing[*]}"
    echo "Install them with your package manager, for example:"
    echo "  Ubuntu/Debian/Mint:  sudo apt install libmpv2 yt-dlp python3 ffmpeg libnotify-bin"
    echo "  Fedora:              sudo dnf install mpv-libs yt-dlp python3 ffmpeg-free libnotify"
    echo "  Arch/CachyOS:        sudo pacman -S mpv yt-dlp python ffmpeg libnotify"
    echo "  openSUSE:            sudo zypper install libmpv2 yt-dlp python3 ffmpeg libnotify-tools"
fi
