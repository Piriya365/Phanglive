#!/bin/sh
# Typing self-test (macOS): serves comment-box.html on 127.0.0.1 (random port), starts the app
# with a fresh scratch PHANGLIVE_DATA and PHANGLIVE_TYPING_SELFTEST, prints the result lines and
# exits with the app's status. Nothing leaves 127.0.0.1; the app's windows are hidden/incognito.
#
#   cargo build -p phang-desktop && crates/phang-desktop/selftest/run.sh
#   PHANGLIVE_BIN=target/release/phanglive crates/phang-desktop/selftest/run.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=${PHANGLIVE_BIN:-"$here/../../../target/debug/phanglive"}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/phanglive-selftest.XXXXXX")
python3 -u -m http.server 0 --bind 127.0.0.1 --directory "$here" >"$tmp/http.log" 2>&1 &
srv=$!
trap 'kill "$srv" 2>/dev/null || true; rm -rf "$tmp"' EXIT INT TERM
port=
for _ in $(seq 100); do
  port=$(sed -n 's/.* port \([0-9][0-9]*\).*/\1/p' "$tmp/http.log" | head -n 1)
  [ -n "$port" ] && break
  sleep 0.1
done
[ -n "$port" ] || { echo "test page server did not start"; cat "$tmp/http.log"; exit 1; }
status=0
PHANGLIVE_DATA="$tmp/data" PHANGLIVE_TYPING_SELFTEST="http://127.0.0.1:$port/comment-box.html" "$bin" || status=$?
exit "$status"
