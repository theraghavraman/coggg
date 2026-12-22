#!/bin/sh
# Package the Cognet release build as a locally launchable Cognet.app.
# Usage: scripts/package-macos.sh [SOURCE_DIR] [OUT_DIR]   (defaults: repo root, dist/)
# Builds nothing: run `cargo build --release` in SOURCE_DIR first.
# Signing: with COGNET_SIGN_IDENTITY set (a "Developer ID Application: ..."
# certificate in the keychain) the bundle is signed for distribution, with the
# hardened runtime and a secure timestamp, ready for notarization. Without it
# the bundle is ad-hoc signed and Gatekeeper asks before the first launch.
set -eu

SRC=${1:-"$(cd "$(dirname "$0")/.." && pwd)"}
OUT=${2:-"$SRC/dist"}
# COGNET_BIN overrides the binary to wrap (for example a universal build).
BIN=${COGNET_BIN:-"$SRC/target/release/cognet"}
APP="$OUT/Cognet.app"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
# COGNET_BUNDLE_ID: the app's identifier. Use a reverse-DNS name you own
# (for example com.yourname.cognet) for a public release; macOS keys
# permissions and notarization to it.
BUNDLE_ID=${COGNET_BUNDLE_ID:-local.private.cognet}

[ -x "$BIN" ] || { echo "missing $BIN: run cargo build --release first" >&2; exit 1; }
case "$(lipo -archs "$BIN")" in
  *arm64*) ;;
  *) echo "$BIN is not an arm64 binary" >&2; exit 1 ;;
esac
# COGNET_REQUIRE_UNIVERSAL=1 (set by the release workflow): a file named
# "macos-universal" must hold both Apple silicon and Intel code (2.0.1).
if [ "${COGNET_REQUIRE_UNIVERSAL:-}" = 1 ]; then
  lipo "$BIN" -verify_arch arm64 x86_64 || {
    echo "$BIN is not universal: $(lipo -archs "$BIN")" >&2; exit 1; }
fi
# A Developer ID signature for public release needs an identifier you own;
# notarization is tied to it (2.0.1).
if [ -n "${COGNET_SIGN_IDENTITY:-}" ] && [ "$BUNDLE_ID" = local.private.cognet ]; then
  echo "Set COGNET_BUNDLE_ID (for example com.yourname.cognet) before signing for release" >&2
  exit 1
fi

mkdir -p "$OUT"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/cognet"

# Icon: the bundled demo's 64px Cognet icon, scaled into an .icns.
ICONSET=$(mktemp -d)/Cognet.iconset
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s "$SRC/demo/img/cognet-icon.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$SRC/demo/img/cognet-icon.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Cognet.icns"
rm -rf "$(dirname "$ICONSET")"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Cognet</string>
  <key>CFBundleDisplayName</key><string>Cognet</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>cognet</string>
  <key>CFBundleIconFile</key><string>Cognet</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSArchitecturePriority</key><array><string>arm64</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" >/dev/null

if [ -n "${COGNET_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$COGNET_SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - --timestamp=none "$APP"
fi
codesign --verify --deep --strict --verbose=2 "$APP"
echo "packaged $APP ($VERSION, $(lipo -archs "$APP/Contents/MacOS/cognet"))"
