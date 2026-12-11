// Writes the update feed (latest.json) the app's updater reads.
//
//   node scripts/latest-json.mjs <version> <base-url> <mac.sig> <windows.sig> <notes-file> > latest.json
//
// <base-url> is where the release files are downloaded from (no trailing slash); the files are
// Phanglive-mac.app.tar.gz (universal: Apple silicon and Intel) and Phanglive-windows-setup.exe.
import { readFileSync } from 'node:fs';

const [version, base, macSig, winSig, notesFile] = process.argv.slice(2);
if (!version || !base || !macSig || !winSig) {
  console.error('usage: latest-json.mjs <version> <base-url> <mac.sig> <windows.sig> [notes-file]');
  process.exit(2);
}
const sig = (f) => readFileSync(f, 'utf8').trim();
const mac = { signature: sig(macSig), url: `${base}/Phanglive-mac.app.tar.gz` };
const feed = {
  version: version.replace(/^v/, ''),
  notes: notesFile ? readFileSync(notesFile, 'utf8').trim() : '',
  pub_date: new Date().toISOString(),
  platforms: {
    'darwin-aarch64': mac,
    'darwin-x86_64': mac,
    'windows-x86_64': { signature: sig(winSig), url: `${base}/Phanglive-windows-setup.exe` },
  },
};
process.stdout.write(JSON.stringify(feed, null, 2) + '\n');
