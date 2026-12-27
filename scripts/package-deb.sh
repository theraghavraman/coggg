#!/usr/bin/env bash
# Make a .deb from the Linux x86_64 release build: the program, a menu entry
# and icons.
#   scripts/package-deb.sh [OUT_DIR]   (run `cargo build --release` first)
set -eu
SRC="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$SRC/dist}"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
file="coggg_${VERSION}_amd64.deb"
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"
install -Dm755 "$SRC/target/release/coggg" "$root/usr/bin/coggg"
install -Dm644 "$SRC/packaging/linux/coggg.desktop" "$root/usr/share/applications/coggg.desktop"
install -Dm644 "$SRC/packaging/linux/io.github.theraghavraman.coggg.metainfo.xml" \
  "$root/usr/share/metainfo/io.github.theraghavraman.coggg.metainfo.xml"
for s in 16 32 48 64 128 256 512; do
  install -Dm644 "$SRC/assets/icon/coggg-$s.png" "$root/usr/share/icons/hicolor/${s}x${s}/apps/coggg.png"
done
install -Dm644 "$SRC/assets/icon/coggg.svg" "$root/usr/share/icons/hicolor/scalable/apps/coggg.svg"
doc="$root/usr/share/doc/coggg"
for f in README.md PRIVACY.md LICENSE-MIT LICENSE-APACHE; do
  install -Dm644 "$SRC/$f" "$doc/$f"
done
install -Dm644 "$SRC/THIRD-PARTY-LICENSES.txt" "$doc/THIRD-PARTY-LICENSES.txt"
gzip -9n "$doc/THIRD-PARTY-LICENSES.txt"
cat > "$doc/copyright" <<C
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: CoGgg
Source: https://github.com/theraghavraman/coggg

Files: *
Copyright: The CoGgg authors
License: MIT or Apache-2.0
 See LICENSE-MIT and LICENSE-APACHE in this folder. The software and fonts
 CoGgg includes are listed in THIRD-PARTY-LICENSES.txt.gz.
C
mkdir -p "$root/DEBIAN"
size=$(du -sk --exclude=DEBIAN "$root" | cut -f1)
cat > "$root/DEBIAN/control" <<C
Package: coggg
Version: $VERSION
Architecture: amd64
Maintainer: The CoGgg authors <noreply@github.com>
Installed-Size: $size
Depends: libc6 (>= 2.39), libgcc-s1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon0, libxkbcommon-x11-0
Recommends: libwayland-client0, xdg-utils, fonts-noto-core, libvulkan1, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-good, gstreamer1.0-libav, gstreamer1.0-pulseaudio | gstreamer1.0-pipewire
Replaces: cognet
Breaks: cognet
Section: web
Priority: optional
Homepage: https://github.com/theraghavraman/coggg
Description: Small browser that explains how it rendered any page
 CoGgg (until 3.3 called Cognet) is an independent web browser with its own
 rendering engine. Turn on Inspect and click anything on a page to see which
 CSS rule won, which it beat, what was inherited and how the box got its
 size.
C
mkdir -p "$OUT"
dpkg-deb --root-owner-group --build "$root" "$OUT/$file" > /dev/null
(cd "$OUT" && sha256sum "$file" > "$file.sha256")
echo "$OUT/$file"
