#!/usr/bin/env bash
# Remove what install.sh put in place, and give folders back to the file manager that had them before --default.
# Your files, bookmarks and settings (~/.config/minice) are not touched.
#   ./uninstall.sh, or $XDG_DATA_HOME/minice-files/uninstall.sh (install.sh puts a copy there)
set -euo pipefail
data=${XDG_DATA_HOME:-$HOME/.local/share}
state=$data/minice-files
svc=$data/dbus-1/services/org.freedesktop.FileManager1.service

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
