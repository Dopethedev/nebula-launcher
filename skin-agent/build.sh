#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
JDK_BIN="${JDK_BIN:-}"
if [ -z "$JDK_BIN" ]; then
  if command -v javac >/dev/null 2>&1; then
    JDK_BIN="$(dirname "$(command -v javac)")"
  else
    JDK_BIN="$(dirname "$(find "$HOME/.local/share/nebulalauncher/minecraft/runtime" -name javac -type f | head -n 1)")"
  fi
fi

BUILD="$(mktemp -d)"
trap 'rm -rf "$BUILD"' EXIT

"$JDK_BIN/javac" --release 8 -d "$BUILD/checker" \
  "$ROOT/src/main/java/com/mojang/authlib/yggdrasil/TextureUrlChecker.java"

"$JDK_BIN/javac" --release 8 -d "$BUILD/jar" \
  "$ROOT/src/main/java/dev/nebula/skinagent/SkinAgent.java"

cp "$BUILD/checker/com/mojang/authlib/yggdrasil/TextureUrlChecker.class" \
  "$BUILD/jar/dev/nebula/skinagent/TextureUrlChecker.class.bin"

mkdir -p "$ROOT/dist"
if "$JDK_BIN/jar" --help 2>&1 | grep -q -- '--date'; then
  mkdir -p "$BUILD/jar/META-INF"
  awk '{sub(/\r$/,""); if (length($0) > 0) printf "%s\r\n", $0}' "$ROOT/MANIFEST.MF" > "$BUILD/jar/META-INF/MANIFEST.MF"
  printf '\r\n' >> "$BUILD/jar/META-INF/MANIFEST.MF"
  "$JDK_BIN/jar" --create --no-manifest \
    --file="$ROOT/dist/nebula-skin-agent.jar" \
    --date=2026-01-01T00:00:00Z \
    -C "$BUILD/jar" META-INF/MANIFEST.MF -C "$BUILD/jar" dev
else
  "$JDK_BIN/jar" cfm "$ROOT/dist/nebula-skin-agent.jar" "$ROOT/MANIFEST.MF" -C "$BUILD/jar" .
fi
ls -lh "$ROOT/dist/nebula-skin-agent.jar"
