#!/usr/bin/env bash
# Draw the app icon's sizes from assets/icon/cognet.svg. The results are kept
# in the repository, so this only needs to run when the drawing changes.
# Needs rsvg-convert (librsvg) and ImageMagick.
set -eu
cd "$(dirname "$0")/../assets/icon"
for s in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w "$s" -h "$s" cognet.svg -o "cognet-$s.png"
done
convert cognet-16.png cognet-24.png cognet-32.png cognet-48.png cognet-64.png cognet-256.png cognet.ico
rm cognet-24.png
