#!/usr/bin/env bash
# Run Files inside a minice-desktop test session (never on the live desktop), on the mockup fixture.
#   tools/vfiles.sh SESSION [--live-config] [--breeze] [--layout LEFT/RIGHT] [-- files args...]
# HOME is the fixture's home (tools/mockup-fixture.sh). The config is a snapshot of the session's (kdeglobals, kwinrc,
# the Minice theme choice) with the fixture's user dirs, so the sidebar shows the fixture; --live-config uses the
# session's own config instead (to watch a palette or button-layout change repaint live). --breeze: stock Plasma's
# Breeze Dark colours instead of the Minice theme; --layout XIA/M: kwinrc's ButtonsOnLeft / ButtonsOnRight.
# Env: BIN (default the release build), MINICE_GLASS / MINICE_BUTTONS / MINICE_SCROLL_TRACE / ICED_BACKEND pass through.
# Disks: Files never sees the real UDisks2 here (a click would reach the real disks): it gets the fake one that
# tools/fake-udisks.sh starts, or none (MINICE_FILES_UDISKS_BUS overrides).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; shift
live=0; breeze=0; layout=
while [[ $# -gt 0 && $1 != -- ]]; do
  case $1 in
    --live-config) live=1 ;;
    --breeze) breeze=1 ;;
    --layout) layout=$2; shift ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done
[[ ${1:-} == -- ]] && shift
BIN=${BIN:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}/release/minice-files}
VPLASMA=${VPLASMA:-$HOME/dev/minice-desktop/tools/vplasma.sh}
fx=$HOME/buildfs/tmp/files-test-mockup
[[ -d $fx/home ]] || "$here/mockup-fixture.sh" "$fx" >/dev/null
udisks=${MINICE_FILES_UDISKS_BUS:-}
[[ -z $udisks && -s $HOME/buildfs/tmp/files-test-udisks/address ]] && udisks=$(cat "$HOME/buildfs/tmp/files-test-udisks/address")
envs=(HOME="$fx/home" MINICE_FILES_UDISKS_BUS="${udisks:-unix:path=$fx/no-udisks-here}")
if [[ $live == 0 ]]; then
  sconf=$HOME/buildfs/tmp/minice-vplasma/$session/config
  c=$fx/config; rm -rf "$c"; mkdir -p "$c/minice-desktop" "$c/minice"
  for f in kdeglobals kwinrc; do [[ -f $sconf/$f ]] && cp "$sconf/$f" "$c/$f"; done
  [[ -f $sconf/minice-desktop/theme.json ]] && cp "$sconf/minice-desktop/theme.json" "$c/minice-desktop/"
  [[ -f $sconf/minice/apps.json ]] && cp "$sconf/minice/apps.json" "$c/minice/"
  if [[ $breeze == 1 ]]; then
    { cat /usr/share/color-schemes/BreezeDark.colors; printf '\n[General]\nColorScheme=BreezeDark\n'; } >"$c/kdeglobals"
    rm -f "$c/minice-desktop/theme.json"
  fi
  if [[ -n $layout ]]; then
    { grep -v '^ButtonsOn' "$c/kwinrc" 2>/dev/null | sed '/^\[org.kde.kdecoration2\]/d'; printf '\n[org.kde.kdecoration2]\nButtonsOnLeft=%s\nButtonsOnRight=%s\n' "${layout%/*}" "${layout#*/}"; } >"$c/kwinrc.new"
    mv "$c/kwinrc.new" "$c/kwinrc"
  fi
  printf 'XDG_DESKTOP_DIR="$HOME/Desktop"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\nXDG_DOWNLOAD_DIR="$HOME/Downloads"\nXDG_PICTURES_DIR="$HOME/Pictures"\nXDG_MUSIC_DIR="$HOME/Music"\nXDG_VIDEOS_DIR="$HOME/Videos"\n' >"$c/user-dirs.dirs"
  envs+=(XDG_CONFIG_HOME="$c")
fi
for v in WAYLAND_DEBUG MINICE_LANG MINICE_FILES_SHOTS MINICE_SLOW_MOTION MINICE_GLASS MINICE_GLASS_NO_SHADOW MINICE_BUTTONS MINICE_REDUCED_MOTION MINICE_FILES_TRACE MINICE_FILES_THROTTLE_MS MINICE_SCROLL_TRACE ICED_BACKEND MINICE_FILES_PPROF MINICE_FILES_PPROF_WAIT MINICE_FILES_PPROF_SECS RUST_BACKTRACE; do
  [[ -n ${!v:-} ]] && envs+=("$v=${!v}")
done
exec "$here/vrun.sh" "$session" files -- env "${envs[@]}" "$BIN" "$@"
