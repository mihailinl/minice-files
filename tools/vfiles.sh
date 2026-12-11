#!/usr/bin/env bash
# Run Files inside a minice-desktop test session (never on the live desktop), on the mockup fixture.
#   tools/vfiles.sh SESSION [--live-config] [-- files args...]
# HOME is the fixture's home (tools/mockup-fixture.sh). The config is a snapshot of the session's (kdeglobals, kwinrc,
# the Minice theme choice) with the fixture's user dirs, so the sidebar shows the fixture; --live-config uses the
# session's own config instead (to watch a palette or button-layout change repaint live).
# Env: BIN (default the release build), MINICE_GLASS / MINICE_BUTTONS pass through.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; shift
live=0
[[ ${1:-} == --live-config ]] && { live=1; shift; }
[[ ${1:-} == -- ]] && shift
BIN=${BIN:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}/release/minice-files}
VPLASMA=${VPLASMA:-$HOME/dev/minice-desktop/tools/vplasma.sh}
fx=$HOME/buildfs/tmp/files-test-mockup
[[ -d $fx/home ]] || "$here/mockup-fixture.sh" "$fx" >/dev/null
envs=(HOME="$fx/home")
if [[ $live == 0 ]]; then
  sconf=$HOME/buildfs/tmp/minice-vplasma/$session/config
  c=$fx/config; rm -rf "$c"; mkdir -p "$c/minice-desktop" "$c/minice"
  for f in kdeglobals kwinrc; do [[ -f $sconf/$f ]] && cp "$sconf/$f" "$c/$f"; done
  [[ -f $sconf/minice-desktop/theme.json ]] && cp "$sconf/minice-desktop/theme.json" "$c/minice-desktop/"
  [[ -f $sconf/minice/apps.json ]] && cp "$sconf/minice/apps.json" "$c/minice/"
  printf 'XDG_DESKTOP_DIR="$HOME/Desktop"\nXDG_DOCUMENTS_DIR="$HOME/Documents"\nXDG_DOWNLOAD_DIR="$HOME/Downloads"\nXDG_PICTURES_DIR="$HOME/Pictures"\nXDG_MUSIC_DIR="$HOME/Music"\nXDG_VIDEOS_DIR="$HOME/Videos"\n' >"$c/user-dirs.dirs"
  envs+=(XDG_CONFIG_HOME="$c")
fi
for v in MINICE_GLASS MINICE_BUTTONS MINICE_REDUCED_MOTION MINICE_FILES_TRACE MINICE_FILES_THROTTLE_MS; do
  [[ -n ${!v:-} ]] && envs+=("$v=${!v}")
done
exec "$here/vrun.sh" "$session" files -- env "${envs[@]}" "$BIN" "$@"
