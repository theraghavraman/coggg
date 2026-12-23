#!/bin/sh
# Check a Cognet Mac download the way a user receives it (2.0.1). Run on a
# Mac:   scripts/verify-macos.sh dist/Cognet-2.0.1-macos-universal.zip
# Unpacks the zip into a temporary folder with ditto and checks the bundle:
# both architectures, version, signature, notarization ticket and
# Gatekeeper's verdict. Changes no system settings.
set -u
ZIP="$1"
WANT="${2:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$(dirname "$0")/../Cargo.toml" | head -1)}"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
ditto -x -k "$ZIP" "$T"
APP="$T/Cognet.app"
fail=0
check() { if eval "$2" >"$T/out" 2>&1; then echo "PASS  $1"; else echo "FAIL  $1"; sed 's/^/      /' "$T/out"; fail=1; fi; }
check "bundle unpacked" "[ -x '$APP/Contents/MacOS/cognet' ]"
check "universal (arm64 and x86_64)" "lipo '$APP/Contents/MacOS/cognet' -verify_arch arm64 x86_64"
check "Info.plist version is $WANT" "[ \"\$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' '$APP/Contents/Info.plist')\" = '$WANT' ]"
check "binary reports $WANT" "'$APP/Contents/MacOS/cognet' --version | grep -qx 'cognet $WANT'"
check "signature valid" "codesign --verify --deep --strict --verbose=2 '$APP'"
check "signed with a Developer ID (not ad-hoc)" "codesign -dvv '$APP' 2>&1 | grep -q '^Authority=Developer ID Application'"
check "hardened runtime" "codesign -dvv '$APP' 2>&1 | grep -q 'flags=.*runtime'"
check "may make machine code" "codesign -d --entitlements - '$APP' 2>/dev/null | grep -q 'com.apple.security.cs.allow-jit'"
check "secure timestamp" "codesign -dvv '$APP' 2>&1 | grep -q '^Timestamp='"
check "notarization ticket stapled" "xcrun stapler validate '$APP'"
check "Gatekeeper accepts it" "spctl --assess --type execute --verbose=4 '$APP'"
[ "$fail" -eq 0 ] && echo "ready for Gatekeeper" || echo "NOT ready for Gatekeeper (see FAIL lines)"
exit "$fail"
