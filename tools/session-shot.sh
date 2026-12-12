#!/usr/bin/env bash
# One state of Files on a compositor screenshot (blur, frame and shadow included), cropped like the handoff's screens
# (the window plus 64 logical px of wallpaper, scaled to 100 %).
#   tools/session-shot.sh SESSION NAME SCRIPT [vfiles args...]     -> $OUT/NAME.png
# SCRIPT is a --script file (it should end with a long `wait`); env SETTLE (s, default 5), OUT, SCALE (1.25).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; name=${2:?name}; script=${3:?script}; shift 3
OUT=${OUT:-$HOME/buildfs/tmp/files-shots}; SETTLE=${SETTLE:-5}; SCALE=${SCALE:-1.25}
VD=$HOME/dev/minice-desktop/tools
mkdir -p "$OUT"
"$here/vfiles.sh" "$session" "$@" -- --script "$script" >/dev/null
sleep "$SETTLE"
geo=$("$VD/vwindows.sh" "$session" | awk '$1 == "org.minice.Files" { print $2, $3, $4, $5; exit }')
full=$OUT/$name-full.png
"$VD/vplasma.sh" shot "$session" "$full" >/dev/null
"$here/vrun.sh" "$session" files stop
read -r x y w h <<<"$geo"
m=64
px() { python3 -c "print(round($1 * $SCALE))"; }
magick "$full" -crop "$(px $((w + 2 * m)))x$(px $((h + 2 * m)))+$(px $((x - m)))+$(px $((y - m)))" +repage -resize "$((w + 2 * m))x$((h + 2 * m))!" "$OUT/$name.png"
# the margin shows the session's desktop, whose icons are the owner's real Desktop folder: blur it past reading
# (BLUR_MARGIN=0 keeps it sharp, e.g. for a menu that reaches past the window)
if [[ ${BLUR_MARGIN:-1} != 0 ]]; then
  magick "$OUT/$name.png" -blur 0x16 \( "$OUT/$name.png" -crop "${w}x$h+$m+$m" +repage \) -geometry "+$m+$m" -composite "$OUT/$name.png"
fi
echo "$OUT/$name.png"
