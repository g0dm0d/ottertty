#!/bin/sh
# Rebuilds assets/ottertty.icns from the SVG files. Needs rsvg-convert (brew install librsvg).
# Sizes up to 32 pixels come from icon-small.svg, which has fewer details and thicker lines.
set -eu
cd "$(dirname "$0")/../assets"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
set=$tmp/ottertty.iconset
mkdir "$set"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    pixels=$((size * scale)) suffix=
    [ $scale = 2 ] && suffix=@2x
    source=icon.svg
    [ $pixels -le 32 ] && source=icon-small.svg
    rsvg-convert -w $pixels -h $pixels "$source" -o "$set/icon_${size}x$size$suffix.png"
  done
done
iconutil -c icns "$set" -o ottertty.icns
