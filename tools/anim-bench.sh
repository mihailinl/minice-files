#!/usr/bin/env bash
# How Files animates on a fast screen, in a test session (never the live desktop): frame pacing (glass
# tools/frame-pace.sh, in display periods) and cost (glass tools/frame-cost.sh) of one scene.
#   tools/anim-bench.sh SESSION SCENE [HZ]      SCENE: copy (the copy toast's sheen, a throttled 400 MiB copy) |
#                                               info (the info panel sliding, 10x slow motion) | scroll | idle
# Env: BIN (default the release build), SECS (8). Two runs per scene: one with WAYLAND_DEBUG for the pacing, one
# without for the cost. The window opens on the output under the pointer (put it there with vinput first).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; scene=${2:?scene}; hz=${3:-0}
GLASS=${GLASS:-$here/../../minice-glass/tools}
VINPUT=${VINPUT:-$HOME/dev/minice-desktop/tools/vinput.sh}
SECS=${SECS:-8}
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
fx=$HOME/buildfs/tmp/files-test-mockup
script=$TMPDIR/anim-bench-$session.script
env_extra=()
case $scene in
  copy)
    mkdir -p "$fx/copysrc" "$fx/copydst"
    [[ -s $fx/copysrc/big.bin ]] || head -c 400M /dev/urandom >"$fx/copysrc/big.bin"
    rm -f "$fx/copydst/big.bin"
    printf 'cd %s\ncopyjob %s %s\n' "$fx/home" "$fx/copydst" "$fx/copysrc/big.bin" >"$script"
    env_extra=(MINICE_FILES_THROTTLE_MS=40) ;;
  info)
    { echo "cd $fx/home/Documents"; for _ in $(seq 6); do echo info; echo "wait 3300"; done; } >"$script"
    env_extra=(MINICE_SLOW_MOTION=10) ;;
  scroll)
    dir=$fx/home/Scroll; [[ -d $dir ]] || "$here/scroll-fixture.sh" "$dir" >/dev/null
    echo "cd $dir" >"$script" ;;
  idle) echo "cd $fx/home" >"$script" ;;
  *) echo "unknown scene $scene" >&2; exit 2 ;;
esac
pidf=$TMPDIR/vrun-$session-files.pid
log=$TMPDIR/vrun-$session-files.log
stop() { "$here/vrun.sh" "$session" files stop; }
trap stop EXIT
wheel() { local s=(); for i in $(seq $((SECS * 25 + 50))); do if (( (i / 50) % 2 == 0 )); then s+=(wheel -10 wait 40); else s+=(wheel 10 wait 40); fi; done; "$VINPUT" "$session" "${s[@]}" >/dev/null 2>&1; }
run() { # $1 = 1 for the pacing run
  rm -f "${fx}/copydst/big.bin"
  if [[ $1 == 1 ]]; then env WAYLAND_DEBUG=1 "${env_extra[@]}" "$here/vfiles.sh" "$session" -- --script "$script" >/dev/null
  else env "${env_extra[@]}" "$here/vfiles.sh" "$session" -- --script "$script" >/dev/null; fi
  sleep 2.5
  [[ $scene == scroll ]] && { wheel & }
  sleep 1.5
}
run 1; a=$(date +%s.%N); sleep "$SECS"; b=$(date +%s.%N); stop; wait 2>/dev/null || true
echo "$scene pacing: $(SINCE=$a UNTIL=$b "$GLASS/frame-pace.sh" --log "$log" "$hz")"
run 0
fps=$(SINCE=$a UNTIL=$b "$GLASS/frame-pace.sh" --log "$log" "$hz" | sed -n 's/^frames: \([0-9.]*\).*/\1/p')
echo "$scene cost:   $(WARM=0 SECS=$SECS FPS=${fps:-0} "$GLASS/frame-cost.sh" "$session" --pid "$(cat "$pidf")")"
stop; wait 2>/dev/null || true
