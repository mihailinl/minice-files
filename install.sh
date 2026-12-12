#!/usr/bin/env bash
# Install Minice Files for this user only (nothing outside $HOME, no sudo):
#   ~/.local/bin/minice-files                                      the program
#   $XDG_DATA_HOME/applications/org.minice.Files.desktop           the launcher (Exec is the absolute path)
#   $XDG_DATA_HOME/icons/hicolor/*/apps/org.minice.Files.{svg,png} the icon (scalable + 16..256 px)
#   $XDG_DATA_HOME/minice-files/uninstall.sh                       removes all of it again, without the repo
# With --default it also becomes this user's file manager: folders open in it (xdg-mime, the previous choice is kept
# for uninstall.sh) and other apps' "Show in folder" reaches it (a D-Bus service file for org.freedesktop.FileManager1).
#   ./install.sh [--default] [--no-build]
# Env: CARGO_TARGET_DIR (where cargo builds), XDG_DATA_HOME, XDG_CONFIG_HOME.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
default=0; build=1
for a in "$@"; do
  case $a in
    --default) default=1 ;;
    --no-build) build=0 ;;
    -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
    *) echo "unknown option $a (see --help)" >&2; exit 2 ;;
  esac
done
bin_dir=$HOME/.local/bin
data=${XDG_DATA_HOME:-$HOME/.local/share}
state=$data/minice-files
target=${CARGO_TARGET_DIR:-$here/target}

if [[ $build == 1 ]]; then
  (cd "$here" && cargo build --release)
fi
[[ -x $target/release/minice-files ]] || { echo "no build at $target/release/minice-files (run without --no-build)" >&2; exit 1; }

install -Dm755 "$target/release/minice-files" "$bin_dir/minice-files"
# one name for the app id, the launcher and the icon (KWin and the dock go app id -> .desktop -> Icon)
install -Dm644 "$here/assets/icons/org.minice.Files.svg" "$data/icons/hicolor/scalable/apps/org.minice.Files.svg"
for png in "$here"/assets/icons/hicolor/*/apps/org.minice.Files.png; do
  size=$(basename "$(dirname "$(dirname "$png")")")
  install -Dm644 "$png" "$data/icons/hicolor/$size/apps/org.minice.Files.png"
done
mkdir -p "$data/applications"
sed "s|^Exec=minice-files|Exec=$bin_dir/minice-files|" "$here/org.minice.Files.desktop" >"$data/applications/org.minice.Files.desktop"
# the names before 2026-12-11
rm -f "$data/applications/minice-files.desktop" "$data/icons/hicolor/scalable/apps/minice-files.svg"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" || true
command -v gtk-update-icon-cache >/dev/null && [[ -f $data/icons/hicolor/index.theme ]] && gtk-update-icon-cache -q "$data/icons/hicolor" || true
mkdir -p "$state"
install -Dm755 "$here/uninstall.sh" "$state/uninstall.sh"
echo "installed $bin_dir/minice-files (remove it with $state/uninstall.sh)"

if [[ $default == 1 ]]; then
  mkdir -p "$data/dbus-1/services"
  if command -v xdg-mime >/dev/null; then
    prev=$(xdg-mime query default inode/directory 2>/dev/null || true)
    [[ -n $prev && $prev != org.minice.Files.desktop && $prev != minice-files.desktop && ! -f $state/previous-default ]] && echo "$prev" >"$state/previous-default"
    xdg-mime default org.minice.Files.desktop inode/directory
  fi
  printf '[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=%s --service\n' "$bin_dir/minice-files" \
    >"$data/dbus-1/services/org.freedesktop.FileManager1.service"
  echo "Files is now the file manager for folders and \"Show in folder\" (uninstall.sh puts the previous one back)"
fi
