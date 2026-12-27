#!/bin/sh
# Package the CoGgg release build as a locally launchable CoGgg.app.
# Usage: scripts/package-macos.sh [SOURCE_DIR] [OUT_DIR]   (defaults: repo root, dist/)
# Builds nothing: run `cargo build --release` in SOURCE_DIR first.
# Signing: with COGGG_SIGN_IDENTITY set (a "Developer ID Application: ..."
# certificate in the keychain) the bundle is signed for distribution, with the
# hardened runtime and a secure timestamp, ready for notarization. Without it
# the bundle is ad-hoc signed and Gatekeeper asks before the first launch.
set -eu

SRC=${1:-"$(cd "$(dirname "$0")/.." && pwd)"}
OUT=${2:-"$SRC/dist"}
# COGGG_BIN overrides the binary to wrap (for example a universal build).
BIN=${COGGG_BIN:-"$SRC/target/release/coggg"}
APP="$OUT/CoGgg.app"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
# COGGG_BUNDLE_ID: the app's identifier, a reverse-DNS name you own. macOS
# keys permissions and notarization to it, so keep it once you have released.
BUNDLE_ID=${COGGG_BUNDLE_ID:-io.github.theraghavraman.coggg}

[ -x "$BIN" ] || { echo "missing $BIN: run cargo build --release first" >&2; exit 1; }
case "$(lipo -archs "$BIN")" in
  *arm64*) ;;
  *) echo "$BIN is not an arm64 binary" >&2; exit 1 ;;
esac
# COGGG_REQUIRE_UNIVERSAL=1 (set by the release workflow): a file named
# "macos-universal" must hold both Apple silicon and Intel code (2.0.1).
if [ "${COGGG_REQUIRE_UNIVERSAL:-}" = 1 ]; then
  lipo "$BIN" -verify_arch arm64 x86_64 || {
    echo "$BIN is not universal: $(lipo -archs "$BIN")" >&2; exit 1; }
fi

mkdir -p "$OUT"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/coggg"

# Icon: the sizes macOS asks for, from assets/icon.
ICONSET=$(mktemp -d)/CoGgg.iconset
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  cp "$SRC/assets/icon/coggg-$s.png" "$ICONSET/icon_${s}x${s}.png"
  cp "$SRC/assets/icon/coggg-$((s * 2)).png" "$ICONSET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/CoGgg.icns"
rm -rf "$(dirname "$ICONSET")"
cp "$SRC/LICENSE-MIT" "$SRC/LICENSE-APACHE" "$SRC/THIRD-PARTY-LICENSES.txt" "$APP/Contents/Resources/"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>CoGgg</string>
  <key>CFBundleDisplayName</key><string>CoGgg</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>coggg</string>
  <key>CFBundleIconFile</key><string>CoGgg</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSArchitecturePriority</key><array><string>arm64</string><string>x86_64</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>LSFileQuarantineEnabled</key><true/>
  <key>NSHumanReadableCopyright</key><string>The CoGgg authors. MIT OR Apache-2.0.</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>A website you allow in CoGgg can hear you, for calls.</string>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Scripts become machine code while they run, which the hardened runtime only
# allows to programs that say so. Without it they would be interpreted. The
# microphone, for calls, is the same.
ENTITLEMENTS=$(mktemp)
cat > "$ENTITLEMENTS" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.cs.allow-jit</key><true/>
  <key>com.apple.security.device.audio-input</key><true/>
</dict>
</plist>
PLIST
if [ -n "${COGGG_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --entitlements "$ENTITLEMENTS" \
    --sign "$COGGG_SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - --timestamp=none "$APP"
fi
rm -f "$ENTITLEMENTS"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "packaged $APP ($VERSION, $(lipo -archs "$APP/Contents/MacOS/coggg"))"
