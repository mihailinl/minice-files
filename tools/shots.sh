#!/bin/bash
# Screenshot tour (icons, thumbnails, selection, list, menus, conflict dialog, a running copy, rename) under
# minice-comp in a headless KWin; KDE look too (MODE=kde: KWin only, app-drawn corners).
#   tools/shots.sh [fixture root] [out dir]
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../../.." && pwd)
F=${1:-$HOME/buildfs/tmp/files-test-shots}; OUT=${2:-$F/shots}
case "$F" in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixture must be under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2;; esac
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
T=${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/miniceos-files}; CT=$HOME/buildfs/cargo-targets/miniceos-files-comp
(cd "$ROOT/apps/files" && CARGO_TARGET_DIR=$T cargo build --release 2>&1 | grep -E '^error' -A5 || true)
(cd "$ROOT/compositor" && CARGO_TARGET_DIR=$CT cargo build --release 2>&1 | grep -E '^error' -A5 || true)
[ -d "$F/Home" ] || python3 "$HERE/gen-fixture.py" "$F" 10000 >/dev/null
mkdir -p "$F/Home/Pictures/Imported" "$F/bigcopy" "$OUT"
cp -n "$F/Home/Pictures/Mountains.png" "$F/Home/Pictures/Harbour.png" "$F/Home/Pictures/Imported/" 2>/dev/null || true
[ -f "$F/bigcopy/miniceos-disk.img" ] || truncate -s 400M "$F/bigcopy/miniceos-disk.img"
rm -f "$F/Home/Downloads/miniceos-disk.img"
S=$F/shots-script.txt
if [ "${MODE:-minice}" = kde ]; then SHOT=shot; else SHOT=cshot; fi
cat > "$S" <<X
wait 1500
$SHOT 01-home-icons
cd "$F/Home/Pictures"
wait 3000
$SHOT 02-pictures-thumbnails
selectn 3
wait 500
$SHOT 03-selection
view list
wait 800
$SHOT 04-list-view
view icons
cd "$F/Home/Documents"
wait 900
selectn 2
context 760 330
wait 500
$SHOT 05-context-menu
close-menus
sortmenu
wait 400
$SHOT 06-sort-menu
close-menus
cd "$F/Home/Pictures"
wait 900
drop "$F/Home/Pictures/Imported" "$F/Home/Pictures/Mountains.png" "$F/Home/Pictures/Harbour.png"
wait 1000
$SHOT 07-conflict-dialog
answer stop
wait 300
copyjob "$F/Home/Downloads" "$F/bigcopy/miniceos-disk.img"
wait 1200
jobs
wait 700
$SHOT 08-copy-in-progress
close-menus
cd "$F/Home/Documents"
wait 900
select Notes.md
rename
wait 600
$SHOT 09-rename
key end
cd "$F/big-10000"
view list
wait 1200
key pagedown
key pagedown
wait 700
$SHOT 10-list-10k
quit
X
EX=(); [ "${MODE:-minice}" = kde ] || EX=(COMP=$CT/release/minice-comp)
env "${EX[@]}" LOG=$F/shots.log MINICE_FILES_THROTTLE_MS=${THROTTLE:-25} "$HERE/kwin-run.sh" "$F" "$T/release/minice-files" --root "$F/Home" --script "$S" --shots "$OUT"
ls "$OUT"
