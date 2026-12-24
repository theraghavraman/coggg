#!/usr/bin/env bash
# Draw the app icon's sizes from assets/icon/coggg.svg. The results are kept
# in the repository, so this only needs to run when the drawing changes.
# Needs rsvg-convert (librsvg) and ImageMagick.
set -eu
cd "$(dirname "$0")/../assets/icon"
for s in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w "$s" -h "$s" coggg.svg -o "coggg-$s.png"
done
convert coggg-16.png coggg-24.png coggg-32.png coggg-48.png coggg-64.png coggg-256.png coggg.ico
rm coggg-24.png
