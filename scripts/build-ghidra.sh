#!/usr/bin/env bash
# Packs Ghidra (official release) + its native programs built for this CPU + a JDK
# into one tree that runs from any folder: the Kyanite Store unpacks it into
# ~/.local/opt/ghidra. Ghidra ships no linux_arm_64 natives, only those are compiled.
#
#   JAVA_HOME=/path/to/jdk25 scripts/build-ghidra.sh      # output in ./dist
#
# Result: $OUT/kyanite-ghidra-<arch>.tar.xz (+ .sha256), layout:
#   ghidra/     the release      jdk/    the JDK      java.args   JVM options
# Needs: JDK 25 (JAVA_HOME), gcc, g++, make, curl, unzip, xz, internet.
# GRADLE=/path/to/gradle replaces the wrapper of the release.
set -euo pipefail

GHIDRA_VERSION="${GHIDRA_VERSION:-12.2}"
GHIDRA_DATE="${GHIDRA_DATE:-20261016}"
GHIDRA_SHA256="${GHIDRA_SHA256:-2c2cd776db3c1f6a097ba418922378ac3649cadd5e844a6f5f088ae628a7be67}"
: "${JAVA_HOME:?set JAVA_HOME to a JDK 25}"
WORK="${WORK:-$PWD/ghidra-build}"
OUT="${OUT:-$PWD/dist}"
case "$(uname -m)" in
  aarch64) PLATFORM=linux_arm_64 ;;
  x86_64)  PLATFORM=linux_x86_64 ;;
  *) echo "unsupported CPU: $(uname -m)"; exit 1 ;;
esac

mkdir -p "$WORK" "$OUT"
WORK="$(cd "$WORK" && pwd)"; OUT="$(cd "$OUT" && pwd)"
ROOT="$WORK/root"
rm -rf "$ROOT"; mkdir -p "$ROOT"

# ---------------------------------------------------------------- release
ZIP="$WORK/ghidra_${GHIDRA_VERSION}_${GHIDRA_DATE}.zip"
[ -f "$ZIP" ] || curl -fL --retry 3 -o "$ZIP" \
  "https://github.com/NationalSecurityAgency/ghidra/releases/download/Ghidra_${GHIDRA_VERSION}_build/ghidra_${GHIDRA_VERSION}_PUBLIC_${GHIDRA_DATE}.zip"
echo "$GHIDRA_SHA256  $ZIP" | sha256sum -c -
unzip -q "$ZIP" -d "$ROOT"
mv "$ROOT/ghidra_${GHIDRA_VERSION}_PUBLIC" "$ROOT/ghidra"
G="$ROOT/ghidra"

# ---------------------------------------------------------------- natives
( cd "$G/support/gradle"
  if [ -n "${GRADLE:-}" ]; then "$GRADLE" --no-daemon buildNatives
  else bash ./gradlew --no-daemon buildNatives; fi )

# the decompiler and the SLEIGH compiler are what Ghidra cannot work without
for p in decompile sleigh; do
  f="$(find "$G/Ghidra/Features/Decompiler" -path "*$PLATFORM/$p" -type f | head -1)"
  [ -n "$f" ] && [ -x "$f" ] || { echo "native '$p' for $PLATFORM was not built"; exit 1; }
  echo "native: ${f#"$G"/}"
done

# ---------------------------------------------------------------- slim down
# natives of other systems are useless here
find "$G" -type d \( -name 'win_*' -o -name 'mac_*' -o -name 'linux_*' \) -path '*/os/*' \
  ! -name "$PLATFORM" -prune -exec rm -rf {} +
rm -rf "$G/support/gradle/.gradle" "$G/support/gradle/build"
# object files of the build; the programs stay in build/os
find "$G/Ghidra/Features/Decompiler/build" -mindepth 1 -maxdepth 1 ! -name os -exec rm -rf {} +

# ---------------------------------------------------------------- JDK
cp -a "$(readlink -f "$JAVA_HOME")" "$ROOT/jdk"
rm -rf "$ROOT/jdk/jmods" "$ROOT/jdk/lib/src.zip"

# ---------------------------------------------------------------- JVM options
# Taken from support/launch.properties, so Java runs directly without the shell
# scripts of Ghidra (in Kyanite the shell is brush).
sed -n -E 's/^VMARGS(_LINUX)?=//p' "$G/support/launch.properties" | tr -d '\r' > "$ROOT/java.args"

# ---------------------------------------------------------------- check
CP="$G/Ghidra/Framework/Utility/lib/Utility.jar"
[ -f "$CP" ] || { echo "Utility.jar not found"; exit 1; }
# headless analysis of a real program with the bundled JDK and the built natives
T="$(mktemp -d)"
"$ROOT/jdk/bin/java" @"$ROOT/java.args" -Djava.awt.headless=true -cp "$CP" ghidra.Ghidra \
  ghidra.app.util.headless.AnalyzeHeadless "$T" smoke -import /bin/true -deleteProject \
  2>&1 | tee "$T/log"
grep -q 'Analysis succeeded' "$T/log" || { echo "headless analysis failed"; exit 1; }
rm -rf "$T"

# ---------------------------------------------------------------- pack
cat > "$ROOT/BUILD-INFO.txt" <<EOT
Ghidra $GHIDRA_VERSION ($PLATFORM natives built here) with $("$ROOT/jdk/bin/java" -version 2>&1 | head -1).
Built by scripts/build-ghidra.sh of StringManolo/KyaniteDesktop on $(. /etc/os-release; echo "$PRETTY_NAME").
Needs glibc >= $(ldd --version | head -1 | awk '{print $NF}').
EOT
TARBALL="$OUT/kyanite-ghidra-$(uname -m).tar.xz"
tar -C "$ROOT" --owner=0 --group=0 --numeric-owner -cf - . | xz -6 -T0 > "$TARBALL"
( cd "$OUT" && sha256sum "$(basename "$TARBALL")" > "$(basename "$TARBALL").sha256" )
ls -l "$TARBALL"; du -sh "$ROOT"
