#!/usr/bin/env bash
# A folder with one file of every kind Files previews: pictures (png, jpg, webp, gif, avif), a video, a PDF, an
# audio file with cover art, app launchers (.desktop) and a folder of pictures. Generated with ImageMagick and ffmpeg.
# Writes ONLY under $HOME/buildfs/tmp/files-test-*.
#   tools/preview-fixture.sh [DIR]     default $HOME/buildfs/tmp/files-test-mockup/home/Previews; prints DIR
set -euo pipefail
dir=${1:-$HOME/buildfs/tmp/files-test-mockup/home/Previews}
case $dir in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixtures live under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2 ;; esac
rm -rf "$dir"; mkdir -p "$dir/Holiday"
cd "$dir"
m() { magick "$@" 2>/dev/null; }
m -size 1600x1000 gradient:'#1d2b64-#f8cdda' -swirl 140 dusk.png
m -size 1200x1600 plasma:'#ff8a00-#2a1052' -blur 0x2 portrait.jpg
m -size 1400x900 radial-gradient:'#9be15d-#00796b' -wave 40x300 meadow.webp
m -size 400x400 xc:'#202840' -fill '#ffd166' -draw 'circle 200,200 200,40' -fill '#202840' -draw 'circle 260,160 260,40' moon.gif
m -size 1000x1000 gradient:'#43cea2-#185a9d' -implode -1.5 tide.png
ffmpeg -loglevel error -y -i tide.png -frames:v 1 -c:v libaom-av1 -still-picture 1 tide.avif 2>/dev/null || true
rm -f tide.png
ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=1280x720:rate=25 -t 3 -pix_fmt yuv420p clip.mp4
m -size 1240x1754 xc:white -fill '#1d2b64' -draw 'rectangle 0,0 1240,260' -fill white -pointsize 90 -annotate +80+170 'Quarterly report' \
  -fill '#333' -pointsize 34 -annotate +80+380 'Revenue grew in every region.' -fill '#43cea2' -draw 'rectangle 80,520 380,1100' \
  -fill '#185a9d' -draw 'rectangle 460,700 760,1100' -fill '#f8cdda' -draw 'rectangle 840,860 1140,1100' report.pdf
m -size 600x600 gradient:'#ff512f-#dd2476' -fill white -pointsize 120 -gravity center -annotate +0+0 '♪' cover.png
ffmpeg -loglevel error -y -f lavfi -i sine=frequency=440:duration=2 -i cover.png -map 0:a -map 1:v -c:v mjpeg -disposition:v attached_pic -id3v2_version 3 song.mp3
rm -f cover.png
for app in org.kde.konsole org.kde.dolphin blender; do
  src=/usr/share/applications/$app.desktop
  [[ -f $src ]] && cp "$src" "$dir/"
done
printf '[Desktop Entry]\nType=Application\nName=No icon\nExec=true\nIcon=does-not-exist-anywhere\n' > broken.desktop
for i in 1 2 3 4; do m -size 800x600 plasma:'#1d2b64-#f8cdda' "Holiday/photo-$i.jpg"; done
printf 'notes\n' > notes.txt
echo "$dir"
