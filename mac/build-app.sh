#!/bin/bash
# LucentOS.app bauen:  mac/build-app.sh [Pfad/zu/lucentos-core-arm64.img] [Ziel]
# Ohne Image wird es aus der Vorabversion „test“ geladen (braucht gh mit Zugriff aufs Repo).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
IMG="${1:-}"
DEST="${2:-$HERE/build}"
WORK="$HERE/build/work"
mkdir -p "$WORK" "$DEST"
if [ -z "$IMG" ]; then
  echo "== System-Image laden (Vorabversion „test“)"
  rm -f "$WORK/lucentos-core-arm64.img.xz" "$WORK/lucentos-core-arm64.img"
  gh release download test -R yStaticX2/lucentos-core -p lucentos-core-arm64.img.xz -D "$WORK"
  # xz gibt es auf dem Mac nicht von Haus aus – Python kann es
  python3 -c 'import lzma,shutil,sys; shutil.copyfileobj(lzma.open(sys.argv[1]), open(sys.argv[2],"wb"), 1<<20)' \
    "$WORK/lucentos-core-arm64.img.xz" "$WORK/lucentos-core-arm64.img"
  rm -f "$WORK/lucentos-core-arm64.img.xz"
  IMG="$WORK/lucentos-core-arm64.img"
fi
APP="$DEST/LucentOS.app"
echo "== $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$HERE/Info.plist" "$APP/Contents/Info.plist"
swiftc -O -swift-version 5 -target arm64-apple-macos13.0 -framework Virtualization -framework Cocoa \
  "$HERE/LucentOS.swift" -o "$APP/Contents/MacOS/LucentOS"
cp "$IMG" "$APP/Contents/Resources/lucentos-core-arm64.img"
[ -f "$HERE/LucentOS.icns" ] && cp "$HERE/LucentOS.icns" "$APP/Contents/Resources/"
codesign --force --sign - --entitlements "$HERE/LucentOS.entitlements" --options runtime "$APP"
codesign -dv --entitlements - "$APP" 2>&1 | grep -E 'Identifier|virtualization' || true
du -sh "$APP"
echo "fertig: $APP"
