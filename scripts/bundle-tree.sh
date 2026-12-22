#!/usr/bin/env bash
# Makes the tree <root>/usr self-contained: copies into usr/lib every shared library
# its ELF files need (except the glibc ones), the Qt 6 plugins into usr/plugins
# (+ usr/bin/qt.conf), and points every ELF to usr/lib with a relative RPATH.
#
#   scripts/bundle-tree.sh <root>/usr
#
# Used by build-cutter.sh. Needs patchelf, ldd, python3 and Qt 6 (qmake6).
set -euo pipefail

USR="$(cd "${1:?usage: bundle-tree.sh <root>/usr}" && pwd)"

# ---------------------------------------------------------------- Qt plugins
QT_PLUGINS="$(qmake6 -query QT_INSTALL_PLUGINS 2>/dev/null || true)"
if [ -z "$QT_PLUGINS" ] || [ ! -d "$QT_PLUGINS/platforms" ]; then
  QT_PLUGINS="$(dirname "$(dirname "$(find /usr/lib -path '*qt6/plugins/platforms/libqxcb.so' | head -1)")")"
fi
echo "Qt plugins: $QT_PLUGINS"
mkdir -p "$USR/plugins" "$USR/bin"
for d in xcbglintegrations imageformats iconengines tls; do
  [ -d "$QT_PLUGINS/$d" ] && cp -a "$QT_PLUGINS/$d" "$USR/plugins/"
done
# only X11 (the desktop is X11) and offscreen (for tests); no wayland, eglfs, vnc...
mkdir -p "$USR/plugins/platforms" "$USR/plugins/platforminputcontexts"
for f in libqxcb.so libqoffscreen.so; do cp -a "$QT_PLUGINS/platforms/$f" "$USR/plugins/platforms/"; done
# compose keys yes, ibus (dbus + glib) no
cp -a "$QT_PLUGINS/platforminputcontexts/libcomposeplatforminputcontextplugin.so" "$USR/plugins/platforminputcontexts/" 2>/dev/null || true
# formats nobody needs here, each one pulls more libraries
rm -f "$USR/plugins/imageformats/libqjp2.so" "$USR/plugins/imageformats/libqtiff.so" \
      "$USR/plugins/imageformats/libqwebp.so" "$USR/plugins/imageformats/libqmng.so" \
      "$USR/plugins/imageformats/libqtga.so" "$USR/plugins/imageformats/libqicns.so" \
      "$USR/plugins/imageformats/libqwbmp.so" "$USR/plugins/imageformats/libqpdf.so" 2>/dev/null || true
cat > "$USR/bin/qt.conf" <<'EOF'
[Paths]
Prefix = ..
Plugins = plugins
EOF

# ---------------------------------------------------------------- libraries
# What must come from the glibc of the target (and the dynamic loader).
is_core() {
  case "$(basename "$1")" in
    ld-linux-*|linux-vdso*|libc.so*|libm.so*|libdl.so*|libpthread.so*|librt.so*|\
    libutil.so*|libresolv.so*|libnsl.so*|libanl.so*|libBrokenLocale.so*) return 0;;
  esac
  return 1
}

elf_files() {
  find "$USR" -type f ! -name '*.conf' ! -name '*.png' ! -name '*.svg' ! -name '*.txt' -print0 |
  while IFS= read -r -d '' f; do
    [ "$(head -c4 "$f" 2>/dev/null | od -An -c | tr -d ' ')" = '177ELF' ] && printf '%s\n' "$f"
  done
}

mkdir -p "$USR/lib"
# ldd of a file shows the libraries of its dependencies too, but only those it can find:
# the ones copied in the previous pass are found through LD_LIBRARY_PATH, so repeat until
# nothing new is added.
for pass in 1 2 3 4 5 6 7 8; do
  added=0
  while IFS= read -r f; do
    while IFS= read -r lib; do
      [ -n "$lib" ] || continue
      is_core "$lib" && continue
      base="$(basename "$lib")"
      if [ ! -e "$USR/lib/$base" ]; then
        cp -L "$lib" "$USR/lib/$base"; added=1
      fi
    done < <(LD_LIBRARY_PATH="$USR/lib" ldd "$f" 2>/dev/null | awk '/=> \// {print $3}')
  done < <(elf_files)
  [ "$added" = 1 ] || break
done

# ---------------------------------------------------------------- RPATH
rel() { python3 -c 'import os,sys; print(os.path.relpath(sys.argv[1], sys.argv[2]))' "$1" "$2"; }
while IFS= read -r f; do
  d="$(dirname "$f")"
  r="$(rel "$USR/lib" "$d")"
  if [ "$r" = "." ]; then rp='$ORIGIN'; else rp="\$ORIGIN/$r"; fi
  chmod u+w "$f"
  # --force-rpath: DT_RPATH (not RUNPATH) also applies to the dependencies of the libraries
  patchelf --force-rpath --set-rpath "$rp" "$f" 2>/dev/null || true
done < <(elf_files)

while IFS= read -r f; do strip --strip-unneeded "$f" 2>/dev/null || true; done < <(elf_files)

# ---------------------------------------------------------------- check
missing=0
while IFS= read -r f; do
  if env -u LD_LIBRARY_PATH ldd "$f" 2>/dev/null | grep -q 'not found'; then
    echo "MISSING libraries for $f:"; env -u LD_LIBRARY_PATH ldd "$f" | grep 'not found'; missing=1
  fi
done < <(elf_files)
[ "$missing" = 0 ] || { echo "the tree is not self-contained"; exit 1; }
echo "bundled: $(find "$USR/lib" -maxdepth 1 -name '*.so*' | wc -l) libraries, $(du -sh "$USR" | cut -f1)"
