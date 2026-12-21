#!/bin/bash
# Releases the version in Cargo.toml (workspace.package.version):
#   1. builds the Mac app here (universal, signed for the updater with ~/.tauri/phanglive-updater.key,
#      its password from the Keychain item "phanglive-updater-key"),
#   2. pushes tag v<version> and creates the GitHub release as a draft with the Mac files,
#   3. starts the "Windows build" workflow, which adds the Windows installer and latest.json (the
#      update feed every installed app checks) and only then publishes the release. Until then the
#      latest release is still the one before, with its own complete feed: no app ever finds the
#      new release without its feed ("Could not fetch a valid release JSON").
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
[ -z "$(git ls-remote --tags origin "refs/tags/$tag")" ] || fail "tag $tag มีบน GitHub แล้ว: เพิ่ม version ใน Cargo.toml ก่อน"

export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/phanglive-updater.key"
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(security find-generic-password -a "$USER" -s phanglive-updater-key -w)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD
(cd crates/phang-desktop && npx tauri build --config tauri.bundle.json --target universal-apple-darwin --bundles app,dmg)

B=target/universal-apple-darwin/release/bundle
out=$(mktemp -d)
cp "$B"/dmg/*_"$version"_universal.dmg "$out/Phanglive-mac.dmg"
cp "$B"/macos/*.app.tar.gz "$out/Phanglive-mac.app.tar.gz"
cp "$B"/macos/*.app.tar.gz.sig "$out/Phanglive-mac.app.tar.gz.sig"
# The Windows build checks the tag out, and a draft release has no tag of its own.
git tag -f "$tag" HEAD >/dev/null
git push -q origin "refs/tags/$tag"
gh release create "$tag" --verify-tag --title "ผังไลฟ์ $version" \
  --notes-file "$notes" --draft "$out"/*
gh workflow run windows.yml --ref main -f tag="$tag"
echo "ร่าง $tag แล้ว: GitHub กำลัง build ไฟล์ Windows และ latest.json แล้วจะเผยแพร่เองเมื่อครบ (ราว 15–20 นาที)"
echo "ถ้า Windows build ล้ม แก้แล้วรันใหม่: gh workflow run windows.yml --ref main -f tag=$tag"
