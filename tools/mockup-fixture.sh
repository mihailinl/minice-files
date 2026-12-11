#!/usr/bin/env bash
# The handoff mockup's folders as a real tree, for screenshots that compare with the design:
#   ~/Projects/astra (12 folders, 5 files), ~/Downloads (9 files of the mockup's sizes, two real pictures).
#   ROOT/copy-src: three sparse .tar files (3.4 GB) for the copy toast.
# Writes ONLY under $HOME/buildfs/tmp/files-test-* (sizes come from sparse files: no disk space is used).
#   tools/mockup-fixture.sh [ROOT]      default $HOME/buildfs/tmp/files-test-mockup; prints ROOT/home
set -euo pipefail
root=${1:-$HOME/buildfs/tmp/files-test-mockup}
case $root in "$HOME"/buildfs/tmp/files-test-*) ;; *) echo "fixtures live under \$HOME/buildfs/tmp/files-test-*" >&2; exit 2 ;; esac
rm -rf "$root"
h=$root/home
mkdir -p "$h"/{Desktop,Documents,Downloads,Pictures,Music,Videos,Projects/astra}
a=$h/Projects/astra
for d in astra-core astra-daemon astra-island astra-proto astra-ui astra-whisper docs packaging patches runtimes scripts tools; do
  mkdir -p "$a/$d"; touch "$a/$d/.keep"
done
cat >"$a/Cargo.toml" <<'EOF'
[workspace]
resolver = "2"
members = [
    "astra-proto",
    "astra-core",
    "astra-repo",
    "astra-plugin-manifest",
    "astra-daemon",
    "astra-ui",
    "astra-island",
    "astra-whisper",
]
EOF
# pad to the mockup's 6.8 KB with text (a preview shows the first lines)
while [[ $(stat -c %s "$a/Cargo.toml") -lt 6750 ]]; do echo "# workspace notes: keep crates small and focused" >>"$a/Cargo.toml"; done
truncate -s 152000 "$a/Cargo.lock"
printf '# CLAUDE.md\n' >"$a/CLAUDE.md"
printf 'msrv = "1.85"\n' >"$a/clippy.toml"
printf '# Astra\n' >"$a/README.md"
mkdir -p "$a/.git"; echo 'ref: refs/heads/main' >"$a/.git/HEAD"
d=$h/Downloads
truncate -s 12700000 "$d/am5-b850m-manual.pdf"
truncate -s 18400000 "$d/astra_v3.vrm"
truncate -s 3100000000 "$d/cachyos-desktop-linux-251208.iso"
truncate -s 2400000 "$d/Geist-v1.5.zip"
truncate -s 28100000 "$d/kdeconnect-26.12.apk"
truncate -s 9800000 "$d/onnxruntime-linux-x64-1.23.2.tgz"
truncate -s 41200000 "$d/sherpa-onnx-v1.12.20.tar.bz2"
if command -v magick >/dev/null; then
  magick -size 2560x1440 xc:'#0b0b16' \
    \( -size 2560x1440 radial-gradient:'rgba(179,161,245,0.85)-rgba(179,161,245,0)' -geometry -500-300 \) -composite \
    \( -size 2560x1440 radial-gradient:'rgba(94,223,214,0.6)-rgba(94,223,214,0)' -geometry +900+500 \) -composite \
    -quality 88 "$d/wallpaper-aurora-2560x1440.jpg"
  magick -size 1280x800 gradient:'#2b2450-#12101f' \( -size 1280x800 radial-gradient:'rgba(179,161,245,0.7)-rgba(179,161,245,0)' \) -composite "$d/Screenshot_20261209_133012.png"
else
  truncate -s 3600000 "$d/wallpaper-aurora-2560x1440.jpg"; truncate -s 1900000 "$d/Screenshot_20261209_133012.png"
fi
# the mockup's dates: Nov 29 .. Dec 9, the wallpaper today
y=$(date +%Y)
touch -d "$y-11-29 10:00" "$d/am5-b850m-manual.pdf"; touch -d "$y-12-03 10:00" "$d/astra_v3.vrm"
touch -d "$y-12-08 10:00" "$d/cachyos-desktop-linux-251208.iso"; touch -d "$y-12-05 10:00" "$d/Geist-v1.5.zip"
touch -d "$y-12-02 10:00" "$d/kdeconnect-26.12.apk"; touch -d "$y-12-09 10:00" "$d/onnxruntime-linux-x64-1.23.2.tgz"
touch -d "$y-12-09 13:30" "$d/Screenshot_20261209_133012.png"; touch -d "$y-12-07 10:00" "$d/sherpa-onnx-v1.12.20.tar.bz2"
touch -d "today 12:40" "$d/wallpaper-aurora-2560x1440.jpg"
touch -d "$y-12-10 10:00" "$a/Cargo.toml"
# the copy toast's job (3.4 GB, sparse): copy-src/*.tar into ~/Storage
mkdir -p "$root/copy-src" "$h/Storage"
truncate -s 2100000000 "$root/copy-src/astra-backup.tar"; truncate -s 900000000 "$root/copy-src/models.tar"
truncate -s 400000000 "$root/copy-src/voices.tar"
echo "$h"
