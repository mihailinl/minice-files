#!/usr/bin/env bash
# The file chooser portal in a vplasma test session (never the live desktop), driven with vinput.
#   tools/portal-session-test.sh SESSION bus      the backend on a private dbus-daemon inside the session, called
#                                                 like xdg-desktop-portal calls it (Open, Save, Choose folder,
#                                                 Save several, Escape = cancelled, Request.Close)
#   tools/portal-session-test.sh SESSION portal   install.sh --file-dialogs into the SESSION's own XDG dirs, restart
#                                                 the session's xdg-desktop-portal, then org.freedesktop.portal.Desktop
#                                                 OpenFile / SaveFile round trips; uninstall.sh --file-dialogs after
# Keys: type-to-select picks a file, Enter accepts (Open, Folder, Save several), the name field's Enter saves.
# Env: MINICE_FILES_BIN (default $CARGO_TARGET_DIR/debug/minice-files), SHOTS=DIR (a session screenshot of every
# dialog before it is answered). Files are written only under ~/buildfs/tmp/files-test-portal.*; exit 0 = pass.
set -euo pipefail
session=${1:?usage: portal-session-test.sh SESSION bus|portal}; what=${2:?bus or portal}
here=$(cd "$(dirname "$0")/.." && pwd)
VP=${VPLASMA:-$HOME/dev/minice-desktop/tools/vplasma.sh}
VI=${VINPUT:-$HOME/dev/minice-desktop/tools/vinput.sh}
VW=${VWINDOWS:-$HOME/dev/minice-desktop/tools/vwindows.sh}
bin=${MINICE_FILES_BIN:-${CARGO_TARGET_DIR:-$here/target}/debug/minice-files}
[[ -x $bin ]] || { echo "no binary at $bin" >&2; exit 2; }
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
fix=$(mktemp -d "$HOME/buildfs/tmp/files-test-portal.XXXXXX")
mkdir -p "$fix/docs" "$fix/out" "$fix/shim/release"
touch "$fix/docs/picked" "$fix/docs/other" "$fix/docs/report" "$fix/docs/notes.txt"
client=$here/tools/portal-client.py
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  "$here/tools/vrun.sh" "$session" pbus stop || true
  "$here/tools/vrun.sh" "$session" portal stop || true
  rm -rf "$fix"
}
trap cleanup EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0
shot() { [[ -z ${SHOTS:-} ]] || { mkdir -p "$SHOTS"; "$VP" shot "$session" "$SHOTS/$1.png" >/dev/null; }; }

# ask CLIENT-ARGS..., wait for the dialog, do the vinput STEPS, and check the answer has every EXPECT fragment
#   ask "STEPS" "EXPECT|EXPECT" client-args...
ask() {
  local steps=$1 expect=$2; shift 2
  n=$((n + 1))
  local out=$fix/answer-$n.json
  "$VP" exec "$session" -- env ${BUS:+DBUS_SESSION_BUS_ADDRESS=$BUS} python3 "$client" "$@" >"$out" 2>"$out.err" &
  pids+=($!)
  local waiter=$!
  # the dialog is a window with "Portal test" / "Round trip" in its title
  for _ in $(seq 100); do
    "$VW" "$session" 2>/dev/null | grep -qiE "portal test|round trip" && break
    sleep 0.2
  done
  sleep 0.5
  shot "dialog-$n"
  # shellcheck disable=SC2086
  [[ -z $steps ]] || "$VI" "$session" $steps
  wait "$waiter" || true
  local got; got=$(cat "$out")
  local IFS='|'
  for e in $expect; do [[ $got == *"$e"* ]] || fail "answer $n: want $e, got: $got $(tail -3 "$out.err")"; done
  echo "ok $n: $got"
}

if [[ $what == bus ]]; then
  BUS=unix:path=$fix/bus
  "$here/tools/vrun.sh" "$session" pbus -- dbus-daemon --session --address="$BUS" --nofork --nopidfile >/dev/null
  for _ in $(seq 50); do [[ -S $fix/bus ]] && break; sleep 0.1; done
  "$here/tools/vrun.sh" "$session" portal -- env DBUS_SESSION_BUS_ADDRESS="$BUS" XDG_STATE_HOME="$fix/state" "$bin" --portal >/dev/null
  sleep 0.5
  h=/org/freedesktop/portal/desktop/request/1_1
  ask "type picked key 28" '"code": 0|"uris": ["file://'"$fix"'/docs/picked"]' impl OpenFile $h/a folder="$fix/docs"
  # an existing name: Save asks first, Enter on the sheet replaces
  ask "key 28 wait 600 key 28" '"code": 0|"uris": ["file://'"$fix"'/docs/report"]' impl SaveFile $h/b folder="$fix/docs" name=report
  ask "key 28" '"code": 0|"uris": ["file://'"$fix"'/out"]' impl OpenFile $h/c folder="$fix/out" directory=1
  ask "key 28" '"code": 0|"file://'"$fix"'/out/one.txt"|"file://'"$fix"'/out/two.txt"' impl SaveFiles $h/d folder="$fix/out" files=one.txt,two.txt
  ask "type notes key 28" '"code": 0|"uris": ["file://'"$fix"'/docs/notes.txt"]|"choices": [["enc", "latin1"], ["ro", "true"]]|"current_filter": ["Text", [[0, "*.txt"]]]' \
    impl OpenFile $h/e folder="$fix/docs" filter=Text:*.txt filter=All:* choice=enc:Encoding:utf8/latin1:latin1 choice=ro:Read\ only::true
  ask "type picked key 1" '"code": 1' impl OpenFile $h/f folder="$fix/docs"
  # the app closes its request while the dialog is open
  ( sleep 3; "$VP" exec "$session" -- env DBUS_SESSION_BUS_ADDRESS="$BUS" python3 "$client" close $h/g ) &
  pids+=($!)
  ask "" '"code": 1' impl OpenFile $h/g folder="$fix/docs"
  # the app's last folder: no current_folder now, the dialog starts in docs (where picked was chosen)
  ask "type picked key 28" '"uris": ["file://'"$fix"'/docs/picked"]' impl OpenFile $h/h
  echo "PASS portal backend on a private bus ($n dialogs)"
elif [[ $what == portal ]]; then
  ln -s "$bin" "$fix/shim/release/minice-files"
  "$VP" exec "$session" -- env MINICE_FILES_ALLOW_PLACEHOLDER=1 CARGO_TARGET_DIR="$fix/shim" "$here/install.sh" --no-build --file-dialogs | tail -2
  # restart the session's own xdg-desktop-portal (found by the session's runtime dir; never the live one)
  rt=$("$VP" env "$session" | sed -n 's/^XDG_RUNTIME_DIR=//p')
  for p in $(pgrep -x xdg-desktop-por || true); do
    # the name is cut at 15 characters: -kde and -gtk match too
    [[ $(readlink "/proc/$p/exe" 2>/dev/null) == /usr/lib/xdg-desktop-portal ]] || continue
    if tr '\0' '\n' <"/proc/$p/environ" 2>/dev/null | grep -qx "XDG_RUNTIME_DIR=$rt"; then kill "$p"; echo "stopped the session's xdg-desktop-portal ($p)"; fi
  done
  sleep 1
  ask "type picked key 28" '"code": 0|"uris": ["file://'"$fix"'/docs/picked"]' portal OpenFile folder="$fix/docs"
  ask "key 28" '"code": 0|"uris": ["file://'"$fix"'/out/new"]' portal SaveFile folder="$fix/out" name=new
  ask "key 1" '"code": 1' portal OpenFile folder="$fix/docs"
  "$VP" exec "$session" -- "$("$VP" env "$session" | sed -n 's/^XDG_DATA_HOME=//p')/minice-files/uninstall.sh" --file-dialogs | tail -1
  echo "PASS portal round trip through xdg-desktop-portal ($n dialogs)"
else
  fail "bus or portal, not $what"
fi
