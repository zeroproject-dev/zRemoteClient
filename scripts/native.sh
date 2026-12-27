#!/usr/bin/env bash
# Build in an isolated prefix. Caller supplies OpenSSL headers and a C toolchain.
set -euo pipefail
cd "$(dirname "$0")/.."
read -r tag revision < lab/freerdp.lock
[[ "$tag" =~ ^3\.[0-9]+\.[0-9]+$ && "$revision" =~ ^[0-9a-f]{40}$ ]]
root="${LAB_ROOT:-$PWD/.lab}"
src="${FREERDP_SRC:-$root/$tag-src}"
build="$root/$tag-build"
prefix="$root/$tag"
# Keep the adapter name in sync with app/src/native.rs. Let the pinned
# FreeRDP build select its native audio and video backends on Darwin.
platform=$(uname -s)
case "$platform" in
  Darwin)
    alsa=OFF
    artifact="$prefix/zrc-adapter.dylib"
    extra=(-dynamiclib -fPIC -Wl,-rpath,@loader_path/lib)
    if [[ -z "${OPENSSL_ROOT_DIR:-}" ]] && command -v brew >/dev/null 2>&1; then
      OPENSSL_ROOT_DIR=$(pkg-config --variable=prefix openssl 2>/dev/null || brew --prefix openssl@3 2>/dev/null || true)
    fi
    if [[ -n "${OPENSSL_ROOT_DIR:-}" ]]; then
      export OPENSSL_ROOT_DIR
      export PKG_CONFIG_PATH="$OPENSSL_ROOT_DIR/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    fi
    # FreeRDP includes <opus/opus.h>. Homebrew's Cflags point inside that directory.
    if pkg-config --exists opus; then
      export CPATH="$(pkg-config --variable=includedir opus)${CPATH:+:$CPATH}"
      export LIBRARY_PATH="$(pkg-config --variable=libdir opus)${LIBRARY_PATH:+:$LIBRARY_PATH}"
    fi
    ;;
  Linux)
    alsa=ON
    artifact="$prefix/zrc-adapter.so"
    # Resolve the development prefix and staged usr/bin relative to the adapter.
    extra=(-shared -fPIC '-Wl,-rpath,$ORIGIN/lib:$ORIGIN/../lib')
    ;;
  *) echo 'Use Linux or macOS for this build' >&2; exit 2 ;;
esac
if [ ! -d "$src/.git" ]; then
  git clone --quiet --branch "$tag" --depth 1 https://github.com/FreeRDP/FreeRDP.git "$src"
fi
test "$(git -C "$src" rev-parse HEAD)" = "$revision"
test -z "$(git -C "$src" status --porcelain)"
cups=OFF
if command -v cups-config >/dev/null 2>&1; then cups=ON; fi
cups="${WITH_CUPS:-$cups}"
openh264=OFF
if [[ "$platform" == Linux ]] && pkg-config --exists openh264; then openh264=ON; fi
openh264="${WITH_OPENH264:-$openh264}"
if [ "$cups" = ON ]; then extra+=(-DZRC_WITH_CUPS); fi
cmake -S "$src" -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
  -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=ON -DWITH_SERVER=OFF -DWITH_CLIENT=OFF \
  -DWITH_CLIENT_COMMON=ON -DWITH_CLIENT_CHANNELS=ON -DWITH_CHANNELS=ON -DWITH_FFMPEG=OFF \
  -DWITH_OPENH264="$openh264" -DWITH_SWSCALE=OFF -DWITH_WINPR_TOOLS=OFF -DWITH_WINPR_JSON=OFF \
  -DWITH_URIPARSER=OFF -DWITH_AAD=OFF -DWITH_WEBVIEW=OFF -DBUILD_TESTING=OFF -DWITH_FUSE=OFF \
  -DWITH_PCSC=OFF -DWITH_CUPS="$cups" -DCHANNEL_PRINTER_CLIENT="$cups" -DWITH_X11=OFF -DWITH_WAYLAND=OFF -DWITH_MANPAGES=OFF \
  -DWITH_ALSA="$alsa" -DWITH_OSS=OFF -DWITH_PULSE=OFF -DWITH_FAAC=OFF -DWITH_FAAD2=OFF -DWITH_KRB5=OFF \
  -DCHANNEL_URBDRC=OFF -DCHANNEL_URBDRC_CLIENT=OFF -DWITH_VERBOSE_WINPR_ASSERT=OFF -DWITH_CLIENT_SDL=OFF
cmake --build "$build" --parallel "${JOBS:-4}"
cmake --install "$build"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
# shellcheck disable=SC2046
cc -O2 "${extra[@]}" lab/rdp/adapter.c -o "$artifact" \
  $(pkg-config --libs --cflags freerdp-client3 freerdp3 winpr3 openssl)
printf '%s\n' "$artifact"
