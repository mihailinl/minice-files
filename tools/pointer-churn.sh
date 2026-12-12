#!/usr/bin/env bash
# A mouse unplugged and plugged back while Files is busy, in a test session (never the live desktop): Files is stopped
# (SIGSTOP) while a pointer device is over its window, that device goes away, a second one moves, and Files resumes. It
# then reads, in one batch, the seat losing and regaining its pointer followed by motion for the pointer it has just
# released. Upstream winit 0.30 panicked there ("failed to get pointer data") and smithay-clipboard's thread died with
# it; minice-glass's vendored copies drop those events. Exit 0 = Files survived every round without a panic.
#   tools/pointer-churn.sh SESSION [ROUNDS]      Env: BIN (default the release build)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; rounds=${2:-3}
VINPUT=${VINPUT:-$HOME/dev/minice-desktop/tools/vinput.sh}
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
"$here/vfiles.sh" "$session" -- "$HOME/buildfs/tmp/files-test-mockup/home/Downloads" --size 1600x1000 >/dev/null
trap '"$here/vrun.sh" "$session" files stop' EXIT
pid=$(cat "$TMPDIR/vrun-$session-files.pid")
log=$TMPDIR/vrun-$session-files.log
sleep 3
for r in $(seq "$rounds"); do
  # device A over the window, alive long enough for Files to be stopped under it
  "$VINPUT" "$session" move 1200 700 move $((1200 + r)) 702 wait 2500 >/dev/null 2>&1 &
  a=$!
  sleep 1.2
  kill -STOP "$pid"
  wait "$a" || true
  # device B: the seat has a pointer again and moves it over the window Files still holds the old pointer for
  "$VINPUT" "$session" move 1220 710 move 1230 715 >/dev/null 2>&1 || true
  kill -CONT "$pid"
  sleep 1.5
  if ! kill -0 "$pid" 2>/dev/null || grep -q 'panicked' "$log"; then
    echo "FAIL round $r: $(grep -m1 -A1 'panicked' "$log" | tail -n 1)"
    exit 1
  fi
done
echo "PASS $rounds rounds: no panic, Files alive"
