#!/usr/bin/env bash
# A fake UDisks2 (src/udisks/fake.rs: a locked LUKS stick "FAKE-KEYS-LUKS", passphrase "correct horse battery", and an
# unmounted card "CARD") on a private dbus-daemon, for screenshots in a vplasma session. tools/vfiles.sh hands its
# address to Files; mounts land in ~/buildfs/tmp/files-test-udisks/media. Nothing here reaches the system bus.
#   tools/fake-udisks.sh start|stop
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
dir=$HOME/buildfs/tmp/files-test-udisks
case ${1:-} in
  start)
    mkdir -p "$dir"; rm -f "$dir/address"
    (cd "$here" && MINICE_FAKE_UDISKS_DIR=$dir setsid nohup cargo test -q serve_for_session -- --ignored --exact udisks::fake::tests::serve_for_session >"$dir/log" 2>&1 & echo $! >"$dir/pid")
    for _ in $(seq 600); do [[ -s $dir/address ]] && break; sleep 0.5; done
    [[ -s $dir/address ]] || { echo "fake UDisks2 did not start (see $dir/log)" >&2; exit 1; }
    echo "fake UDisks2 at $(cat "$dir/address")" ;;
  stop)
    [[ -f $dir/pid ]] && kill -- -"$(cat "$dir/pid")" 2>/dev/null || true
    rm -rf "$dir" ;;
  *) sed -n '2,6p' "$0"; exit 2 ;;
esac
