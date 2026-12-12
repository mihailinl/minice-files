#!/usr/bin/env bash
# A long folder to scroll (tools/scroll-bench.sh): 40 folders, 480 documents with names of every length, 160 pictures
# (each its own thumbnail) and 24 app launchers. Writes ONLY under $HOME/buildfs/tmp/files-test-*; needs the pictures
# of tools/preview-fixture.sh (made first when missing).
#   tools/scroll-fixture.sh [DIR]     default $HOME/buildfs/tmp/files-test-mockup/home/Scroll; prints DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
dir=${1:-$HOME/buildfs/tmp/files-test-mockup/home/Scroll}
case $dir in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixtures live under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2 ;; esac
pv=$HOME/buildfs/tmp/files-test-mockup/home/Previews
[[ -f $pv/dusk.png ]] || "$here/preview-fixture.sh" "$pv" >/dev/null
rm -rf "$dir"; mkdir -p "$dir"
cd "$dir"
words=(alpha budget notes draft final report invoice summary meeting photo backup archive project review plan
  sketch todo readme config release changelog roadmap minutes letter contract)
for i in $(seq 1 40); do mkdir "Folder ${words[i % ${#words[@]}]} $i"; done
exts=(txt md pdf rs toml json csv log zip tar.gz odt)
for i in $(seq 1 480); do
  n=$(( (i * 7) % 5 + 1 )); name=""
  for j in $(seq 1 $n); do name+="${words[(i * j + j) % ${#words[@]}]}-"; done
  printf 'line %d\n' "$i" >"${name}${i}.${exts[i % ${#exts[@]}]}"
done
pics=(dusk.png portrait.jpg meadow.webp moon.gif)
for i in $(seq 1 160); do p=${pics[i % 4]}; cp "$pv/$p" "pic-$i.${p##*.}"; done
for i in $(seq 1 24); do
  printf '[Desktop Entry]\nType=Application\nName=App %d\nExec=true\nIcon=utilities-terminal\n' "$i" >"app-$i.desktop"
done
echo "$dir"
