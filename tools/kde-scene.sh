#!/bin/bash
# Runs inside tools/kwin-run.sh (as its "binary"): wallpaper, minice-files, then KWin screenshots via spectacle.
#   kde-scene.sh <minice-files> <out dir> <shot name> [app args...]   Env: SHOTS="name:delay_ms ..." (default one shot)
set -u
BIN=$1; OUT=$2; NAME=$3; shift 3
mkdir -p "$OUT"
HERE=$(cd "$(dirname "$0")" && pwd)
QT_QPA_PLATFORM=wayland qml6 "$HERE/kde-wallpaper.qml" >"$OUT/wallpaper.log" 2>&1 &
WP=$!
sleep 1.5
"$BIN" "$@" >"$OUT/$NAME-app.log" 2>&1 &
APP=$!
sleep "${APP_WAIT:-3}"
spectacle -b -n -f -o "$OUT/$NAME.png" >"$OUT/spectacle.log" 2>&1
sleep 0.5
kill $APP $WP 2>/dev/null; wait $APP $WP 2>/dev/null
exit 0
