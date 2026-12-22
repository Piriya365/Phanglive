#!/bin/sh
# Updates the computers with the same sync code as this Mac (see crates/phang-desktop/src/team.rs):
#   sh scripts/team-update.sh                  who is there, with which version
#   sh scripts/team-update.sh update           ask every other computer to install the newest release
#   sh scripts/team-update.sh update 1a2b3c4d  only that one
#   sh scripts/team-update.sh cancel
set -eu
app=${PHANGLIVE_APP:-/Applications/ผังไลฟ์.app}
version=$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$app/Contents/Info.plist" 2>/dev/null) || {
  echo "ไม่พบแอปที่ $app" >&2; exit 2; }
# An older app doesn't know the command: it would open a second copy of itself.
if [ "$(printf '%s\n' 0.12.0 "$version" | sort -t. -k1,1n -k2,2n -k3,3n | head -1)" != 0.12.0 ]; then
  echo "แอปในเครื่องนี้เป็นรุ่น $version ต้องอัปเดตเป็น 0.12.0 ขึ้นไปก่อน" >&2; exit 2
fi
exec "$app/Contents/MacOS/phanglive" --team "$@"
