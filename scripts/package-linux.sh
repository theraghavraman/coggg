#!/usr/bin/env bash
# Package the Linux x86_64 release build the way the GitHub workflow does.
#   scripts/package-linux.sh [OUT_DIR]   (run `cargo build --release` first)
set -eu
SRC="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$SRC/dist}"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
name="cognet-$VERSION-linux-x86_64"
rm -rf "${OUT:?}/$name"
mkdir -p "$OUT/$name"
cp "$SRC/target/release/cognet" "$SRC/README.md" "$SRC/PRIVACY.md" "$SRC/LICENSE-MIT" \
  "$SRC/LICENSE-APACHE" "$SRC/THIRD-PARTY-LICENSES.txt" "$OUT/$name/"
tar -C "$OUT" -czf "$OUT/$name.tar.gz" "$name"
(cd "$OUT" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
rm -rf "${OUT:?}/$name"
echo "$OUT/$name.tar.gz"
