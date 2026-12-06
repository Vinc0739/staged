#!/usr/bin/env bash
# Builds Staged-<version>-x86_64.AppImage and a .tar.gz from target/release/staged.
# Usage: packaging/linux/build-appimage.sh <version> ; expects dist/icons from make-icons.mjs.
set -euo pipefail
VERSION="${1:?version}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
mkdir -p dist
APPDIR="$ROOT/dist/AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m755 target/release/staged "$APPDIR/usr/bin/staged"
install -m644 packaging/linux/staged.desktop "$APPDIR/usr/share/applications/staged.desktop"
install -m644 dist/icons/256.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/staged.png"

# tar.gz: binary + desktop file + icon + license
TAR="staged-${VERSION}-linux-x86_64"
rm -rf "dist/$TAR"; mkdir -p "dist/$TAR"
cp target/release/staged LICENSE README.md packaging/linux/staged.desktop "dist/$TAR/"
cp dist/icons/256.png "dist/$TAR/staged.png"
tar -C dist -czf "dist/$TAR.tar.gz" "$TAR"

# AppImage via linuxdeploy (bundles shared libraries; libvulkan/libGL stay host-provided).
curl -fsSL -o dist/linuxdeploy https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20240109-1/linuxdeploy-x86_64.AppImage
chmod +x dist/linuxdeploy
ARCH=x86_64 LINUXDEPLOY_OUTPUT_VERSION="$VERSION" APPIMAGE_EXTRACT_AND_RUN=1 dist/linuxdeploy \
  --appdir "$APPDIR" \
  --desktop-file packaging/linux/staged.desktop \
  --icon-file dist/icons/256.png --icon-filename staged \
  --exclude-library 'libvulkan*' --exclude-library 'libGL*' --exclude-library 'libEGL*' \
  --output appimage
mv Staged-*.AppImage "dist/Staged-${VERSION}-x86_64.AppImage" 2>/dev/null || mv ./*.AppImage "dist/Staged-${VERSION}-x86_64.AppImage"
