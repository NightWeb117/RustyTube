#!/usr/bin/env bash
# Builds every Linux version of RustyTube into dist/:
#   portable .tar.gz, .deb (Ubuntu/Debian/Mint), .rpm (Fedora/openSUSE), Arch package.
# Needs: zig + cargo-zigbuild (so the program also runs on older distros), cargo-deb,
# cargo-generate-rpm, and makepkg (Arch-based systems only; that step is skipped elsewhere).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

ver=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
target=x86_64-unknown-linux-gnu
# Build against glibc 2.31 (Ubuntu 20.04 / Debian 11 and newer), not this computer's newer one.
glibc=2.31
out=dist
mkdir -p "$out"

echo "==> Building RustyTube $ver for Linux (glibc $glibc and newer)"
cargo zigbuild --release --target "$target.$glibc"
exe="target/$target/release/rustytube"

echo "==> Making the icons"
rm -rf target/icons
"$exe" --write-icons target/icons >/dev/null

echo "==> Portable .tar.gz"
name="rustytube-$ver-linux-x86_64"
stage="target/$name"
rm -rf "$stage"
mkdir -p "$stage"
cp "$exe" packaging/linux/rustytube.desktop packaging/linux/install.sh "$stage/"
cp -r target/icons "$stage/icons"
rm -rf "$stage/icons/1024x1024"
cp LICENSE THIRD_PARTY_LICENSES.txt THIRD_PARTY_NOTICES.md "$stage/"
cat > "$stage/README.txt" <<EOF
RustyTube $ver (unofficial YouTube app, not made or endorsed by YouTube or Google)

Install:    ./install.sh          (into your home folder, no sudo)
Uninstall:  ./install.sh --uninstall

Needs mpv (libmpv), yt-dlp, python3, ffmpeg and notify-send from your distro;
install.sh tells you if any are missing.

Website, help and source code: https://github.com/NightWeb117/RustyTube
Free software under the GNU GPL v3 or later (LICENSE), with NO WARRANTY.
EOF
tar -C target -czf "$out/$name.tar.gz" "$name"

echo "==> .deb"
cargo deb --no-build --no-strip --target "$target" -o "$out/"

echo "==> .rpm"
cargo generate-rpm --target "$target" -o "$out/"

if command -v makepkg >/dev/null; then
    echo "==> Arch package"
    work="target/arch"
    rm -rf "$work"
    mkdir -p "$work"
    cp packaging/arch/PKGBUILD "$work/"
    sed -i "s/^pkgver=.*/pkgver=$ver/" "$work/PKGBUILD"
    cp "$out/$name.tar.gz" "$work/"
    (cd "$work" && PKGDEST="$PWD" makepkg -f --nodeps >/dev/null)
    cp "$work"/rustytube-"$ver"-*.pkg.tar.zst "$out/"
fi

echo
echo "Done:"
ls -lh "$out"
