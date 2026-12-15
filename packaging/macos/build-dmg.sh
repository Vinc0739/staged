#!/usr/bin/env bash
# Baut eine universelle Staged.app (arm64 + x86_64), ein .dmg und ein Zip der App.
# Aufruf: packaging/macos/build-dmg.sh <version>
# Erwartet target/aarch64-apple-darwin/release/staged, target/x86_64-apple-darwin/release/staged
# und dist/icons/*.png (make-icons.mjs).
# Signieren und Notarisieren nur mit APPLE_SIGNING_IDENTITY (zum Notarisieren zusätzlich
# APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD). Sonst ist die App nur ad hoc signiert:
# Gatekeeper verlangt dann einmal Rechtsklick > Öffnen.
set -euo pipefail
VERSION="${1:?version}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
APP="dist/Staged.app"
rm -rf "$APP" dist/Staged.iconset; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" dist
lipo -create -output "$APP/Contents/MacOS/staged" \
  target/aarch64-apple-darwin/release/staged target/x86_64-apple-darwin/release/staged
sed "s/@VERSION@/${VERSION}/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"

mkdir dist/Staged.iconset
for s in 16 32 128 256 512; do
  cp "dist/icons/$s.png" "dist/Staged.iconset/icon_${s}x${s}.png"
done
cp dist/icons/32.png   dist/Staged.iconset/icon_16x16@2x.png
cp dist/icons/64.png   dist/Staged.iconset/icon_32x32@2x.png
cp dist/icons/256.png  dist/Staged.iconset/icon_128x128@2x.png
cp dist/icons/512.png  dist/Staged.iconset/icon_256x256@2x.png
cp dist/icons/1024.png dist/Staged.iconset/icon_512x512@2x.png
iconutil -c icns dist/Staged.iconset -o "$APP/Contents/Resources/staged.icns"

if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  codesign --force --deep --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$APP"
else
  codesign --force --deep --sign - "$APP"
fi

DMG="dist/Staged-${VERSION}-macos-universal.dmg"
rm -f "$DMG"
STAGE="$(mktemp -d)"; cp -R "$APP" "$STAGE/"; ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "Staged" -srcfolder "$STAGE" -ov -format UDZO "$DMG"

if [[ -n "${APPLE_SIGNING_IDENTITY:-}" && -n "${APPLE_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
  codesign --force --sign "$APPLE_SIGNING_IDENTITY" "$DMG"
  xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" --wait
  xcrun stapler staple "$DMG"
fi
ditto -c -k --keepParent "$APP" "dist/Staged-${VERSION}-macos-universal.app.zip"
