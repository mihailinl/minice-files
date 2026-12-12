#!/usr/bin/env bash
# The file chooser screens' folders (handoff v8 §6) on top of tools/mockup-fixture.sh: Downloads as in chooser-save
# (seven files), Pictures as in chooser-open (Screenshots, Wallpapers, five pictures, a Markdown sketch), Projects as
# in chooser-folder (eight folders with items). Writes ONLY under $HOME/buildfs/tmp/files-test-*; prints ROOT/home.
#   tools/chooser-fixture.sh [ROOT]      default $HOME/buildfs/tmp/files-test-mockup
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=${1:-$HOME/buildfs/tmp/files-test-mockup}
h=$("$here/mockup-fixture.sh" "$root")
y=$(date +%Y)
# Downloads: the save screen's seven (the mockup fixture has two more)
rm -f "$h/Downloads/kdeconnect-26.12.apk" "$h/Downloads/sherpa-onnx-v1.12.20.tar.bz2"
# Pictures
p=$h/Pictures
mkdir -p "$p/Screenshots" "$p/Wallpapers"
for i in $(seq 214); do : >"$p/Screenshots/shot-$i.png"; done
for i in $(seq 37); do : >"$p/Wallpapers/wall-$i.jpg"; done
pic() { # NAME W H GRADIENT-ARGS...
  local n=$1 w=$2 hh=$3; shift 3
  if command -v magick >/dev/null; then magick -size "${w}x${hh}" "$@" -quality 88 "$p/$n"; else truncate -s 3000000 "$p/$n"; fi
}
pic aurora.jpg 2560 1440 xc:'#0b0b16' \( -size 2560x1440 radial-gradient:'rgba(179,161,245,0.85)-rgba(179,161,245,0)' -geometry -500-300 \) -composite \( -size 2560x1440 radial-gradient:'rgba(94,223,214,0.6)-rgba(94,223,214,0)' -geometry +900+500 \) -composite
pic ember.jpg 2560 1440 gradient:'#1b1530-#3a2340' \( -size 2560x1440 radial-gradient:'rgba(240,138,96,0.9)-rgba(240,138,96,0)' -geometry +0+700 \) -composite
pic field.jpg 1920 1080 gradient:'#5aa9e6-#a9d6f5' \( -size 1920x480 gradient:'#2e6a3d-#1a4227' -geometry +0+600 \) -composite
pic night-drive.jpg 2560 1440 gradient:'#1a2a55-#0b1022' \( -size 600x600 radial-gradient:'rgba(255,225,160,0.95)-rgba(255,225,160,0)' -geometry +1700+150 \) -composite
pic astra-key-art.png 1600 900 gradient:'#3a2340-#f08a60'
printf '# Logo sketch\n\n- a star, four points\n- honey on night blue\n' >"$p/logo-sketch.md"
truncate -s 1400 "$p/logo-sketch.md"
touch -d "today 10:03" "$p/Screenshots"; touch -d "$y-12-09 10:00" "$p/Wallpapers" "$p/aurora.jpg" "$p/ember.jpg"
touch -d "$y-11-03 10:00" "$p/astra-key-art.png"; touch -d "$y-09-14 10:00" "$p/field.jpg"
touch -d "$y-10-30 10:00" "$p/logo-sketch.md"; touch -d "$y-11-22 10:00" "$p/night-drive.jpg"
# Projects
for spec in astra:38 astra-companion:31 astra-hotkey:12 astra-registry:8 AstraAudio:22 AstraPlugins:19 five-nights-with-astra:6 minice:14; do
  d=$h/Projects/${spec%%:*}; mkdir -p "$d"
  n=${spec##*:}; have=$(find "$d" -mindepth 1 -maxdepth 1 ! -name '.*' | wc -l)
  for i in $(seq $((have + 1)) "$n"); do : >"$d/file-$i"; done
done
touch -d "today 13:05" "$h/Projects/astra"; touch -d "$y-12-08 10:00" "$h/Projects/astra-companion"
touch -d "$y-11-21 10:00" "$h/Projects/astra-hotkey"; touch -d "$y-11-30 10:00" "$h/Projects/astra-registry"
touch -d "$y-12-02 10:00" "$h/Projects/AstraAudio"; touch -d "$y-12-06 10:00" "$h/Projects/AstraPlugins"
touch -d "$y-11-15 10:00" "$h/Projects/five-nights-with-astra"; touch -d "today 05:40" "$h/Projects/minice"
# Recent (recently-used.xbel, as GTK writes it): files in four folders, one gone, one private (not shown)
mkdir -p "$h/.local/share"
bm() { # FILE WHEN [private]
  local t; t=$(date -u -d "$2" +%Y-%m-%dT%H:%M:%S.000000Z)
  printf '  <bookmark href="file://%s" added="%s" modified="%s" visited="%s">\n    <info>\n      <metadata owner="http://freedesktop.org">\n        <mime:mime-type type="application/octet-stream"/>%s\n        <bookmark:applications>\n          <bookmark:application name="Brave" exec="&apos;brave %%u&apos;" modified="%s" count="1"/>\n        </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n' \
    "$(python3 -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1]))' "$1")" "$t" "$t" "$t" "${3:+<bookmark:private/>}" "$t"
}
{
  printf '<?xml version="1.0" encoding="UTF-8"?>\n<xbel version="1.0"\n      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"\n      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"\n>\n'
  bm "$h/Pictures/aurora.jpg" "20 minutes ago"
  bm "$h/Downloads/am5-b850m-manual.pdf" "2 hours ago"
  bm "$h/Projects/astra/file-3" "yesterday 18:20"
  bm "$h/Pictures/logo-sketch.md" "$y-12-08 16:00"
  bm "$h/Downloads/gone-long-ago.txt" "$y-12-07 12:00"
  bm "$h/Downloads/Screenshot_20261209_133012.png" "$y-12-06 11:30"
  bm "$h/Pictures/night-drive.jpg" "$y-12-05 10:00" private
  bm "$h/Downloads/Geist-v1.5.zip" "$y-12-02 09:00"
  printf '</xbel>\n'
} >"$h/.local/share/recently-used.xbel"
# launchers for the asking apps' names and tiles in the header (only the session reads them)
apps=$h/.local/share/applications; mkdir -p "$apps"
printf '[Desktop Entry]\nType=Application\nName=Brave\nIcon=brave-browser\nExec=true\n' >"$apps/com.brave.Browser.desktop"
printf '[Desktop Entry]\nType=Application\nName=Telegram\nIcon=org.telegram.desktop\nExec=true\n' >"$apps/org.telegram.desktop.desktop"
printf '[Desktop Entry]\nType=Application\nName=Godot\nIcon=org.godotengine.Godot\nExec=true\n' >"$apps/org.godotengine.Godot.desktop"
echo "$h"
