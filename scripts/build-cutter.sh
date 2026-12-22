#!/usr/bin/env bash
# Builds Cutter (with the Rizin of its submodule) into a self-contained tree that
# runs from any folder: the Kyanite Store unpacks it into ~/.local/opt/cutter.
#
#   scripts/build-cutter.sh                      # CUTTER_TAG=v2.5.0, output in ./dist
#   CUTTER_TAG=v2.5.0 OUT=/tmp/out scripts/build-cutter.sh
#
# Result: $OUT/kyanite-cutter-<arch>.tar.xz (+ .sha256), layout:
#   usr/bin/cutter  usr/bin/rizin ...   (RPATH $ORIGIN/../lib, no LD_LIBRARY_PATH)
#   usr/bin/qt.conf                     (Qt plugins live in usr/plugins)
#   usr/lib/                            (Rizin, Qt 6, graphviz and every other library
#                                        except the glibc ones)
#   usr/share/...                       (Cutter resources, .desktop and icon)
# Cutter built with CUTTER_APPIMAGE_BUILD finds its resources relative to the
# executable (<root>/usr/bin/cutter), and Rizin with -Dportable=true (set by
# CUTTER_ENABLE_PACKAGING) finds its plugins relative to its libraries.
#
# Needs (Ubuntu 24.04 / Debian 13): build-essential cmake ninja-build meson patchelf
# pkgconf git libzip-dev zlib1g-dev qt6-base-dev qt6-tools-dev qt6-tools-dev-tools
# libqt6svg6-dev libqt6core5compat6-dev libqt6svgwidgets6 qt6-l10n-tools
# libgraphviz-dev libqt6opengl6-dev libgl-dev
# The glibc of the build machine is the minimum glibc of the target.
set -euo pipefail

CUTTER_TAG="${CUTTER_TAG:-v2.5.0}"
WORK="${WORK:-$PWD/cutter-build}"
OUT="${OUT:-$PWD/dist}"
JOBS="${JOBS:-$(nproc)}"
ARCH="${ARCH:-$(uname -m)}"
ROOT="$WORK/root"            # becomes the tarball
SRC="$WORK/src"
BUILD="$WORK/build"

mkdir -p "$WORK" "$OUT"
WORK="$(cd "$WORK" && pwd)"; OUT="$(cd "$OUT" && pwd)"
ROOT="$WORK/root"; SRC="$WORK/src"; BUILD="$WORK/build"

# ---------------------------------------------------------------- source
if [ ! -d "$SRC/.git" ]; then
  git clone --depth 1 --branch "$CUTTER_TAG" --recurse-submodules --shallow-submodules \
    https://github.com/rizinorg/cutter "$SRC"
fi

# ---------------------------------------------------------------- build
rm -rf "$ROOT"
cmake -S "$SRC" -B "$BUILD" -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$ROOT/usr" \
  -DCUTTER_QT=6 \
  -DCUTTER_USE_BUNDLED_RIZIN=ON \
  -DCUTTER_ENABLE_PYTHON=OFF \
  -DCUTTER_ENABLE_PYTHON_BINDINGS=OFF \
  -DCUTTER_ENABLE_KSYNTAXHIGHLIGHTING=OFF \
  -DCUTTER_ENABLE_GRAPHVIZ=ON \
  -DCUTTER_APPIMAGE_BUILD=ON \
  -DCUTTER_ENABLE_PACKAGING=ON \
  -DCUTTER_INCLUDE_GIT_HASH=OFF
cmake --build "$BUILD" -j "$JOBS"
cmake --install "$BUILD"

USR="$ROOT/usr"
[ -x "$USR/bin/cutter" ] || { echo "usr/bin/cutter was not installed"; exit 1; }

# ---------------------------------------------------------------- slim down
rm -rf "$USR/include" "$USR/lib/pkgconfig" "$USR/lib/cmake" "$USR/share/man" \
       "$USR/share/doc" "$USR/share/bash-completion" "$USR/share/zsh" "$USR/share/fish"
find "$USR" -name '*.a' -delete
rm -f "$USR/bin/rz-test"

# ---------------------------------------------------------------- bundle
scripts_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
"$scripts_dir/bundle-tree.sh" "$USR"

# ---------------------------------------------------------------- checks
env -u LD_LIBRARY_PATH QT_QPA_PLATFORM=offscreen "$USR/bin/cutter" --version
env -u LD_LIBRARY_PATH "$USR/bin/rizin" -v

# ---------------------------------------------------------------- pack
cat > "$ROOT/BUILD-INFO.txt" <<EOF
Cutter $CUTTER_TAG (Rizin from its submodule), Qt 6, Graphviz, no Python.
Built by scripts/build-cutter.sh of StringManolo/KyaniteDesktop on $(. /etc/os-release; echo "$PRETTY_NAME") $ARCH.
Needs glibc >= $(ldd --version | head -1 | awk '{print $NF}').
EOF
TARBALL="$OUT/kyanite-cutter-$ARCH.tar.xz"
tar -C "$ROOT" --owner=0 --group=0 --numeric-owner -cf - . | xz -9e -T0 > "$TARBALL"
( cd "$OUT" && sha256sum "$(basename "$TARBALL")" > "$(basename "$TARBALL").sha256" )
ls -l "$TARBALL"; du -sh "$ROOT"
