#!/usr/bin/env bash
# install.sh then the uninstall.sh copy it leaves in $XDG_DATA_HOME/minice-files, under a throwaway $HOME (a stub
# binary, no build): every installed file is there, and the copy removes all of it without the repo.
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

CARGO_TARGET_DIR=$root/target "$here/install.sh" --no-build >/dev/null
for f in "$HOME/.local/bin/minice-files" "$XDG_DATA_HOME/applications/minice-files.desktop" \
         "$XDG_DATA_HOME/icons/hicolor/scalable/apps/minice-files.svg" "$XDG_DATA_HOME/minice-files/uninstall.sh"; do
  [[ -e $f ]] || fail "install.sh did not write $f"
done
[[ -x $XDG_DATA_HOME/minice-files/uninstall.sh ]] || fail "the uninstall.sh copy is not executable"
cmp -s "$here/uninstall.sh" "$XDG_DATA_HOME/minice-files/uninstall.sh" || fail "the copy differs from uninstall.sh"

# the copy runs from outside the repo
(cd "$root" && "$XDG_DATA_HOME/minice-files/uninstall.sh" >/dev/null)
left=$(find "$HOME" -type f | grep -E 'minice-files' || true)
[[ -z $left ]] || fail "left after uninstall: $left"
echo "PASS install.sh / uninstall.sh copy"
