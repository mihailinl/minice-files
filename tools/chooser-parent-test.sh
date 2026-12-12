#!/usr/bin/env bash
# The file chooser over the window that asked for it, in a vplasma test session: a stand-in app (minice-glass
# `examples/foreign_parent`, one saturated colour) exports its window with xdg-foreign, is moved off-centre, and asks
# for the dialog with its handle. Checks that the dialog opens centred on it (both a parent smaller than the dialog and
# a bigger one), that winit set the parent and the modal hint before the window's first commit (WAYLAND_DEBUG), and
# measures what KWin does to the parent of a modal dialog (a pixel of the parent beside the dialog, before and after).
#   tools/chooser-parent-test.sh SESSION        -> screenshots in $OUT (default ~/buildfs/tmp/files-shots/parent)
# Env: BIN (default the release build), PARENT_BIN (default the glass example's release build), SCALE (1.25).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}
T=${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}
BIN=${BIN:-$T/release/minice-files}; PARENT_BIN=${PARENT_BIN:-$T/release/examples/foreign_parent}
OUT=${OUT:-$HOME/buildfs/tmp/files-shots/parent}; SCALE=${SCALE:-1.25}
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
VD=$HOME/dev/minice-desktop/tools
mkdir -p "$OUT"
fail=0
stop_all() { "$here/vrun.sh" "$session" files stop; "$here/vrun.sh" "$session" parent stop; }
trap stop_all EXIT

geo() { "$VD/vwindows.sh" "$session" | awk -v c="$1" '$1 == c { print $2, $3, $4, $5; exit }'; }
pixel() { magick "$1" -format "%[fx:round(255*p{$(px "$2"),$(px "$3")}.r)] %[fx:round(255*p{$(px "$2"),$(px "$3")}.g)] %[fx:round(255*p{$(px "$2"),$(px "$3")}.b)]" info:; }
px() { python3 -c "print(round($1 * $SCALE))"; }
move_parent() {  # X Y: the stand-in's frame to (X, Y), through a KWin script
  local js=$TMPDIR/chooser-parent-move.js
  printf 'for (const w of workspace.windowList()) if (w.resourceClass == "org.minice.foreignparent" || w.resourceClass == "org.minice.ForeignParent") { const g = w.frameGeometry; w.frameGeometry = {x: %d, y: %d, width: g.width, height: g.height}; }\n' "$1" "$2" >"$js"
  "$VD/vplasma.sh" exec "$session" -- python3 - "$js" <<'PY'
import sys, dbus
bus = dbus.SessionBus()
def call(path, iface, method, sig, args):
    return bus.call_blocking("org.kde.KWin", path, iface, method, sig, args)
call("/Scripting", "org.kde.kwin.Scripting", "unloadScript", "s", ["chooser-parent-move"])
sid = call("/Scripting", "org.kde.kwin.Scripting", "loadScript", "ss", [sys.argv[1], "chooser-parent-move"])
call(f"/Scripting/Script{sid}", "org.kde.kwin.Script", "run", "", [])
call("/Scripting", "org.kde.kwin.Scripting", "unloadScript", "s", ["chooser-parent-move"])
PY
}

# one case: NAME PW PH PX PY [extra client args]
run_case() {
  local name=$1 pw=$2 ph=$3 x=$4 y=$5; shift 5
  "$here/vrun.sh" "$session" parent -- "$PARENT_BIN" "$pw" "$ph" >/dev/null
  local log=$TMPDIR/vrun-$session-parent.log handle=
  for _ in $(seq 100); do handle=$(grep -m1 '^wayland:' "$log" || true); [[ -n $handle ]] && break; sleep 0.1; done
  [[ -n $handle ]] || { echo "$name: the stand-in exported nothing" >&2; fail=1; return; }
  sleep 0.5; move_parent "$x" "$y"; sleep 0.8
  local pg; pg=$(geo org.minice.ForeignParent); [[ -n $pg ]] || pg=$(geo org.minice.foreignparent)
  read -r px0 py0 pw0 ph0 <<<"$pg"
  "$VD/vplasma.sh" shot "$session" "$OUT/$name-before.png" >/dev/null
  local answer=$OUT/$name.json; rm -f "$answer"
  WAYLAND_DEBUG=client BIN=/bin/bash "$here/vfiles.sh" "$session" -- "$here/chooser-run.sh" "$BIN" "$answer" - OpenFile /org/freedesktop/portal/desktop/request/1_1/parent "parent=$handle" "$@" >/dev/null
  sleep 3
  local dg; dg=$(geo org.minice.Files)
  [[ -n $dg ]] || { echo "$name: no dialog window" >&2; fail=1; return; }
  read -r dx dy dw dh <<<"$dg"
  "$VD/vplasma.sh" shot "$session" "$OUT/$name.png" >/dev/null
  local cx=$(( (2 * px0 + pw0) - (2 * dx + dw) )) cy=$(( (2 * py0 + ph0) - (2 * dy + dh) ))
  echo "$name: parent $px0,$py0 ${pw0}x$ph0  dialog $dx,$dy ${dw}x$dh  centre offset $((cx / 2)),$((cy / 2)) px"
  if (( cx * cx > 16 || cy * cy > 16 )); then echo "$name: FAIL the dialog is not centred on its parent" >&2; fail=1; fi
  # winit's requests, in order, up to the dialog's first commit of its toplevel surface
  local wl=$TMPDIR/vrun-$session-files.log
  local order; order=$(grep -aoE 'zxdg_imported_v2#[0-9]+\.set_parent_of|xdg_wm_dialog_v1#[0-9]+\.get_xdg_dialog|xdg_dialog_v1#[0-9]+\.set_modal|xdg_toplevel#[0-9]+\.set_app_id|wl_surface#[0-9]+\.commit' "$wl" | sed 's/#[0-9]*//' | awk '/set_app_id/ { seen = 1; next } seen && /commit/ { print; exit } seen { print }' | tr '\n' ' ')
  echo "$name: before the first commit: ${order:-nothing}"
  [[ $order == *set_parent_of*get_xdg_dialog* ]] || { echo "$name: FAIL no set_parent_of + get_xdg_dialog before the first commit" >&2; fail=1; }
  local modal=1; [[ " $* " == *" modal=0 "* ]] && modal=0
  if (( modal )); then
    [[ $order == *set_modal* ]] || { echo "$name: FAIL no set_modal before the first commit" >&2; fail=1; }
  else
    [[ $order != *set_modal* ]] || { echo "$name: FAIL set_modal on a dialog that is not modal" >&2; fail=1; }
  fi
  # a point of the parent beside the dialog (left of it), if there is one
  if (( dx > px0 + 40 )); then
    local sx=$(( px0 + 20 )) sy=$(( py0 + ph0 / 2 ))
    local before after; before=$(pixel "$OUT/$name-before.png" $sx $sy); after=$(pixel "$OUT/$name.png" $sx $sy)
    echo "$name: the parent at $sx,$sy before: $before  with the dialog: $after"
    if (( modal )) && [[ $before == "$after" ]]; then echo "$name: FAIL the parent of a modal dialog is not dimmed" >&2; fail=1; fi
    if (( !modal )) && [[ $before != "$after" ]]; then echo "$name: FAIL the parent of a dialog that is not modal changed" >&2; fail=1; fi
  fi
  "$VD/vinput.sh" "$session" key 1 >/dev/null 2>&1 || true
  sleep 1
  "$here/vrun.sh" "$session" files stop; "$here/vrun.sh" "$session" parent stop
  sleep 0.5
}

run_case small 640 400 160 120
run_case big 1500 950 420 130
run_case big-not-modal 1500 950 420 130 modal=0
echo "shots: $OUT"
exit $fail
