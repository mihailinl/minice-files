#!/bin/sh
# Renders the hicolor PNGs from the SVGs (needs resvg), like Minice Monitor's data/icons/src/render.sh:
#   sh assets/icons/src/render.sh
# 16, 24, 32 and 48 come from drawings on their own pixel grid (the folder's lines on whole pixels); 64 and up from
# the full drawing.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../hicolor"
for s in 16 24 32 48; do mkdir -p "$out/${s}x${s}/apps"; resvg -w $s -h $s "$here/org.minice.Files-$s.svg" "$out/${s}x${s}/apps/org.minice.Files.png"; done
for s in 64 128 256; do mkdir -p "$out/${s}x${s}/apps"; resvg -w $s -h $s "$here/../org.minice.Files.svg" "$out/${s}x${s}/apps/org.minice.Files.png"; done
