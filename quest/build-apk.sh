#!/usr/bin/env bash
# Builds RustyTube for Meta Quest: dist/rustytube-VERSION-meta-quest-arm64.apk
#
#   quest/build-apk.sh            the Quest version (arm64)
#   quest/build-apk.sh x86_64     for the Android emulator on a PC (testing only)
#
# Needs: the Android SDK (ANDROID_HOME, with build-tools, platforms;android-34 and the NDK),
# Java (JAVA_HOME), Rust with the aarch64-linux-android / x86_64-linux-android target,
# python3.14 (to pre-compile yt-dlp so it starts faster), zip, unzip and curl.
#
# Signing: set QUEST_KEYSTORE (and QUEST_KEYSTORE_PASS, or QUEST_KEYSTORE_PASS_FILE: a file
# holding the password) to sign with RustyTube's release key.
# Without them it uses a debug key, which is fine for testing.
set -euo pipefail

ARCH="${1:-arm64}"
case "$ARCH" in
    arm64) ABI=arm64-v8a; TRIPLE=aarch64-linux-android; PYARCH=aarch64 ;;
    x86_64) ABI=x86_64; TRIPLE=x86_64-linux-android; PYARCH=x86_64 ;;
    *) echo "usage: $0 [arm64|x86_64]"; exit 1 ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
QUEST="$ROOT/quest"
ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/sdk}"
JAVA_HOME="${JAVA_HOME:-$HOME/Android/jdk}"
export ANDROID_HOME JAVA_HOME PATH="$JAVA_HOME/bin:$PATH"
NDK="$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)"
BT="$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)"
PLATFORM="$ANDROID_HOME/platforms/android-34/android.jar"
LLVM="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
API=29 # Android 10, the oldest the Quest 2 runs

VERSION="$(grep -m1 '^version' "$QUEST/Cargo.toml" | cut -d'"' -f2)"
MAIN_VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
if [ "$VERSION" != "$MAIN_VERSION" ]; then
    echo "quest/Cargo.toml says $VERSION but Cargo.toml says $MAIN_VERSION: make them the same"; exit 1
fi
# Android wants a growing number too: 0.3.0 -> 3000 (+1 for each later build of the same version).
IFS=. read -r MA MI PA <<<"$VERSION"
VERSION_CODE=$((MA * 1000000 + MI * 1000 + PA * 10))
VERSION_NAME="$VERSION-meta-quest"

DEPS="$QUEST/.deps"
WORK="$QUEST/.build/$ARCH"
OUT="$ROOT/dist/rustytube-$VERSION-meta-quest-$ARCH.apk"
rm -rf "$WORK"
mkdir -p "$DEPS" "$WORK/lib/$ABI" "$WORK/assets" "$WORK/res" "$ROOT/dist"

# ----- Downloads, at fixed versions, checked against their SHA-256 -----
PY_VER=3.14.11
MPV_VER=2026-09-17
QJS_VER=v0.18.0
get() { # name url sha256
    local f="$DEPS/$1"
    if [ ! -f "$f" ] || ! echo "$3  $f" | sha256sum -c --status; then
        echo "downloading $1"
        curl -fsSL --retry 3 -o "$f.part" "$2"
        echo "$3  $f.part" | sha256sum -c --status || { echo "$1: checksum does not match!"; rm -f "$f.part"; exit 1; }
        mv "$f.part" "$f"
    fi
}
case "$ARCH" in
    arm64)
        get python-$PY_VER-aarch64.tar.gz https://www.python.org/ftp/python/$PY_VER/python-$PY_VER-aarch64-linux-android.tar.gz 7d4ee7897a964d7045a4f0938d19491583a5e747165d69ad25dfa038189e8ab4
        get mpv-android-$MPV_VER-arm64-v8a.apk https://github.com/mpv-android/mpv-android/releases/download/$MPV_VER/app-default-arm64-v8a-release.apk 0b0e0a534dd6b8d2b117f06952e0600064ad97702e48bff02543e3e32107803d
        get qjs-$QJS_VER-aarch64 https://github.com/quickjs-ng/quickjs/releases/download/$QJS_VER/qjs-linux-aarch64 2c005c7171424a598d31c53c8dc4a0ae2e4958eb6fbb37908c885a307c78187c
        ;;
    x86_64)
        get python-$PY_VER-x86_64.tar.gz https://www.python.org/ftp/python/$PY_VER/python-$PY_VER-x86_64-linux-android.tar.gz 01b813a6500a0408a5294883dec293ccd8aff1c8a906e4701aa097176c4b0cd0
        get mpv-android-$MPV_VER-x86_64.apk https://github.com/mpv-android/mpv-android/releases/download/$MPV_VER/app-default-x86_64-release.apk 347cef5d0c2fe76ec95e19685597ad5d208e5309cc0642d51ae656b125ce1d07
        get qjs-$QJS_VER-x86_64 https://github.com/quickjs-ng/quickjs/releases/download/$QJS_VER/qjs-linux-x86_64 85ded23b9fabe8c1644fc40a8d2bbdd71157affcbd807359c618cc717ee24d7d
        ;;
esac
get yt_dlp-2026.12.12-py3-none-any.whl https://files.pythonhosted.org/packages/c8/b0/648ddb4e9c0a03af66f85e363f8034def1ca281c48e73118238e00676299/yt_dlp-2026.12.12-py3-none-any.whl 76b13e5485f34841bf10807be1103bb9d8e0551c0aef9aedbfd0e8eb69d9d974
get yt_dlp_ejs-0.9.0-py3-none-any.whl https://files.pythonhosted.org/packages/96/5b/283da7401a1450e3da44781dc95c6877ffb66769094e4cccf2a3f5443a66/yt_dlp_ejs-0.9.0-py3-none-any.whl 26645e3c6ef8cf9fe1ecd99fbbc56c4e2571ee00d0e405bf042b8ceeed55659b
get ffmpeg-9.1.tar.xz https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz 1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
get mutagen-1.48.1-py3-none-any.whl https://files.pythonhosted.org/packages/47/d8/a29e4e3991765e7ce4ed1f7e4074fe1ba9da03e0048639734de60f9cadb9/mutagen-1.48.1-py3-none-any.whl 4f077fe87d3fc7fba259aa63d8c026b18382ca6a42ef37c61e16f1b1b5b82fe7
get certifi-2026.11.20-py3-none-any.whl https://files.pythonhosted.org/packages/6d/39/5eec3296860b94ac20bb8ed807725b88f6adfab3f343df592afd975f5f86/certifi-2026.11.20-py3-none-any.whl 7422df25243767b9877031a2248cb14d09ddac9beee846f4cef3d5c9191d488f

# ----- winit (the window library) with RustyTube's patch -----
# winit 0.30 ignores scroll and hover events on Android; the Quest's thumbsticks send scroll
# events. quest/Cargo.toml uses this patched copy ([patch.crates-io]).
WINIT_VER=0.30.13
WINIT_SRC="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/winit-$WINIT_VER 2>/dev/null | head -1)"
if [ -z "$WINIT_SRC" ]; then
    (cd "$QUEST" && cargo fetch -q 2>/dev/null) || true # fails until the patched copy exists: that's fine
    (cd "$ROOT" && cargo fetch -q)
    WINIT_SRC="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/winit-$WINIT_VER | head -1)"
fi
WINIT_OUT="$DEPS/winit-$WINIT_VER-patched"
WINIT_STAMP="$(sha256sum "$QUEST/winit-android-scroll.patch" | cut -c1-16)"
if [ "$(cat "$WINIT_OUT/.patched" 2>/dev/null)" != "$WINIT_STAMP" ]; then
    rm -rf "$WINIT_OUT" && cp -r "$WINIT_SRC" "$WINIT_OUT" && chmod -R u+w "$WINIT_OUT"
    patch -s -d "$WINIT_OUT" -p1 < "$QUEST/winit-android-scroll.patch"
    echo "$WINIT_STAMP" > "$WINIT_OUT/.patched"
fi

# ----- RustyTube itself -----
echo "building RustyTube $VERSION_NAME for $ABI"
CC_VAR="CC_${TRIPLE//-/_}"
AR_VAR="AR_${TRIPLE//-/_}"
LINKER_VAR="CARGO_TARGET_$(echo "$TRIPLE" | tr 'a-z-' 'A-Z_')_LINKER"
export "$CC_VAR=$LLVM/$TRIPLE$API-clang" "$AR_VAR=$LLVM/llvm-ar" "$LINKER_VAR=$LLVM/$TRIPLE$API-clang"
export RUSTYTUBE_BUILD_ID="$(date -u +%Y%m%d%H%M%S)"
(cd "$QUEST" && cargo build --release --target "$TRIPLE")
cp "$QUEST/target/$TRIPLE/release/librustytube.so" "$WORK/lib/$ABI/"

# ----- Python (python.org's Android build) and the little "python" program -----
PYDIR="$WORK/python-$ARCH"
mkdir -p "$PYDIR"
tar xzf "$DEPS/python-$PY_VER-$PYARCH.tar.gz" -C "$PYDIR"
PREFIX="$PYDIR/prefix"
cp "$PREFIX"/lib/libpython3.14.so "$PREFIX"/lib/lib*_python.so "$WORK/lib/$ABI/"
"$LLVM/$TRIPLE$API-clang" -O2 -fPIE -pie -I "$PREFIX/include/python3.14" "$QUEST/pyrun.c" \
    -L "$PREFIX/lib" -lpython3.14 -o "$WORK/lib/$ABI/libpyrun.so"
"$LLVM/$TRIPLE$API-clang" -O2 -fPIE -pie -DYTDLP -I "$PREFIX/include/python3.14" "$QUEST/pyrun.c" \
    -L "$PREFIX/lib" -lpython3.14 -o "$WORK/lib/$ABI/libytdlp.so"

# ----- A small FFmpeg program for downloads -----
# yt-dlp needs the ffmpeg program to join a video's picture and sound into one file, to save
# audio and to add thumbnails. Only those parts are built (no network, no video encoders),
# into one self-contained program. Built once and kept in quest/.deps.
FF_VER=9.1
FF_OPTS=(
    --disable-everything --disable-autodetect --disable-doc --disable-debug --disable-network
    --disable-shared --enable-static --enable-pic --enable-zlib
    --disable-ffplay --enable-ffmpeg --enable-ffprobe
    --enable-avfilter --enable-swscale --enable-swresample
    --enable-protocol=file,pipe
    --enable-demuxer=ffmetadata,mov,matroska,mp3,aac,ogg,wav,flac,image2,webp_pipe,png_pipe,jpeg_pipe,image_webp_pipe,image_png_pipe,image_jpeg_pipe
    --enable-muxer=mp4,ipod,mov,matroska,webm,mp3,adts,ogg,opus,flac,image2,mjpeg,ffmetadata
    --enable-decoder=aac,opus,vorbis,mp3,flac,pcm_s16le,mjpeg,png,webp
    --enable-encoder=aac,mjpeg,png
    --enable-parser=aac,h264,hevc,vp8,vp9,av1,opus,vorbis,mpegaudio,flac,mjpeg,png,webp
    --enable-bsf=aac_adtstoasc,vp9_superframe,vp9_superframe_split,h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,av1_frame_split,null
    --enable-filter=scale,format,null,anull,aformat,aresample,copy,crop
)
FF_OUT="$DEPS/ffmpeg-$FF_VER-$ARCH-$(echo "${FF_OPTS[*]}" | sha256sum | cut -c1-8)"
if [ ! -x "$FF_OUT/ffmpeg" ]; then
    echo "building FFmpeg $FF_VER for $ABI (once, a few minutes)"
    FFSRC="$WORK/ffmpeg-src"
    mkdir -p "$FFSRC" && tar xJf "$DEPS/ffmpeg-$FF_VER.tar.xz" -C "$FFSRC" --strip-components=1
    case "$ARCH" in arm64) FFARCH=aarch64; FFASM=() ;; x86_64) FFARCH=x86_64; FFASM=(--disable-x86asm) ;; esac
    (cd "$FFSRC" && ./configure --prefix="$FFSRC/out" --target-os=android --arch="$FFARCH" --enable-cross-compile \
        --cc="$LLVM/$TRIPLE$API-clang" --cxx="$LLVM/$TRIPLE$API-clang++" --ar="$LLVM/llvm-ar" --nm="$LLVM/llvm-nm" \
        --ranlib="$LLVM/llvm-ranlib" --strip="$LLVM/llvm-strip" --pkg-config=false "${FFASM[@]}" "${FF_OPTS[@]}" >/dev/null \
        && make -j"$(nproc)" ffmpeg ffprobe >/dev/null 2>&1) || { echo "FFmpeg didn't build (see $FFSRC/ffbuild/config.log)"; exit 1; }
    mkdir -p "$FF_OUT"
    "$LLVM/llvm-strip" -o "$FF_OUT/ffmpeg" "$FFSRC/ffmpeg"
    "$LLVM/llvm-strip" -o "$FF_OUT/ffprobe" "$FFSRC/ffprobe"
    rm -rf "$FFSRC"
fi
# Android only runs programs from the app's library folder, named lib*.so. The app links
# them as "ffmpeg" and "ffprobe" in a folder on its PATH (see src/android.rs).
cp "$FF_OUT/ffmpeg" "$WORK/lib/$ABI/libffmpeg.so"
cp "$FF_OUT/ffprobe" "$WORK/lib/$ABI/libffprobe.so"
chmod 755 "$WORK/lib/$ABI/libffmpeg.so" "$WORK/lib/$ABI/libffprobe.so"

# QuickJS (a self-contained program) for yt-dlp's JavaScript checks.
cp "$DEPS/qjs-$QJS_VER-$PYARCH" "$WORK/lib/$ABI/libqjs.so"
chmod 755 "$WORK/lib/$ABI/libqjs.so" "$WORK/lib/$ABI/libpyrun.so" "$WORK/lib/$ABI/libytdlp.so"

# The video player: libmpv and FFmpeg from the mpv-android app (not its Java part, libplayer.so).
unzip -q -o "$DEPS/mpv-android-$MPV_VER-$ABI.apk" "lib/$ABI/*" -x "lib/$ABI/libplayer.so" -d "$WORK"

# ----- runtime.zip: Python's library, yt-dlp, its JavaScript solver and certifi -----
RT="$WORK/runtime"
LIBPY="$RT/python/lib/python3.14"
mkdir -p "$LIBPY"
cp -r "$PREFIX/lib/python3.14/." "$LIBPY/"
# Parts of Python a video app never uses.
rm -rf "$LIBPY"/{test,idlelib,tkinter,turtledemo,ensurepip,pydoc_data,lib2to3,__phello__} "$LIBPY"/config-3.14-*
find "$LIBPY" -name "__pycache__" -prune -exec rm -rf {} +
mkdir -p "$LIBPY/site-packages"
# (mutagen: yt-dlp uses it to put the thumbnail on downloaded audio as cover art)
for w in yt_dlp-2026.12.12 yt_dlp_ejs-0.9.0 certifi-2026.11.20 mutagen-1.48.1; do
    unzip -q -o "$DEPS/$w-py3-none-any.whl" -d "$LIBPY/site-packages"
done
# QuickJS (the only JavaScript engine on the Quest) needs ~17 s to prepare YouTube's player code.
# Turn on yt-dlp's own (normally off) cache of the prepared player, so that happens once per
# YouTube player update instead of for every video (then a video starts in ~4 s).
EJS="$LIBPY/site-packages/yt_dlp/extractor/youtube/jsc/_builtin/ejs.py"
grep -q "_ENABLE_PREPROCESSED_PLAYER_CACHE = False" "$EJS" || { echo "yt-dlp changed: check the player cache line in $EJS" >&2; exit 1; }
sed -i 's/_ENABLE_PREPROCESSED_PLAYER_CACHE = False/_ENABLE_PREPROCESSED_PLAYER_CACHE = True/' "$EJS"
# Pre-compile so the first starts are quick (python3.14 here makes the same files as on the Quest).
if command -v python3.14 >/dev/null; then
    python3.14 -m compileall -q -j0 --invalidation-mode unchecked-hash -d /runtime "$LIBPY" >/dev/null || true
fi
(cd "$RT" && zip -q -r -9 "$WORK/assets/runtime.zip" .)

# ----- The app's icon (the RustyTube logo) -----
ICONS="$WORK/icons"
if [ -x "$ROOT/target/release/rustytube" ]; then
    "$ROOT/target/release/rustytube" --write-icons "$ICONS" >/dev/null
else
    (cd "$ROOT" && cargo run --release -- --write-icons "$ICONS" >/dev/null)
fi
mkdir -p "$WORK/res/mipmap-xxxhdpi"
cp "$ICONS/256x256/apps/rustytube.png" "$WORK/res/mipmap-xxxhdpi/ic_launcher.png"

# ----- AndroidManifest.xml -----
sed -e "s/@VERSION_CODE@/$VERSION_CODE/" -e "s/@VERSION_NAME@/$VERSION_NAME/" -e "s/@API@/$API/" \
    "$QUEST/AndroidManifest.xml" > "$WORK/AndroidManifest.xml"

# ----- Put it together -----
"$BT/aapt2" compile --dir "$WORK/res" -o "$WORK/res.zip"
# Test builds (no release key) are "debuggable", so adb can read the app's log.
DEBUG_FLAG=(); [ -z "${QUEST_KEYSTORE:-}" ] && DEBUG_FLAG=(--debug-mode)
"$BT/aapt2" link "${DEBUG_FLAG[@]}" -o "$WORK/base.apk" -I "$PLATFORM" --manifest "$WORK/AndroidManifest.xml" \
    -A "$WORK/assets" "$WORK/res.zip" --min-sdk-version $API --target-sdk-version 34 \
    --version-code "$VERSION_CODE" --version-name "$VERSION_NAME" -0 zip
(cd "$WORK" && zip -q -r base.apk lib)
"$BT/zipalign" -f -p 4 "$WORK/base.apk" "$WORK/aligned.apk"

if [ -n "${QUEST_KEYSTORE:-}" ]; then
    KS="$QUEST_KEYSTORE"
    if [ -n "${QUEST_KEYSTORE_PASS_FILE:-}" ]; then KS_PASS="file:$QUEST_KEYSTORE_PASS_FILE"
    else KS_PASS="pass:${QUEST_KEYSTORE_PASS:?set QUEST_KEYSTORE_PASS or QUEST_KEYSTORE_PASS_FILE}"; fi
else
    KS="$HOME/.android/rustytube-debug.keystore"; KS_PASS="pass:android"
    if [ ! -f "$KS" ]; then
        mkdir -p "$(dirname "$KS")"
        keytool -genkeypair -keystore "$KS" -storepass android -keypass android -alias debug \
            -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=RustyTube debug" >/dev/null 2>&1
    fi
    echo "(signed with a debug key: fine for testing)"
fi
"$BT/apksigner" sign --ks "$KS" --ks-pass "$KS_PASS" --out "$OUT" "$WORK/aligned.apk"
rm -f "$OUT.idsig"
echo "made $OUT ($(du -h "$OUT" | cut -f1))"
