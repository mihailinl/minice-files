#!/usr/bin/env bash
# The README's screenshots, each one state of Files on the mockup fixture in a vplasma session (tools/session-shot.sh):
#   tools/readme-shots.sh SESSION [NAME...]     -> docs/screenshots/NAME.png (default: grid list menu breeze circles)
# The session must be running (~/dev/minice-desktop/tools/vplasma.sh start SESSION) with the Minice theme applied.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; shift
names=("$@"); [[ ${#names[@]} -gt 0 ]] || names=(grid list menu breeze circles)
fx=$HOME/buildfs/tmp/files-test-mockup
"$here/mockup-fixture.sh" "$fx" >/dev/null
work=$HOME/buildfs/tmp/files-test-readme-shots; mkdir -p "$work"
h=$fx/home
script() {
  case $1 in
    grid|circles) printf 'cd %s\nwait 700\nselect Cargo.toml\nwait 600000\n' "$h/Projects/astra" ;;
    list) printf 'cd %s\nview list\nwait 700\nselect wallpaper-aurora-2560x1440.jpg\nwait 600000\n' "$h/Downloads" ;;
    breeze) printf 'cd %s\nwait 700\nselect astra\nwait 600000\n' "$h/Projects" ;;
    menu) printf 'cd %s\nwait 700\ncopyjob %s %s %s %s\nselect Cargo.toml\nwait 300\ncontext 712 456\nwait 600000\n' \
      "$h/Projects/astra" "$h/Storage" "$fx/copy-src/astra-backup.tar" "$fx/copy-src/models.tar" "$fx/copy-src/voices.tar" ;;
    *) echo "unknown shot $1" >&2; exit 2 ;;
  esac
}
for n in "${names[@]}"; do
  script "$n" >"$work/$n.txt"
  case $n in
    breeze) args=(--breeze); envs=(MINICE_GLASS=0) ;;
    circles) args=(--layout XIA/M); envs=(MINICE_BUTTONS=circles) ;;
    menu) args=(); envs=(MINICE_FILES_THROTTLE_MS=60) ;;
    *) args=(); envs=() ;;
  esac
  out=$(env "${envs[@]}" OUT="$work" "$here/session-shot.sh" "$session" "$n" "$work/$n.txt" "${args[@]}")
  cp "$out" "$here/../docs/screenshots/$n.png"
  echo "docs/screenshots/$n.png"
done
