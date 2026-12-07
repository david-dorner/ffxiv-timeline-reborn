#!/bin/sh
# Regenerates the hicolor icon set from docs/FFXIVTimelineIcon.png (needs ImageMagick).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src="$here/../../docs/FFXIVTimelineIcon.png"
for s in 16 24 32 48 64 128 256 512; do
    dir="$here/icons/hicolor/${s}x${s}/apps"
    mkdir -p "$dir"
    magick "$src" -resize "${s}x${s}" -strip "$dir/io.github.david_dorner.FFXIVTimelineReborn.png"
done
