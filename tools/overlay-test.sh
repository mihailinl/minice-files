#!/bin/bash
# Damage tracking under overlays (renderer regression, see shell/vendor/iced_tiny_skia): minice-files with the software
# renderer in a headless KWin, through scripts that change the folder while popovers and dialogs are up (thumbnails
# fading in, a copy filling the folder, a conflict dialog), once damage-tracked and once with a full repaint on every
# frame (MINICE_FULL_REDRAW=1, softbuffer's test hook). The final KWin screenshots must match pixel for pixel.
#   tools/overlay-test.sh [fixture root] [target dir]    exit 0 = identical, 1 = differences
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../../.." && pwd)
F=${1:-$HOME/buildfs/tmp/files-test-overlay}
case "$F" in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixture must be under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2;; esac
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
T=${2:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/miniceos-files}}
(cd "$ROOT/apps/files" && CARGO_TARGET_DIR=$T cargo build --release 2>&1 | grep -E '^error' -A5 || true)
[ -d "$F/Home" ] || python3 "$HERE/gen-fixture.py" "$F" 10000 >/dev/null
OUT=$F/overlay-out; rm -rf "$OUT"; mkdir -p "$OUT"

# every scenario ends in a state that does not depend on timing (copies done, thumbnails loaded) well before the shot
scenario() {   # name, script body
  cat > "$F/$1-script.txt" <<S
wait 800
$2
wait 9000
S
}
scenario thumbs-menus "cd \"$F/Home/Pictures\"
wait 150
context 420 260
sortmenu"
rm -rf "$F/copy-dst"; mkdir -p "$F/copy-dst"
rm -rf "$F/copy-src"; mkdir -p "$F/copy-src"
for i in $(seq -w 1 18); do head -c 600000 /dev/zero > "$F/copy-src/item-$i.dat"; done
scenario copy-popovers "cd \"$F/copy-dst\"
wait 300
copydir \"$F/copy-dst\" \"$F/copy-src\"
jobs
context 500 300"
mkdir -p "$F/Home/Pictures/Imported"
cp -n "$F/Home/Pictures/"*.png "$F/Home/Pictures/Imported/" 2>/dev/null || true
scenario conflict-dialog "cd \"$F/Home/Pictures\"
wait 200
drop \"$F/Home/Pictures/Imported\" \"$F/Home/Pictures/Mountains.png\" \"$F/Home/Pictures/Harbour.png\""

fail=0
for s in thumbs-menus copy-popovers conflict-dialog; do
  for mode in warmup tracked full; do   # warmup fills the thumbnail cache, so both measured runs see the same thumbnails
    rm -rf "$F/copy-dst"; mkdir -p "$F/copy-dst"
    ( [ "$mode" = full ] && export MINICE_FULL_REDRAW=1
      export ICED_BACKEND=tiny-skia MINICE_FILES_THROTTLE_MS=${THROTTLE:-25} APP_WAIT=${APP_WAIT:-9}
      LOG=$OUT/$s-$mode.log "$HERE/kwin-run.sh" "$F" "$HERE/kde-scene.sh" "$T/release/minice-files" "$OUT" "$s-$mode" --root "$F/Home" --script "$F/$s-script.txt" ) >/dev/null 2>&1 || true
  done
  python3 -I - "$OUT/$s-tracked.png" "$OUT/$s-full.png" "$s" <<'PY' || fail=1
import sys
from PIL import Image, ImageChops
a, b, name = sys.argv[1:4]
try:
    A, B = Image.open(a).convert("RGB"), Image.open(b).convert("RGB")
except FileNotFoundError as e:
    print(f"{name}: no screenshot ({e})"); sys.exit(2)
# the content pane only: KWin's blur behind the translucent sidebar is dithered differently on every frame
box = (360, 100, 1250, 778)   # not the status line: its free-space figure changes between runs
A, B = A.crop(box), B.crop(box)
d = ImageChops.difference(A, B)
bb = d.getbbox()
n = sum(1 for p in d.get_flattened_data() if p != (0, 0, 0)) if bb else 0
if n:
    d.point(lambda v: 255 if v else 0).save(a.replace("-tracked.png", "-diff.png"))
print(f"{name}: {n} differing px, bbox {bb and (bb[0] + box[0], bb[1] + box[1], bb[2] + box[0], bb[3] + box[1])}")
sys.exit(1 if n else 0)
PY
done
exit $fail
