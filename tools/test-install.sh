#!/usr/bin/env bash
# install.sh (over an install from before the org.minice.Files rename), then the uninstall.sh copy it leaves in
# $XDG_DATA_HOME/minice-files, under a throwaway $HOME (a stub binary, no build): every installed file is there under
# one name, the old names are gone, and the copy removes all of it without the repo.
#   tools/test-install.sh     (exit 0 = pass)
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
root=$(mktemp -d "${TMPDIR:-/tmp}/files-test-install.XXXXXX")
trap 'rm -rf "$root"' EXIT
export HOME=$root/home XDG_DATA_HOME=$root/home/.local/share XDG_CONFIG_HOME=$root/home/.config
mkdir -p "$HOME" "$root/target/release"
printf '#!/bin/sh\nexit 0\n' >"$root/target/release/minice-files"
chmod +x "$root/target/release/minice-files"
fail() { echo "FAIL: $*" >&2; exit 1; }

# an install from before the rename: its launcher and icon go
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_DATA_HOME/icons/hicolor/scalable/apps"
touch "$XDG_DATA_HOME/applications/minice-files.desktop" "$XDG_DATA_HOME/icons/hicolor/scalable/apps/minice-files.svg"
CARGO_TARGET_DIR=$root/target "$here/install.sh" --no-build >/dev/null
for f in "$HOME/.local/bin/minice-files" "$XDG_DATA_HOME/applications/org.minice.Files.desktop" "$XDG_DATA_HOME/minice-files/uninstall.sh" \
         "$XDG_DATA_HOME/icons/hicolor/scalable/apps/org.minice.Files.svg"; do
  [[ -e $f ]] || fail "install.sh did not write $f"
done
for s in 16 24 32 48 64 128 256; do
  [[ -f $XDG_DATA_HOME/icons/hicolor/${s}x$s/apps/org.minice.Files.png ]] || fail "no ${s}px icon"
done
[[ ! -e $XDG_DATA_HOME/applications/minice-files.desktop ]] || fail "the old launcher is still there"
# one name: the app id in main.rs, the launcher's file name, its Icon= and StartupWMClass=
id=$(sed -n 's/^const APP_ID: &str = "\(.*\)";/\1/p' "$here/src/main.rs")
d=$XDG_DATA_HOME/applications/$id.desktop
[[ -f $d ]] || fail "no launcher named after the app id $id"
grep -qx "Icon=$id" "$d" && grep -qx "StartupWMClass=$id" "$d" || fail "Icon= / StartupWMClass= are not $id"
[[ -x $XDG_DATA_HOME/minice-files/uninstall.sh ]] || fail "the uninstall.sh copy is not executable"
cmp -s "$here/uninstall.sh" "$XDG_DATA_HOME/minice-files/uninstall.sh" || fail "the copy differs from uninstall.sh"

# the copy runs from outside the repo
(cd "$root" && "$XDG_DATA_HOME/minice-files/uninstall.sh" >/dev/null)
left=$(find "$HOME" -type f | grep -E 'minice-files|org\.minice\.Files' || true)
[[ -z $left ]] || fail "left after uninstall: $left"
echo "PASS install.sh / uninstall.sh copy"
