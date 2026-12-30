#!/usr/bin/env bash
set -euo pipefail

# Build Linux release packages (.rpm, .deb, .AppImage) for Zelo into dist/
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(awk -F'"' '/^version *=/{print $2; exit}' Cargo.toml)"
ARCH="$(uname -m)"
DEB_ARCH="amd64"
[[ "$ARCH" == "aarch64" ]] && DEB_ARCH="arm64"
DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$DIST_DIR"

FORMATS="${*:-rpm deb appimage}"

echo "[zelo-pkg] Building release binary (v${VERSION}, ${ARCH})..."
cargo build --release --bin zelo
BIN="$ROOT_DIR/target/release/zelo"

build_deb() {
  echo "[zelo-pkg] Packaging .deb (${DEB_ARCH})..."
  if command -v cargo-deb >/dev/null 2>&1; then
    cargo deb --no-build --output "$DIST_DIR/zelo_${VERSION}_${DEB_ARCH}.deb"
  elif command -v dpkg-deb >/dev/null 2>&1; then
    local stage="$DIST_DIR/.stage-deb"
    rm -rf "$stage"
    mkdir -p "$stage/DEBIAN" \
      "$stage/usr/bin" \
      "$stage/usr/share/applications" \
      "$stage/usr/share/metainfo" \
      "$stage/usr/share/polkit-1/actions" \
      "$stage/usr/share/icons/hicolor/256x256/apps"
    install -Dm755 "$BIN" "$stage/usr/bin/zelo"
    install -Dm644 packaging/linux/zelo.desktop "$stage/usr/share/applications/zelo.desktop"
    install -Dm644 packaging/linux/io.zelo.desktop.metainfo.xml "$stage/usr/share/metainfo/io.zelo.desktop.metainfo.xml"
    install -Dm644 packaging/linux/io.zelo.desktop.policy "$stage/usr/share/polkit-1/actions/io.zelo.desktop.policy"
    install -Dm644 assets/zelo.png "$stage/usr/share/icons/hicolor/256x256/apps/zelo.png"
    cat > "$stage/DEBIAN/control" <<EOF
Package: zelo
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Zelo Contributors
Depends: libvulkan1, libwayland-client0, libxkbcommon0
Recommends: ffmpeg
Description: High-density native GPU-accelerated Rust desktop workspace for Zalo (GPUI)
EOF
    dpkg-deb --build --root-owner-group "$stage" "$DIST_DIR/zelo_${VERSION}_${DEB_ARCH}.deb"
    rm -rf "$stage"
  else
    echo "[zelo-pkg] SKIP .deb: install cargo-deb or dpkg-deb"
  fi
}

build_rpm() {
  echo "[zelo-pkg] Packaging .rpm (${ARCH})..."
  if command -v cargo-generate-rpm >/dev/null 2>&1; then
    cargo generate-rpm --output "$DIST_DIR"
  elif command -v rpmbuild >/dev/null 2>&1; then
    local top="$DIST_DIR/.rpmbuild"
    rm -rf "$top"
    mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
    cat > "$top/SPECS/zelo.spec" <<EOF
Name:           zelo
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        High-density native Rust desktop workspace for Zalo
License:        GPL-3.0-only
Requires:       vulkan-loader, libxkbcommon
Recommends:     ffmpeg-free
%global debug_package %{nil}

%description
Zelo is a high-density native GPU-accelerated Rust desktop workspace for Zalo built with GPUI.
Based on open-source Zalux (GPL-3.0-only).

%install
install -Dm755 "$BIN" %{buildroot}/usr/bin/zelo
install -Dm644 "$ROOT_DIR/packaging/linux/zelo.desktop" %{buildroot}/usr/share/applications/zelo.desktop
install -Dm644 "$ROOT_DIR/packaging/linux/io.zelo.desktop.metainfo.xml" %{buildroot}/usr/share/metainfo/io.zelo.desktop.metainfo.xml
install -Dm644 "$ROOT_DIR/packaging/linux/io.zelo.desktop.policy" %{buildroot}/usr/share/polkit-1/actions/io.zelo.desktop.policy
install -Dm644 "$ROOT_DIR/assets/zelo.png" %{buildroot}/usr/share/icons/hicolor/256x256/apps/zelo.png

%files
/usr/bin/zelo
/usr/share/applications/zelo.desktop
/usr/share/metainfo/io.zelo.desktop.metainfo.xml
/usr/share/polkit-1/actions/io.zelo.desktop.policy
/usr/share/icons/hicolor/256x256/apps/zelo.png
EOF
    rpmbuild --define "_topdir $top" -bb "$top/SPECS/zelo.spec"
    find "$top/RPMS" -name '*.rpm' -exec cp -f {} "$DIST_DIR/" \;
    rm -rf "$top"
  else
    echo "[zelo-pkg] SKIP .rpm: install cargo-generate-rpm or rpm-build"
  fi
}

build_appimage() {
  echo "[zelo-pkg] Packaging .AppImage (${ARCH})..."
  local appdir="$DIST_DIR/Zelo.AppDir"
  rm -rf "$appdir"
  mkdir -p "$appdir/usr/bin" \
    "$appdir/usr/share/applications" \
    "$appdir/usr/share/metainfo" \
    "$appdir/usr/share/icons/hicolor/256x256/apps"
  install -Dm755 "$BIN" "$appdir/usr/bin/zelo"
  install -Dm644 packaging/linux/zelo.desktop "$appdir/zelo.desktop"
  install -Dm644 packaging/linux/zelo.desktop "$appdir/usr/share/applications/zelo.desktop"
  install -Dm644 packaging/linux/io.zelo.desktop.metainfo.xml "$appdir/usr/share/metainfo/io.zelo.desktop.metainfo.xml"
  install -Dm644 assets/zelo.png "$appdir/zelo.png"
  install -Dm644 assets/zelo.png "$appdir/usr/share/icons/hicolor/256x256/apps/zelo.png"
  cat > "$appdir/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/zelo" "$@"
EOF
  chmod +x "$appdir/AppRun"

  if command -v appimagetool >/dev/null 2>&1; then
    ARCH="$ARCH" appimagetool "$appdir" "$DIST_DIR/Zelo-${VERSION}-${ARCH}.AppImage"
    rm -rf "$appdir"
  else
    echo "[zelo-pkg] AppDir staged at $appdir (install appimagetool to finalize .AppImage)"
  fi
}

for fmt in $FORMATS; do
  case "$fmt" in
    deb) build_deb ;;
    rpm) build_rpm ;;
    appimage) build_appimage ;;
    *) echo "[zelo-pkg] Unknown format: $fmt" >&2; exit 1 ;;
  esac
done

echo "[zelo-pkg] Output artifacts in $DIST_DIR:"
ls -lh "$DIST_DIR"
