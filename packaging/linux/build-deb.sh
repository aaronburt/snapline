#!/usr/bin/env bash
# Builds target/linux/snapline_<version>_amd64.deb from a release build.
# Usage: packaging/linux/build-deb.sh [version]   (default: the workspace version)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
version="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"
arch="$(dpkg --print-architecture)"
binary="$root/target/release/snapline-linux"
out="$root/target/linux"
stage="$out/stage"

if [ ! -x "$binary" ]; then
  echo "build first: cargo build --release -p snapline-app-linux" >&2
  exit 1
fi

rm -rf "$stage"
install -Dm755 -s "$binary" "$stage/usr/bin/snapline"
install -Dm644 "$root/packaging/linux/snapline.desktop" "$stage/usr/share/applications/snapline.desktop"
install -Dm644 "$root/apps/snapline/icons/32x32.png" "$stage/usr/share/icons/hicolor/32x32/apps/snapline.png"
install -Dm644 "$root/apps/snapline/icons/128x128.png" "$stage/usr/share/icons/hicolor/128x128/apps/snapline.png"
install -Dm644 "$root/LICENSE" "$stage/usr/share/doc/snapline/copyright"

installed_size="$(du -sk "$stage" | cut -f1)"
mkdir -p "$stage/DEBIAN"
cat > "$stage/DEBIAN/control" <<EOF
Package: snapline
Version: $version
Section: graphics
Priority: optional
Architecture: $arch
Installed-Size: $installed_size
Maintainer: SnapLine <https://github.com/aaronburt/snapline>
Homepage: https://github.com/aaronburt/snapline
Depends: libc6 (>= 2.35), libfontconfig1, libssl3 | libssl3t64, zlib1g, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libxcb1, xdg-desktop-portal, xdg-utils, wl-clipboard, ffmpeg
Recommends: xdg-desktop-portal-gnome | xdg-desktop-portal-kde | xdg-desktop-portal-wlr, gnome-shell-extension-appindicator | plasma-workspace, gnome-keyring | kwalletmanager, zenity | kdialog, libglib2.0-bin
Description: Screenshot capture, history and upload tool
 SnapLine captures the screen, keeps a searchable history and uploads to
 S3, SFTP, GitHub Gist and custom HTTP destinations. This build targets
 Wayland through the desktop portals.
EOF

mkdir -p "$out"
deb="$out/snapline_${version}_${arch}.deb"
dpkg-deb --root-owner-group --build "$stage" "$deb"
echo "$deb"
