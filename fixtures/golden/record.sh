#!/bin/sh
# Record the golden HTTP cases (module M11) against the Go engine into rust/app-cases/http/.
# Run from anywhere; extra arguments go to `rust-anything app record` (e.g. --json).
# See docs/rust-migration/golden.md.
set -e
cd "$(dirname "$0")/../.."
[ -x rust/bin/phanglive-backend-go ] || (cd backend && go build -o ../rust/bin/phanglive-backend-go .)
. "$HOME/.cargo/env" 2>/dev/null || true
rust-anything app record . --http --sandbox --timeout 300 \
  --inputs fixtures/golden/inputs.jsonl \
  --fresh fixtures/golden/data/ \
  --effects http --db-dump "sqlite3 phanglive.db .dump" \
  --normalize timestamps --normalize uuids \
  --normalize 'stamp=\b20\d{6}-\d{6}\b' \
  --normalize 'unixtime=\b1[7-9]\d{8}\b' \
  --normalize 'day=\b20\d\d-\d\d-\d\d\b' \
  --normalize 'fftool=(?:/opt/homebrew|/usr/local|/usr)/bin/ff(?:mpeg|probe)' \
  "$@" -- rust/bin/phanglive-backend-go -data . -web golden-no-ui -port '{port}'
