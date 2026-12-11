#!/bin/bash
# Drag and drop end to end: tools/dnd-test.py under minice-comp in a headless KWin.
#   tools/dnd-test.sh [fixture root]   -> <fixture>/dnd-out/dnd.json + screenshots
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../../.." && pwd)
F=${1:-$HOME/buildfs/tmp/files-test-dnd}
case "$F" in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixture must be under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2;; esac
mkdir -p "$F/Home"
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
T=${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/miniceos-files}; CT=$HOME/buildfs/cargo-targets/miniceos-files-comp
(cd "$ROOT/apps/files" && CARGO_TARGET_DIR=$T cargo build --release 2>&1 | grep -E '^error' -A5 || true)
(cd "$ROOT/compositor" && CARGO_TARGET_DIR=$CT cargo build --release 2>&1 | grep -E '^error' -A5 || true)
COMP=$CT/release/minice-comp LOG=$F/dnd-run.log "$HERE/kwin-run.sh" "$F" /usr/bin/python3 -I "$HERE/dnd-test.py" "$T/release/minice-files" "$F" "$F/dnd-out"
RC=$?; cat "$F/dnd-out/dnd.json" 2>/dev/null; exit $RC
