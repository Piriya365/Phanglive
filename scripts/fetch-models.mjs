// Puts the two face models (crates/phang-faces) in crates/phang-desktop/models; checked by SHA-256,
// downloaded only when missing. Not in git: 39 MB of binaries. Licenses: models/LICENSES.md.
import { createHash } from 'node:crypto';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = join(dirname(fileURLToPath(import.meta.url)), '../crates/phang-desktop/models');
const from = 'https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models';
const files = [
  ['face_detection_yunet', 'face_detection_yunet_2023mar.onnx', '8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4'],
  ['face_recognition_sface', 'face_recognition_sface_2021dec.onnx', '0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79'],
];
const sum = (b) => createHash('sha256').update(b).digest('hex');

await mkdir(dir, { recursive: true });
for (const [folder, name, want] of files) {
  const path = join(dir, name);
  if (sum(await readFile(path).catch(() => '')) === want) continue;
  let last;
  for (let i = 0; i < 4; i++) {
    try {
      const r = await fetch(`${from}/${folder}/${name}`);
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const b = Buffer.from(await r.arrayBuffer());
      if (sum(b) !== want) throw new Error('checksum does not match');
      await writeFile(`${path}.part`, b);
      await rename(`${path}.part`, path);
      last = null;
      break;
    } catch (e) {
      last = e;
      await new Promise((r) => setTimeout(r, 2000 * (i + 1)));
    }
  }
  if (last) { console.error(`${name}: ${last.message}`); process.exit(1); }
  console.log(`fetched ${name}`);
}
