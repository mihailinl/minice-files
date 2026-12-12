#!/usr/bin/env bash
# install.sh (over an install from before the org.minice.Files rename), then the uninstall.sh copy it leaves in
# $XDG_DATA_HOME/minice-files, under a throwaway $HOME (a stub binary, no build): every installed file is there under
# one name, the old names are gone, and the copy removes all of it without the repo.
# Then --file-dialogs: refused for the placeholder dialog; switched on and off again, the user's portals.conf comes
# back byte for byte (or goes, if there was none), and edits made after install survive.
#   tools/test-install.sh     (exit 0 = pass)
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
root=$(mktemp -d "${TMPDIR:-/tmp}/files-test-install.XXXXXX")
trap 'rm -rf "$root"' EXIT
export HOME=$root/home XDG_DATA_HOME=$root/home/.local/share XDG_CONFIG_HOME=$root/home/.config
mkdir -p "$HOME" "$root/target/release"
# the stub answers --chooser-ui-kind like the real binary: "placeholder" until the designed dialog exists
printf '#!/bin/sh\n[ "$1" = --chooser-ui-kind ] && echo "${STUB_KIND:-placeholder}"\nexit 0\n' >"$root/target/release/minice-files"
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

# --- file dialogs ---
export XDG_CURRENT_DESKTOP=KDE
# busctl is stubbed: the session bus must be told to reread its service files (ReloadConfig), and the test must not
# talk to the real bus
mkdir -p "$root/bin"
printf '#!/bin/sh\necho "$*" >>"%s/busctl.log"\n' "$root" >"$root/bin/busctl"; chmod +x "$root/bin/busctl"
export PATH=$root/bin:$PATH
conf=$XDG_CONFIG_HOME/xdg-desktop-portal/kde-portals.conf
portal=$XDG_DATA_HOME/xdg-desktop-portal/portals/minice.portal
dsvc=$XDG_DATA_HOME/dbus-1/services/org.freedesktop.impl.portal.desktop.minice.service
inst() { CARGO_TARGET_DIR=$root/target "$here/install.sh" --no-build "$@" >/dev/null; }

# the placeholder dialog is refused, and nothing about dialogs is written
if inst --file-dialogs 2>/dev/null; then fail "--file-dialogs installed the placeholder dialog"; fi
[[ ! -e $portal && ! -e $conf ]] || fail "a refused --file-dialogs still wrote portal files"

# a user file with its own lines: they stay, the FileChooser line is ours, uninstall gives the file back exactly
mkdir -p "$(dirname "$conf")"
printf '# my portals\n[preferred]\ndefault=kde;gtk\norg.freedesktop.impl.portal.FileChooser=gtk\norg.freedesktop.impl.portal.Secret=kwallet\n' >"$conf"
cp -p "$conf" "$root/original.conf"
MINICE_FILES_ALLOW_PLACEHOLDER=1 inst --file-dialogs
grep -q 'ReloadConfig' "$root/busctl.log" 2>/dev/null || fail "--file-dialogs wrote a D-Bus service file but did not make the bus reread it (ReloadConfig)"
[[ -f $portal ]] && grep -qx 'Interfaces=org.freedesktop.impl.portal.FileChooser' "$portal" || fail "no minice.portal"
grep -qx 'DBusName=org.freedesktop.impl.portal.desktop.minice' "$portal" || fail "minice.portal names another bus name"
grep -qx "Exec=$HOME/.local/bin/minice-files --portal" "$dsvc" || fail "no D-Bus service for the portal"
grep -qx 'org.freedesktop.impl.portal.FileChooser=minice;kde;gtk' "$conf" || fail "FileChooser is not minice first: $(cat "$conf")"
[[ $(grep -c 'FileChooser=' "$conf") == 1 ]] || fail "the old FileChooser line is still there"
grep -qx 'org.freedesktop.impl.portal.Secret=kwallet' "$conf" && grep -qx '# my portals' "$conf" || fail "the user's lines were lost"
# the FileChooser line is inside [preferred]
awk '/^\[/{s=$0} /FileChooser=minice/{print s}' "$conf" | grep -qx '\[preferred\]' || fail "the line is outside [preferred]"
# installing twice keeps the first backup
MINICE_FILES_ALLOW_PLACEHOLDER=1 inst --file-dialogs
"$XDG_DATA_HOME/minice-files/uninstall.sh" --file-dialogs >/dev/null
cmp -s "$conf" "$root/original.conf" || fail "uninstall --file-dialogs did not restore the user's file exactly"
[[ ! -e $portal && ! -e $dsvc ]] || fail "portal files left after uninstall --file-dialogs"
[[ -x $HOME/.local/bin/minice-files ]] || fail "uninstall --file-dialogs removed Files itself"

# no user file before: one is written from the system's (or a minimal one), and removed again
rm -f "$conf"
STUB_KIND=minice inst --file-dialogs
grep -q '^org.freedesktop.impl.portal.FileChooser=minice' "$conf" || fail "no FileChooser line in a new file"
grep -q '^default=' "$conf" || fail "the new file has no default= line"
"$XDG_DATA_HOME/minice-files/uninstall.sh" --file-dialogs >/dev/null
[[ ! -e $conf ]] || fail "the file install.sh created is still there"

# edited after install: the edit stays, only our line goes; a full uninstall switches dialogs off too
STUB_KIND=minice inst --file-dialogs
echo 'org.freedesktop.impl.portal.Screenshot=kde' >>"$conf"
(cd "$root" && "$XDG_DATA_HOME/minice-files/uninstall.sh" >/dev/null)
grep -qx 'org.freedesktop.impl.portal.Screenshot=kde' "$conf" || fail "the user's edit after install was lost"
! grep -q 'FileChooser=minice' "$conf" || fail "the minice line survived a full uninstall"
[[ ! -e $portal && ! -e $dsvc && ! -e $HOME/.local/bin/minice-files ]] || fail "a full uninstall left files"
echo "PASS install.sh --file-dialogs / uninstall.sh --file-dialogs"
