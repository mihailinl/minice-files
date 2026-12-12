#!/usr/bin/env bash
# What scrolling costs: Files in a test session (never the live desktop) on tools/scroll-fixture.sh's folder, a
# 2400x1300 window, the wheel turned one notch every 40 ms for 10 s through the session's fake input (ONE vinput
# command, so one pointer device). Prints CPU (% of one core, all threads, utime+stime from /proc) idle and while
# scrolling, the main thread's wakeups/s, frames drawn/s, RSS and PSS.
#   tools/scroll-bench.sh SESSION [MODE] [-- extra files args]     MODE: grid (default) | list
# Env: BIN (default the release build), ICED_BACKEND passes through (tiny-skia | wgpu), PROFILE=OUT also samples the
# scroll into folded stacks (a build with `--features profile`; read with ../minice-glass/tools/fold-top.py OUT), SECS (default 10).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; shift
mode=grid; [[ ${1:-} == grid || ${1:-} == list ]] && { mode=$1; shift; }
[[ ${1:-} == -- ]] && shift
VINPUT=${VINPUT:-$HOME/dev/minice-desktop/tools/vinput.sh}
SECS=${SECS:-10}
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
dir=$HOME/buildfs/tmp/files-test-mockup/home/Scroll
[[ -d $dir ]] || "$here/scroll-fixture.sh" "$dir" >/dev/null
BIN=${BIN:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}/release/minice-files}
trace=$TMPDIR/scroll-bench-$session.trace; rm -f "$trace"
script=$TMPDIR/scroll-bench-$session.script
{ echo "cd $dir"; [[ $mode == list ]] && echo "view list"; true; } >"$script"
prof=(); [[ -n ${PROFILE:-} ]] && prof=(env MINICE_FILES_PPROF="$PROFILE" MINICE_FILES_PPROF_WAIT=14 MINICE_FILES_PPROF_SECS=$(( SECS - 3 )))
"${prof[@]}" env MINICE_SCROLL_TRACE=$trace BIN="$BIN" "$here/vfiles.sh" "$session" -- "$dir" --size 2400x1300 --script "$script" "$@" >/dev/null
pidf=$TMPDIR/vrun-$session-files.pid
pid=$(cat "$pidf")
stop() { "$here/vrun.sh" "$session" files stop; }
trap stop EXIT
sleep 6 # the listing, its thumbnails, the entrance
ticks() { awk '{print $14 + $15}' "/proc/$pid/stat"; }
ctx() { awk '/^voluntary_ctxt_switches/ {print $2}' "/proc/$pid/status"; }
hz=$(getconf CLK_TCK)
"$VINPUT" "$session" move 1280 760 >/dev/null
sleep 2
t0=$(ticks); w0=$(ctx); sleep 5; t1=$(ticks); w1=$(ctx)
idle=$(awk -v a="$t0" -v b="$t1" -v hz="$hz" 'BEGIN {printf "%.1f", (b - a) / hz / 5 * 100}')
idle_w=$(( (w1 - w0) / 5 ))
steps=()
n=$(( SECS * 1000 / 40 ))
for i in $(seq "$n"); do
  if (( (i / 50) % 2 == 0 )); then steps+=(wheel -10 wait 40); else steps+=(wheel 10 wait 40); fi
done
: >"$trace"
"$VINPUT" "$session" "${steps[@]}" >/dev/null &
vin=$!
sleep 1
f0=$(wc -l <"$trace"); t0=$(ticks); w0=$(ctx); s0=$(date +%s.%N)
sleep $(( SECS - 2 ))
f1=$(wc -l <"$trace"); t1=$(ticks); w1=$(ctx); s1=$(date +%s.%N)
wait "$vin" || true
rss=$(awk '/^VmRSS/ {printf "%.0f", $2 / 1024}' "/proc/$pid/status")
pss=$(awk '/^Pss:/ {printf "%.0f", $2 / 1024}' "/proc/$pid/smaps_rollup")
awk -v a="$t0" -v b="$t1" -v hz="$hz" -v s0="$s0" -v s1="$s1" -v f0="$f0" -v f1="$f1" -v w0="$w0" -v w1="$w1" \
  -v idle="$idle" -v iw="$idle_w" -v rss="$rss" -v pss="$pss" -v mode="$mode" 'BEGIN {
  d = s1 - s0
  printf "%s: scroll %.1f %% of a core, %.0f frames/s, %.0f wakeups/s; idle %s %%, %s wakeups/s; RSS %s MiB, PSS %s MiB\n",
    mode, (b - a) / hz / d * 100, (f1 - f0) / d, (w1 - w0) / d, idle, iw, rss, pss }'
