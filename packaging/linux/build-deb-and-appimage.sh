#!/usr/bin/env bash
# Build native Linux .deb and .AppImage packages for Russet (Photato on Rust).
# Usage: ./packaging/linux/build-deb-and-appimage.sh <version> <arch_label> <binary_path> <out_dir>
# Example: ./packaging/linux/build-deb-and-appimage.sh 1.0.0-rc1 linux-x64 target/x86_64-unknown-linux-gnu/release/russet-app dist
set -euo pipefail

VERSION="${1:?version required (e.g. 1.0.0-rc1)}"
ARCH_LABEL="${2:?arch label required (linux-x64 or linux-arm64)}"
BINARY_PATH="${3:?binary path required}"
OUT_DIR="${4:-dist}"

if [[ "$ARCH_LABEL" == *"arm64"* || "$ARCH_LABEL" == *"aarch64"* ]]; then
  DEB_ARCH="arm64"
  APPIMAGE_ARCH="aarch64"
else
  DEB_ARCH="amd64"
  APPIMAGE_ARCH="x86_64"
fi

# Debian package version must start with a digit and replace '-' prerelease cleanly with '~'
if [[ ! "$VERSION" =~ ^[0-9] ]]; then
  CARGO_VER="$(grep -m1 '^version = ' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/' || true)"
  if [[ "$CARGO_VER" =~ ^[0-9] ]]; then
    VERSION="$CARGO_VER"
  else
    VERSION="0.0.0-${VERSION}"
  fi
fi
DEB_VER="${VERSION//-/\~}"
ICON_SRC="crates/russet-app/assets/russet_icon_256.png"

mkdir -p "$OUT_DIR"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# ---------------------------------------------------------------------------
# 1. Native Debian (.deb) package
# ---------------------------------------------------------------------------
DEB_ROOT="$WORK_DIR/deb"
mkdir -p "$DEB_ROOT/DEBIAN" \
         "$DEB_ROOT/usr/bin" \
         "$DEB_ROOT/usr/share/applications" \
         "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps" \
         "$DEB_ROOT/usr/share/doc/russet"

install -m 0755 "$BINARY_PATH" "$DEB_ROOT/usr/bin/russet"
install -m 0644 "$ICON_SRC" "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/russet.png"
install -m 0644 LICENSE-MIT "$DEB_ROOT/usr/share/doc/russet/copyright"

cat > "$DEB_ROOT/usr/share/applications/ca.forensicintelligence.Russet.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Russet
GenericName=Photo Editor
Comment=Photato on Rust - Fast Pure-Rust Photo Editor with Photoshop 27.2 Parity
Exec=russet %F
Icon=russet
Terminal=false
Categories=Graphics;2DGraphics;RasterGraphics;Photography;
MimeType=image/png;image/jpeg;image/tiff;image/webp;image/gif;image/bmp;image/x-exr;image/vnd.adobe.photoshop;application/pdf;
StartupNotify=true
EOF

INSTALLED_KB="$(du -sk "$DEB_ROOT/usr" | awk '{print $1}')"
cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: russet
Version: ${DEB_VER}
Section: graphics
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Depends: libc6, libgtk-4-1 | libgtk-3-0, libwayland-client0 | libx11-6
Maintainer: FI Forensic Intelligence, Ltd. <russet@forensicintelligence.ca>
Homepage: https://github.com/FI-Forensic-Intelligence/Russet
Description: Russet (Photato on Rust) - Pure-Rust GPU photo editor
 High-precision raster, vector, typography, RAW, and PSD/PSB image editor
 written in 100% pure Rust with native GTK4/wgpu rendering.
EOF

DEB_OUT="$OUT_DIR/russet_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
echo "Built Debian package: $DEB_OUT"

# ---------------------------------------------------------------------------
# 2. Portable AppImage (if appimagetool is available on PATH or downloadable)
# ---------------------------------------------------------------------------
APPDIR="$WORK_DIR/Russet.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
install -m 0755 "$BINARY_PATH" "$APPDIR/usr/bin/russet"
install -m 0644 "$ICON_SRC" "$APPDIR/russet.png"
install -m 0644 "$ICON_SRC" "$APPDIR/usr/share/icons/hicolor/256x256/apps/russet.png"
cp "$DEB_ROOT/usr/share/applications/ca.forensicintelligence.Russet.desktop" "$APPDIR/ca.forensicintelligence.Russet.desktop"
cp "$DEB_ROOT/usr/share/applications/ca.forensicintelligence.Russet.desktop" "$APPDIR/usr/share/applications/ca.forensicintelligence.Russet.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/russet" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if command -v appimagetool >/dev/null 2>&1; then
  APPIMAGE_OUT="$OUT_DIR/Russet-${VERSION}-${APPIMAGE_ARCH}.AppImage"
  ARCH="$APPIMAGE_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 appimagetool "$APPDIR" "$APPIMAGE_OUT"
  chmod +x "$APPIMAGE_OUT"
  echo "Built AppImage: $APPIMAGE_OUT"
else
  echo "Note: appimagetool not found on PATH; skipped .AppImage generation (.deb built cleanly)."
fi
