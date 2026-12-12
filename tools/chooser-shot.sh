#!/usr/bin/env bash
# One file chooser state on a compositor screenshot, cropped like the handoff's screens (the dialog plus 64 logical
# px around it, at 100 %, the margin blurred), in a vplasma test session on the chooser fixture; then Escape closes
# the dialog.
#   tools/chooser-shot.sh SESSION NAME SCRIPT|- [vfiles options] -- client-args...   -> $OUT/NAME.png
# client-args go to tools/portal-client.py impl (METHOD HANDLE OPT=VALUE...); `@HOME` in them is the fixture's home.
# Env: OUT (default ~/buildfs/tmp/files-shots/chooser), SETTLE (s, default 4), SCALE (1.25), BIN (default debug build).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; name=${2:?name}; script=${3:?script}; shift 3
opts=(); while [[ $# -gt 0 && $1 != -- ]]; do opts+=("$1"); shift; done; shift || true
OUT=${OUT:-$HOME/buildfs/tmp/files-shots/chooser}; SETTLE=${SETTLE:-4}; SCALE=${SCALE:-1.25}
BIN=${BIN:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}/debug/minice-files}
VD=$HOME/dev/minice-desktop/tools
fx=$HOME/buildfs/tmp/files-test-mockup
[[ -d $fx/home/Pictures/Wallpapers ]] || "$here/chooser-fixture.sh" "$fx" >/dev/null
mkdir -p "$OUT"
args=(); for a in "$@"; do args+=("${a//@HOME/$fx/home}"); done
[[ $script == - ]] || script=$(realpath "$script")
answer=$OUT/$name.json; rm -f "$answer"
BIN=/bin/bash "$here/vfiles.sh" "$session" "${opts[@]}" -- "$here/chooser-run.sh" "$BIN" "$answer" "$script" "${args[@]}" >/dev/null
sleep "$SETTLE"
geo=$("$VD/vwindows.sh" "$session" | awk '$1 == "org.minice.Files" { print $2, $3, $4, $5; exit }')
[[ -n $geo ]] || { echo "no dialog window" >&2; "$here/vrun.sh" "$session" files stop; exit 1; }
full=$OUT/$name-full.png
"$VD/vplasma.sh" shot "$session" "$full" >/dev/null
read -r x y w h <<<"$geo"
m=64
px() { python3 -c "print(round($1 * $SCALE))"; }
magick "$full" -crop "$(px $((w + 2 * m)))x$(px $((h + 2 * m)))+$(px $((x - m)))+$(px $((y - m)))" +repage -resize "$((w + 2 * m))x$((h + 2 * m))!" "$OUT/$name.png"
# the margin shows the session's desktop, whose icons are the owner's real Desktop folder: blur it past reading
magick "$OUT/$name.png" -blur 0x16 \( "$OUT/$name.png" -crop "${w}x$h+$m+$m" +repage \) -geometry "+$m+$m" -composite "$OUT/$name.png"
rm -f "$full"
# Escape twice: a sheet first, then the dialog
"$VD/vinput.sh" "$session" key 1 wait 300 key 1 >/dev/null 2>&1 || true
sleep 1
"$here/vrun.sh" "$session" files stop
echo "$OUT/$name.png"
