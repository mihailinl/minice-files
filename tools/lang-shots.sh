#!/usr/bin/env bash
# Files in the session's language, for checking a translation: each state on a compositor screenshot (session-shot.sh,
# chooser-shot.sh) on the mockup fixture.
#   tools/lang-shots.sh SESSION [NAME...]   -> $OUT/NAME.png (default all: main list menu props info dialog delete
#                                              location chooser)
# Start the session in Russian with `MINICE_VPLASMA_LANG=ru_RU ~/dev/minice-desktop/tools/vplasma.sh start SESSION`;
# MINICE_LANG=en (passed through vfiles.sh) shows the same states in English. Env: OUT (default
# ~/buildfs/tmp/files-shots/lang), BIN (default the release build).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}; shift
names=("$@"); [[ ${#names[@]} -gt 0 ]] || names=(main list menu props info dialog delete location chooser)
OUT=${OUT:-$HOME/buildfs/tmp/files-shots/lang}; mkdir -p "$OUT"
export BIN=${BIN:-${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}/release/minice-files}
fx=$HOME/buildfs/tmp/files-test-mockup
"$here/mockup-fixture.sh" "$fx" >/dev/null
h=$fx/home
work=$HOME/buildfs/tmp/files-test-lang-shots; mkdir -p "$work/conflict"
# a Cargo.toml to copy onto the fixture's one: the conflict dialog
printf '[package]\nname = "other"\n' >"$work/conflict/Cargo.toml"
script() {
  case $1 in
    main) printf 'cd %s\nwait 700\nselect Cargo.toml\nwait 600000\n' "$h/Projects/astra" ;;
    list) printf 'cd %s\nview list\nwait 700\nselect wallpaper-aurora-2560x1440.jpg\nwait 600000\n' "$h/Downloads" ;;
    menu) printf 'cd %s\nwait 700\ncopyjob %s %s %s %s\nselect Cargo.toml\nwait 300\ncontext 712 456\nwait 600000\n' \
      "$h/Projects/astra" "$h/Storage" "$fx/copy-src/astra-backup.tar" "$fx/copy-src/models.tar" "$fx/copy-src/voices.tar" ;;
    props) printf 'cd %s\nwait 700\nselect Cargo.toml\nprops\nwait 600000\n' "$h/Projects/astra" ;;
    info) printf 'cd %s\nwait 700\nselect wallpaper-aurora-2560x1440.jpg\ninfo\nwait 600000\n' "$h/Downloads" ;;
    dialog) printf 'cd %s\nwait 700\ncopyjob %s %s\nwait 600000\n' "$h/Projects/astra" "$h/Projects/astra" "$work/conflict/Cargo.toml" ;;
    delete) printf 'cd %s\nwait 700\nselect Cargo.toml\nkey shift-delete\nwait 600000\n' "$h/Projects/astra" ;;
    location) printf 'cd %s\nwait 700\nlocation\nlocation-text %s\nlocation-enter\nwait 600000\n' "$h/Projects/astra" "$h/Projects/nowhere/" ;;
    *) echo "unknown shot $1" >&2; exit 2 ;;
  esac
}
for n in "${names[@]}"; do
  if [[ $n == chooser ]]; then
    printf 'select aurora.jpg\nwait 900\n' >"$work/chooser.txt"
    OUT=$OUT "$here/chooser-shot.sh" "$session" chooser "$work/chooser.txt" -- OpenFile /h1 "filter=Images:*.jpg,*.png" "filter=All:*" multiple=true
    continue
  fi
  script "$n" >"$work/$n.txt"
  OUT=$OUT "$here/session-shot.sh" "$session" "$n" "$work/$n.txt"
done
