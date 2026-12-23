#!/bin/sh
# Put dist/Cognet.app into a disk image with a shortcut to Applications.
#   scripts/package-dmg.sh [OUT_DIR]   (run scripts/package-macos.sh first)
# With COGNET_SIGN_IDENTITY set the image is signed too.
set -eu
SRC="$(cd "$(dirname "$0")/.." && pwd)"
OUT=${1:-"$SRC/dist"}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
DMG="$OUT/Cognet-$VERSION-macos-universal.dmg"
[ -d "$OUT/Cognet.app" ] || { echo "missing $OUT/Cognet.app: run scripts/package-macos.sh first" >&2; exit 1; }
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
ditto "$OUT/Cognet.app" "$STAGE/Cognet.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
# On GitHub's machines this now and then fails with "Resource busy" while the
# system is still looking at the new files; waiting a little is enough.
n=0
until hdiutil create -volname "Cognet $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null; do
  n=$((n + 1))
  [ "$n" -lt 5 ] || { echo "could not create $DMG" >&2; exit 1; }
  sleep $((n * 5))
done
if [ -n "${COGNET_SIGN_IDENTITY:-}" ]; then
  codesign --force --timestamp --sign "$COGNET_SIGN_IDENTITY" "$DMG"
fi
hdiutil verify "$DMG" >/dev/null
echo "$DMG"
