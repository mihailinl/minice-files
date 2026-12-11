#!/bin/bash
# Performance run: minice-files under minice-comp in a headless KWin, driven by tools/perf.py.
#   tools/perf.sh [fixture root] [wgpu|tiny-skia]     -> <fixture>/perf-<backend>.json
# Needs: kwin_wayland, dbus-run-session, python3; builds release minice-files and minice-comp.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/../../.." && pwd)
F=${1:-$HOME/buildfs/tmp/files-test-perf}; BK=${2:-wgpu}
case "$F" in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixture must be under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2;; esac
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
T=${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/miniceos-files}
(cd "$ROOT/apps/files" && CARGO_TARGET_DIR=$T cargo build --release 2>&1 | grep -E '^error' -A5 || true)
CT=$HOME/buildfs/cargo-targets/miniceos-files-comp
(cd "$ROOT/compositor" && CARGO_TARGET_DIR=$CT cargo build --release 2>&1 | grep -E '^error' -A5 || true)
[ -d "$F/big-100000" ] || python3 "$HERE/gen-fixture.py" "$F" 10000 100000 >/dev/null
rm -rf "$F/drop-dst"; mkdir -p "$F/drop-dst" "$F/shots"
cat > "$F/perf-script.txt" <<S
wait 1200
pss idle
cd "$F/big-10000"
wait 1500
cd "$F/big-100000"
wait 7000
pss big-100k
cd "$F/drop-dst"
wait 800
copydir "$F/drop-dst" "$F/drop-src"
wait 6000
pss end
wait 300
quit
S
LOG=$F/perf-$BK.log; TR=$F/perf-trace-$BK.txt; : >"$TR"
COMP=$CT/release/minice-comp LOG=$LOG ICED_BACKEND=$BK MINICE_FILES_TRACE=1 MINICE_SCROLL_TRACE=$TR MINICE_FILES_THROTTLE_MS=${THROTTLE:-4} \
  "$HERE/kwin-run.sh" "$F" "$T/release/minice-files" --root "$F/Home" --script "$F/perf-script.txt" --shots "$F/shots" &
RUN=$!
XDG_RUNTIME_DIR=$F/run timeout 120 python3 -I "$HERE/perf.py" "$F" "$LOG" "$TR" "$F/perf-$BK.json" || echo "perf.py failed" >&2
wait $RUN || true
