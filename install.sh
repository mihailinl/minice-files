#!/usr/bin/env bash
# Install Minice Files for this user only (nothing outside $HOME, no sudo):
#   ~/.local/bin/minice-files                                      the program
#   $XDG_DATA_HOME/applications/org.minice.Files.desktop           the launcher (Exec is the absolute path)
#   $XDG_DATA_HOME/icons/hicolor/*/apps/org.minice.Files.{svg,png} the icon (scalable + 16..256 px)
#   $XDG_DATA_HOME/minice-files/uninstall.sh                       removes all of it again, without the repo
# With --default it also becomes this user's file manager: folders open in it (xdg-mime, the previous choice is kept
# for uninstall.sh) and other apps' "Show in folder" reaches it (a D-Bus service file for org.freedesktop.FileManager1).
# With --file-dialogs, apps that open and save files through xdg-desktop-portal get Minice's file dialogs:
#   $XDG_DATA_HOME/xdg-desktop-portal/portals/minice.portal, a D-Bus service file for `minice-files --portal`, and in
#   $XDG_CONFIG_HOME/xdg-desktop-portal/<desktop>-portals.conf the line org.freedesktop.impl.portal.FileChooser=minice;...
#   (the rest of the file as it was, or the system's; the previous file is kept for uninstall.sh). The running portal
#   picks it up after `systemctl --user restart xdg-desktop-portal` (--restart-portal does it) or the next login.
#   `uninstall.sh --file-dialogs` switches only the dialogs off again.
#   ./install.sh [--default] [--file-dialogs [--restart-portal]] [--no-build]
# Env: CARGO_TARGET_DIR (where cargo builds), XDG_DATA_HOME, XDG_CONFIG_HOME, XDG_CURRENT_DESKTOP (KDE -> kde-portals.conf).
set -euo pipefail

# The session bus reads its service files once (dbus-broker): a service file written now is "not activatable" until
# it is told to look again, so the portal's FileChooser call failed on the owner's desktop (2026-12-12).
reload_bus() {
  busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 ||
    dbus-send --session --type=method_call --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig >/dev/null 2>&1 || true
}
here=$(cd "$(dirname "$0")" && pwd)
default=0; build=1; dialogs=0; restart_portal=0
for a in "$@"; do
  case $a in
    --default) default=1 ;;
    --file-dialogs) dialogs=1 ;;
    --restart-portal) restart_portal=1 ;;
    --no-build) build=0 ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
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
# The file dialog is a temporary placeholder until its design is done: it must not become anyone's real dialog.
# MINICE_FILES_ALLOW_PLACEHOLDER=1 is for test sessions only.
if [[ $dialogs == 1 && $("$target/release/minice-files" --chooser-ui-kind 2>/dev/null) != minice && ${MINICE_FILES_ALLOW_PLACEHOLDER:-} != 1 ]]; then
  echo "--file-dialogs: this build's file dialog is still the temporary placeholder; not switching file dialogs over" >&2
  exit 1
fi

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
  reload_bus
  echo "Files is now the file manager for folders and \"Show in folder\" (uninstall.sh puts the previous one back)"
fi

if [[ $dialogs == 1 ]]; then
  config=${XDG_CONFIG_HOME:-$HOME/.config}
  desk=${XDG_CURRENT_DESKTOP:-KDE}; desk=${desk%%:*}; desk=${desk,,}
  conf=$config/xdg-desktop-portal/$desk-portals.conf
  backup=$state/portals-backup
  mkdir -p "$data/xdg-desktop-portal/portals" "$data/dbus-1/services" "$backup" "$(dirname "$conf")"
  install -Dm644 "$here/assets/portal/minice.portal" "$data/xdg-desktop-portal/portals/minice.portal"
  printf '[D-BUS Service]\nName=org.freedesktop.impl.portal.desktop.minice\nExec=%s --portal\n' "$bin_dir/minice-files" \
    >"$data/dbus-1/services/org.freedesktop.impl.portal.desktop.minice.service"
  # the user's file before the first --file-dialogs, kept exactly (or a note that there was none)
  if [[ ! -e $backup/$desk-portals.conf && ! -e $backup/$desk-portals.conf.absent ]]; then
    if [[ -f $conf ]]; then cp -p "$conf" "$backup/$desk-portals.conf"; else : >"$backup/$desk-portals.conf.absent"; fi
  fi
  # xdg-desktop-portal reads only the first config it finds, so ours carries everything the one in force says
  src=
  for c in "$conf" "$config/xdg-desktop-portal/portals.conf" "/etc/xdg/xdg-desktop-portal/$desk-portals.conf" \
           "/usr/share/xdg-desktop-portal/$desk-portals.conf" "/usr/local/share/xdg-desktop-portal/$desk-portals.conf"; do
    [[ -f $c ]] && { src=$c; break; }
  done
  base=$( [[ -n $src ]] && cat "$src" || printf '[preferred]\ndefault=kde;gtk\n' )
  fallback=$(printf '%s\n' "$base" | sed -n 's/^[[:space:]]*default[[:space:]]*=[[:space:]]*//p' | head -n 1)
  line="org.freedesktop.impl.portal.FileChooser=minice;${fallback:-kde;gtk}"
  line=${line%;}
  printf '%s\n' "$base" | awk -v line="$line" '
    /^[[:space:]]*org\.freedesktop\.impl\.portal\.FileChooser[[:space:]]*=/ { next }
    { print }
    /^[[:space:]]*\[preferred\][[:space:]]*$/ && !done { print line; done = 1 }
    END { if (!done) { print "[preferred]"; print line } }' >"$conf.minice-new"
  mv "$conf.minice-new" "$conf"
  cp -p "$conf" "$backup/$desk-portals.conf.written"
  reload_bus
  echo "file dialogs: apps using xdg-desktop-portal now get Minice's (uninstall.sh --file-dialogs switches them back)"
  if [[ $restart_portal == 1 ]]; then
    systemctl --user try-restart xdg-desktop-portal.service && echo "xdg-desktop-portal restarted"
  else
    echo "restart xdg-desktop-portal to apply it now: systemctl --user restart xdg-desktop-portal (or log out and in)"
  fi
fi
