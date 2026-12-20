#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
# Build Linux .deb + AppImage via cargo-packager (equivalent packaging).
# Version from Cargo.toml only.
VERSION=$(sed -n 's/^version = "\(.*\)".*/\1/p' Cargo.toml | head -1)
NAME="Nebula-${VERSION}-x86_64"
OUT=dist
mkdir -p "$OUT"
cargo build --release --locked

# .deb
cargo packager -f deb -r -o "$OUT"
DEB="$OUT/nebula-launcher_${VERSION}_amd64.deb"
[ -f "$DEB" ] && mv "$DEB" "$OUT/Nebula-${VERSION}-x86_64.deb"

# AppImage (cargo-packager; fix AppRun perms + appimagetool fallback if needed)
APP=$OUT/.cargo-packager/appimage
cargo packager -f appimage -r -o "$OUT" || true
IMG="$OUT/nebula-launcher_${VERSION}_x86_64.AppImage"
if [ ! -f "$IMG" ]; then
    D="$APP/nebula-launcher.AppDir"
    mkdir -p "$D/usr/share/metainfo"
    cp packaging/linux/com.nebula.launcher.metainfo.xml "$D/usr/share/metainfo/nebula-launcher.appdata.xml"
    chmod -R a+rX "$D" 2>/dev/null || true
    chmod a+x "$D/AppRun" 2>/dev/null || true
    TOOL=appimagetool
    SCRATCH=""
    if ! command -v "$TOOL" >/dev/null 2>&1; then
        PLUG="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage/linuxdeploy-plugin-appimage.AppImage"
        SCRATCH=$(mktemp -d)
        trap 'rm -rf "${SCRATCH:-}"' EXIT
        (cd "$SCRATCH" && "$PLUG" --appimage-extract >/dev/null)
        TOOL="$SCRATCH/squashfs-root/usr/bin/appimagetool"
    fi
    "$TOOL" --no-check-permissions "$D" "$IMG"
fi
if [ ! -f "$IMG" ]; then
    echo "ERROR: AppImage was not produced at $IMG" >&2
    exit 1
fi
mv "$IMG" "$OUT/Nebula-${VERSION}-x86_64.AppImage"

echo "Outputs in $OUT:"
ls -la "$OUT"
