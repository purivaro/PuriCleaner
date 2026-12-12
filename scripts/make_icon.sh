#!/usr/bin/env bash
# Builds every app icon from src-tauri/icon-source.png (1024x1024, transparent PNG).
# The source is the "treemap P" (concept 6A, Dec 2026): treemap tiles of the app
# arranged into a P, the striped green tile = space that can be cleaned. Drawn as SVG,
# then given depth with gpt-image-2.6.
# Needs ImageMagick (magick) and, for .icns, macOS iconutil.
set -euo pipefail
cd "$(dirname "$0")/.."
SRC=src-tauri/icon-source.png
OUT=src-tauri/icons
r() { magick "$SRC" -filter Lanczos -resize "$1x$1" -strip "$2"; }

r 32  $OUT/32x32.png
r 128 $OUT/128x128.png
r 256 $OUT/128x128@2x.png
r 512 $OUT/icon.png
# In-app logo: the tile only, without the transparent margin the OS icon grid needs.
magick "$SRC" -trim +repage -filter Lanczos -resize 256x256 -strip ui/icon.png

SET=$(mktemp -d)/icon.iconset; mkdir -p "$SET"
for s in 16 32 128 256 512; do
  r $s "$SET/icon_${s}x${s}.png"
  r $((s*2)) "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$SET" -o $OUT/icon.icns

ICO=$(mktemp -d)
for s in 16 24 32 48 64 128 256; do r $s "$ICO/$s.png"; done
magick "$ICO"/{16,24,32,48,64,128,256}.png $OUT/icon.ico
echo "icons written to $OUT and ui/icon.png"
