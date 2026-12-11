#!/bin/bash
# Run minice-files headless: inside a nested KWin (virtual backend, private D-Bus session, private
# XDG_RUNTIME_DIR), optionally with minice-comp (winit backend, --dev-ipc) nested in that KWin, so the app sees
# the real MiniceOS compositor (CSD, shadow, rounded clip, blur). HOME and all XDG dirs point into the fixture
# under $HOME/buildfs/tmp/files-test-*: nothing touches the real home or the owner's running sessions.
#   tools/kwin-run.sh <fixture root> <minice-files binary> [app args...]
# Env: SIZE=1400x900 (screen), SCALE=1.25 (output scale), COMP=/path/to/minice-comp (nest the MiniceOS compositor), LOG=<file>,
#      DELAY=<s> (let KWin settle before the app starts, for startup timing), APP_NO_BUS=1 (the app sees no session
#      bus, like MiniceOS: winit's CSD frame asks the desktop portal with dbus-send, 100 ms timeouts each).
set -u
F=${1:?fixture root}; BIN=${2:?binary}; shift 2
case "$F" in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "refusing: fixture must be under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2;; esac
SIZE=${SIZE:-1400x900}; W=${SIZE%x*}; H=${SIZE#*x}
KH="$F/kwin-home"; RT="$F/run"
mkdir -p "$KH/.config" "$KH/.local/share" "$KH/.cache" "$KH/.local/state" "$F/data" "$F/cache" "$RT"
chmod 700 "$RT"
# stale sockets of an earlier run would look like a ready compositor
find "$RT" -maxdepth 2 \( -name 'wayland-*' -o -name 'kwin-test*' -o -name comp.sock \) -delete 2>/dev/null
export XDG_RUNTIME_DIR="$RT" XDG_CONFIG_HOME="$KH/.config" XDG_DATA_HOME="$KH/.local/share" XDG_CACHE_HOME="$KH/.cache" XDG_STATE_HOME="$KH/.local/state"
unset WAYLAND_DISPLAY DISPLAY
APP_ARGS=$(printf '%q ' "$@")
HOME="$KH" dbus-run-session -- bash -c "
  kwin_wayland --virtual --no-lockscreen --no-global-shortcuts --no-kactivities --width $W --height $H ${SCALE:+--scale $SCALE} --socket kwin-test >\"$F/kwin.log\" 2>&1 &
  KW=\$!
  for i in \$(seq 200); do [ -S \"$RT/kwin-test\" ] && break; sleep 0.05; done
  DISP=kwin-test
  sleep ${DELAY:-0}
  if [ -n \"${COMP:-}\" ]; then
    WAYLAND_DISPLAY=kwin-test \"${COMP:-}\" --backend winit --size ${W}x${H} --no-shell --dev-ipc >\"$F/comp.log\" 2>&1 &
    CP=\$!
    for i in \$(seq 200); do S=\$(cd \"$RT\" && ls wayland-* 2>/dev/null | grep -v lock | head -1); [ -n \"\$S\" ] && [ -S \"$RT/minice/comp.sock\" ] && break; sleep 0.05; done
    DISP=\$S
    sleep 0.5
  fi
  [ -n \"${APP_NO_BUS:-}\" ] && export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
  WAYLAND_DISPLAY=\$DISP HOME=\"$F/Home\" XDG_CONFIG_HOME=\"$F/Home/.config\" XDG_DATA_HOME=\"$F/data\" XDG_CACHE_HOME=\"$F/cache\" \
    \"$BIN\" $APP_ARGS
  RC=\$?
  [ -n \"\${CP:-}\" ] && { kill \$CP 2>/dev/null; wait \$CP 2>/dev/null; }
  kill \$KW 2>/dev/null; wait \$KW 2>/dev/null
  exit \$RC
" >"${LOG:-$F/run.log}" 2>&1 </dev/null
RC=$?
# services the private session activated (portal, secrets) outlive it: stop exactly those (their HOME is ours)
for p in /proc/[0-9]*; do
  grep -qz "^HOME=$KH\$" "$p/environ" 2>/dev/null && kill "${p#/proc/}" 2>/dev/null
done
exit $RC
