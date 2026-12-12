#!/usr/bin/env bash
# The chooser's Recent place end to end in a vplasma test session, on the chooser fixture's recently-used.xbel:
# Open lists recent files newest first and a double-click on a row opens it (the answer is that file); Save lists the
# folders recent files are in, a double-click goes into one and Save answers a file there; both answers are written
# back to recently-used.xbel (the opened file's bookmark gets a new time, the saved file a new bookmark).
#   tools/chooser-recent-test.sh SESSION       -> shots in $OUT (default ~/buildfs/tmp/files-shots/recent)
# Env: BIN (default the release build), SCALE (1.25).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
session=${1:?session}
T=${CARGO_TARGET_DIR:-$HOME/buildfs/cargo-targets/minice-files}
BIN=${BIN:-$T/release/minice-files}
OUT=${OUT:-$HOME/buildfs/tmp/files-shots/recent}
export TMPDIR=${TMPDIR:-$HOME/buildfs/tmp}
VD=$HOME/dev/minice-desktop/tools
fx=$HOME/buildfs/tmp/files-test-mockup
"$here/chooser-fixture.sh" "$fx" >/dev/null
h=$fx/home; xbel=$h/.local/share/recently-used.xbel
mkdir -p "$OUT"
fail=0
trap '"$here/vrun.sh" "$session" files stop' EXIT
script=$TMPDIR/chooser-recent.script
printf 'wait 400\ncd recent:///\nwait 900\n' >"$script"

geo() { "$VD/vwindows.sh" "$session" | awk '$1 == "org.minice.Files" { print $2, $3, $4, $5; exit }'; }
dbl() { "$VD/vinput.sh" "$session" move "$1" "$2" click left wait 60 click left >/dev/null; }
answer_path() { python3 -c 'import json, sys, urllib.parse; u = json.load(open(sys.argv[1]))["uris"]; print(urllib.parse.unquote(u[0][7:]) if u else "")' "$1"; }
used_at() { python3 - "$xbel" "$1" <<'PY'
import sys, urllib.parse, xml.dom.minidom as m, datetime
want = "file://" + urllib.parse.quote(sys.argv[2])
for b in m.parse(sys.argv[1]).getElementsByTagName("bookmark"):
    if b.getAttribute("href") == want:
        t = datetime.datetime.strptime(b.getAttribute("modified")[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=datetime.timezone.utc)
        print(int(t.timestamp())); break
else:
    print(0)
PY
}
start() { # NAME client-args...
  local name=$1; shift
  rm -f "$OUT/$name.json"
  BIN=/bin/bash "$here/vfiles.sh" "$session" -- "$here/chooser-run.sh" "$BIN" "$OUT/$name.json" "$script" "$@" >/dev/null
  sleep 3
  read -r dx dy dw dh <<<"$(geo)"
  "$VD/vplasma.sh" shot "$session" "$OUT/$name-full.png" >/dev/null
  magick "$OUT/$name-full.png" -crop "$(python3 -c "s=${SCALE:-1.25}; print(f'{round($dw*s)}x{round($dh*s)}+{round($dx*s)}+{round($dy*s)}')")" +repage -resize "${dw}x${dh}!" "$OUT/$name.png"
  rm -f "$OUT/$name-full.png"
}
wait_answer() { for _ in $(seq 50); do [[ -s $1 ]] && return 0; sleep 0.1; done; return 1; }
# the first row of the list: header 52 + toolbar 44 + the list's header 34 + half a row, the name column
row1() { echo $((dx + 360)) $((dy + 52 + 44 + 34 + 20)); }

# Open: the newest recent file is aurora.jpg (20 minutes ago); a double-click opens it
start recent-open OpenFile /org/freedesktop/portal/desktop/request/1_1/ro
now=$(date +%s)
dbl $(row1)
if wait_answer "$OUT/recent-open.json" && [[ $(answer_path "$OUT/recent-open.json") == "$h/Pictures/aurora.jpg" ]]; then
  echo "open: the double-clicked recent row was opened: aurora.jpg"
else
  echo "open: FAIL answer $(cat "$OUT/recent-open.json" 2>/dev/null)" >&2; fail=1
fi
t=$(used_at "$h/Pictures/aurora.jpg")
if (( t >= now - 5 )); then echo "open: recently-used.xbel has aurora.jpg used now"; else echo "open: FAIL aurora.jpg not marked used ($t)" >&2; fail=1; fi
"$here/vrun.sh" "$session" files stop; sleep 0.5

# Save: Recent lists folders; the newest is Pictures (aurora.jpg was used just now); go in, Save there
start recent-save SaveFile /org/freedesktop/portal/desktop/request/1_1/rs name=minice-recent-test.txt
dbl $(row1)
sleep 1
"$VD/vinput.sh" "$session" key 28 >/dev/null
if wait_answer "$OUT/recent-save.json" && [[ $(answer_path "$OUT/recent-save.json") == "$h/Pictures/minice-recent-test.txt" ]]; then
  echo "save: into the recent folder Pictures"
else
  echo "save: FAIL answer $(cat "$OUT/recent-save.json" 2>/dev/null)" >&2; fail=1
fi
t=$(used_at "$h/Pictures/minice-recent-test.txt")
if (( t >= now - 5 )); then echo "save: recently-used.xbel has the saved file"; else echo "save: FAIL the saved file is not in recently-used.xbel" >&2; fail=1; fi
python3 -c "import xml.dom.minidom as m, sys; m.parse(sys.argv[1])" "$xbel" && echo "recently-used.xbel is still well-formed XML" || { echo "FAIL recently-used.xbel is broken" >&2; fail=1; }
echo "shots: $OUT"
exit $fail
