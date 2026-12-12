#!/usr/bin/env bash
# Inside a test session (tools/chooser-shot.sh runs it through vfiles.sh, so HOME is the fixture's): a private
# dbus-daemon, the portal backend on it, and one tools/portal-client.py call; the answer goes to OUT.
#   chooser-run.sh BIN OUT SCRIPT|- client-args...       (SCRIPT: a Files --script file for the dialog, or -)
set -euo pipefail
bin=$1; out=$2; script=$3; shift 3
here=$(cd "$(dirname "$0")" && pwd)
bus=$(mktemp -u "${TMPDIR:-/tmp}/chooser-bus.XXXXXX")
pids=()
trap 'kill "${pids[@]}" 2>/dev/null; rm -f "$bus"' EXIT TERM INT
dbus-daemon --session --address="unix:path=$bus" --nofork --nopidfile & pids+=($!)
for _ in $(seq 50); do [[ -S $bus ]] && break; sleep 0.1; done
[[ $script == - ]] || export MINICE_FILES_SCRIPT=$script
# the fixture's launchers name the asking apps in the header
DBUS_SESSION_BUS_ADDRESS="unix:path=$bus" XDG_STATE_HOME="$HOME/.local/state" XDG_DATA_HOME="$HOME/.local/share" "$bin" --portal & pids+=($!)
sleep 0.3
DBUS_SESSION_BUS_ADDRESS="unix:path=$bus" python3 "$here/portal-client.py" impl "$@" >"$out" & pids+=($!)
wait "${pids[2]}"
