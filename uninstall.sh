#!/usr/bin/env bash
# Remove what install.sh put in place, and give folders back to the file manager that had them before --default.
# Your files, bookmarks and settings (~/.config/minice) are not touched.
# The file dialogs (install.sh --file-dialogs) are switched off too: the portals.conf from before comes back exactly
# (if you edited it since, only the FileChooser line goes, your other edits stay).
#   ./uninstall.sh [--file-dialogs], or $XDG_DATA_HOME/minice-files/uninstall.sh (install.sh puts a copy there)
#   --file-dialogs   switch only the file dialogs off; Files stays installed
set -euo pipefail

# The session bus reads its service files once (dbus-broker): a service file written now is "not activatable" until
# it is told to look again, so the portal's FileChooser call failed on the owner's desktop (2026-12-12).
reload_bus() {
  busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 ||
    dbus-send --session --type=method_call --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig >/dev/null 2>&1 || true
}
data=${XDG_DATA_HOME:-$HOME/.local/share}
state=$data/minice-files
svc=$data/dbus-1/services/org.freedesktop.FileManager1.service
only_dialogs=0
for a in "$@"; do
  case $a in
    --file-dialogs) only_dialogs=1 ;;
    -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
    *) echo "unknown option $a (see --help)" >&2; exit 2 ;;
  esac
done

dialogs_off() {
  local config=${XDG_CONFIG_HOME:-$HOME/.config} backup=$state/portals-backup f name conf
  rm -f "$data/xdg-desktop-portal/portals/minice.portal"
  local dsvc=$data/dbus-1/services/org.freedesktop.impl.portal.desktop.minice.service
  if [[ -f $dsvc ]] && grep -q 'minice-files' "$dsvc"; then rm -f "$dsvc"; fi
  [[ -d $backup ]] || return 0
  for f in "$backup"/*-portals.conf.written; do
    [[ -e $f ]] || continue
    name=$(basename "$f" .written); conf=$config/xdg-desktop-portal/$name
    if [[ -f $conf ]] && ! cmp -s "$conf" "$f"; then
      # edited since install: keep the edits, drop only our line
      sed -i '/^[[:space:]]*org\.freedesktop\.impl\.portal\.FileChooser[[:space:]]*=[[:space:]]*minice/d' "$conf"
      echo "$conf was edited after install: only the Minice file chooser line was removed"
    elif [[ -f $backup/$name ]]; then
      cp -p "$backup/$name" "$conf"
    elif [[ -e $backup/$name.absent ]]; then
      rm -f "$conf"
      rmdir "$config/xdg-desktop-portal" 2>/dev/null || true
    fi
  done
  rm -rf "$backup"
  reload_bus
  echo "file dialogs: back to the desktop's (restart xdg-desktop-portal or log out and in to apply it now)"
}

dialogs_off
[[ $only_dialogs == 1 ]] && exit 0

if [[ -f $svc ]] && grep -q 'minice-files' "$svc"; then rm -f "$svc"; fi
cur=$(command -v xdg-mime >/dev/null && xdg-mime query default inode/directory 2>/dev/null || true)
if [[ $cur == org.minice.Files.desktop || $cur == minice-files.desktop ]]; then
  if [[ -s $state/previous-default ]]; then
    xdg-mime default "$(cat "$state/previous-default")" inode/directory
  else
    # no previous choice was recorded: drop ours so the desktop's own default applies again
    mimeapps=${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list
    [[ -f $mimeapps ]] && sed -i -e '/^inode\/directory=minice-files\.desktop;\?$/d' -e '/^inode\/directory=org\.minice\.Files\.desktop;\?$/d' "$mimeapps"
  fi
fi
rm -rf "$state"
rm -f "$HOME/.local/bin/minice-files" "$data/applications/org.minice.Files.desktop" "$data/icons/hicolor"/*/apps/org.minice.Files.{svg,png}
# the names before 2026-12-11
rm -f "$data/applications/minice-files.desktop" "$data/icons/hicolor/scalable/apps/minice-files.svg"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" 2>/dev/null || true
echo "Minice Files removed"
