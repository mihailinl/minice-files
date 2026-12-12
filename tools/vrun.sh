#!/usr/bin/env bash
# Run a program inside a minice-desktop test session (tools/vplasma.sh in ~/dev/minice-desktop), in the
# background, its PID in $TMPDIR/vrun-<session>-<tag>.pid so it can be stopped by PID (never by name).
#   tools/vrun.sh SESSION TAG -- cmd args...     start
#   tools/vrun.sh SESSION TAG stop                stop it
set -euo pipefail
session=${1:?session}; tag=${2:?tag}; shift 2
VPLASMA=${VPLASMA:-$HOME/dev/minice-desktop/tools/vplasma.sh}
dir=${TMPDIR:-$HOME/buildfs/tmp}
pidf=$dir/vrun-$session-$tag.pid
log=$dir/vrun-$session-$tag.log
if [[ ${1:-} == stop ]]; then
  [[ -s $pidf ]] && kill "$(cat "$pidf")" 2>/dev/null || true
  rm -f "$pidf"
  exit 0
fi
[[ ${1:-} == -- ]] && shift
[[ -s $pidf ]] && kill "$(cat "$pidf")" 2>/dev/null || true
# the wait below must see the new PID, not the one just stopped
rm -f "$pidf"
"$VPLASMA" exec "$session" -- bash -c 'echo $$ > "$0"; exec "$@"' "$pidf" "$@" >"$log" 2>&1 &
for _ in $(seq 50); do [[ -s $pidf ]] && break; sleep 0.1; done
echo "pid $(cat "$pidf" 2>/dev/null) log $log"
