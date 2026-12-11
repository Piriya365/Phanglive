#!/bin/bash
# Releases the version in Cargo.toml (workspace.package.version):
#   1. builds the Mac app here (universal, signed for the updater with ~/.tauri/phanglive-updater.key,
#      its password from the Keychain item "phanglive-updater-key"),
#   2. creates GitHub release v<version> with the Mac files and publishes it,
#   3. the "Windows build" workflow then adds the Windows installer and latest.json, the update
#      feed every installed app checks (so apps only see the update once both are there).
#
#   npm run release -- notes.md      (notes.md: what changed, shown in the app)
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
notes=${1:-}
fail() { echo "$1" >&2; exit 2; }
[ -n "$notes" ] && [ -f "$notes" ] || fail "ใส่ไฟล์บันทึกการเปลี่ยนแปลง: npm run release -- notes.md"
[ "$(git branch --show-current)" = main ] || fail "ออกรุ่นจาก main เท่านั้น"
git diff --quiet && git diff --cached --quiet || fail "มีไฟล์ที่ยังไม่ commit"
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || fail "main ในเครื่องไม่ตรงกับ GitHub (push หรือ pull ก่อน)"
! gh release view "$tag" >/dev/null 2>&1 || fail "$tag มีอยู่แล้ว: เพิ่ม version ใน Cargo.toml ก่อน"

export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/phanglive-updater.key"
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -a "$USER" -s phanglive-updater-key -w)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD
(cd crates/phang-desktop && npx tauri build --config tauri.bundle.json --target universal-apple-darwin --bundles app,dmg)

B=target/universal-apple-darwin/release/bundle
out=$(mktemp -d)
cp "$B"/dmg/*_"$version"_universal.dmg "$out/Phanglive-mac.dmg"
cp "$B"/macos/*.app.tar.gz "$out/Phanglive-mac.app.tar.gz"
cp "$B"/macos/*.app.tar.gz.sig "$out/Phanglive-mac.app.tar.gz.sig"
gh release create "$tag" --target "$(git rev-parse HEAD)" --title "ผังไลฟ์ $version" \
  --notes-file "$notes" --draft "$out"/*
gh release edit "$tag" --draft=false --latest
echo "ออก $tag แล้ว: GitHub กำลัง build ไฟล์ Windows และ latest.json (ราว 15 นาที)"
