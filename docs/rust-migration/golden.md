# Golden test harness (M11): บันทึกพฤติกรรม HTTP ของ engine Go ไว้เทียบกับ Rust

ชุดนี้บันทึกสิ่งที่ engine Go (`backend/`) ตอบทุก route ไว้เป็น golden cases ของ
[rust-anything 5.1.1](https://github.com/erkamyaman/rust-anything/blob/v5.1.1/docs/whole-apps.md#servers)
แล้วใช้ `rust-anything app replay` เปิด build ไหนก็ได้ (Go เดิม, front door, Rust ล้วน) บนข้อมูลชุดเดียวกัน
และเทียบให้ตรงกันทุกไบต์ ทั้ง status, header, body, HTTP ที่ส่งออกนอกเครื่อง และสถานะฐานข้อมูลหลังทุก request

ผลล่าสุด (2026-12-08, Go 1.27.3, macOS arm64): `562/562 cases passed` (replay ซ้ำ 8 รอบ ผ่านทุกรอบ)

## ไฟล์

| ที่อยู่ | คืออะไร |
| --- | --- |
| `fixtures/golden/build_fixture.py` | สร้าง fixture ใหม่ทั้งหมด + render `inputs.jsonl` |
| `fixtures/golden/data/` | ข้อมูลตั้งต้นที่ `--fresh` คัดลอกก่อนเปิด server ทุกครั้ง (~240 KB) |
| `fixtures/golden/ids.json` | id ที่ API แจกตอนสร้าง fixture (A1…, P1…, X1…) |
| `fixtures/golden/inputs.template.jsonl` | ต้นฉบับ request (มี `{{A1}}`, `{{REPEAT:x:n}}`, คอมเมนต์ `//`) — **แก้ที่ไฟล์นี้** |
| `fixtures/golden/inputs.jsonl` | ไฟล์ที่ render แล้ว ป้อนให้ `--inputs` (ห้ามแก้มือ) |
| `fixtures/golden/record.sh` | คำสั่ง record เต็ม (normalizer ทั้งหมด) |
| `rust/app-cases/http/` | golden cases: `<case>.toml` (request/status/header), `.body`, `.effects` (HTTP ขาออก + `sqlite3 .dump`) |
| `rust/app-cases/http/files/` | snapshot ของ `fixtures/golden/data/` ที่ rust-anything เก็บไว้เอง |
| `rust/app-cases/http/1110-diagnostics-zip.toml` | case เขียนมือ (ดู "ช่องโหว่ที่รู้") |
| `rust/app-cases/rust-anything.json` | ค่าที่ record บันทึกไว้ (คำสั่ง, normalizer, effects) — replay อ่านจากไฟล์นี้ |
| `rust/bin/phanglive-backend-go` | binary Go ที่ใช้ record (ไม่ commit — อยู่ใน `.gitignore`) |

## ข้อมูลใน fixture (สร้างผ่าน HTTP API เท่านั้น)

`build_fixture.py` สร้างโฟลเดอร์ชั่วคราว ใส่ไฟล์สื่อที่ ffmpeg สร้างเอง แล้วเปิด binary Go (`-data .`) ให้สร้าง DB
เอง และเติมข้อมูล **ผ่าน API ล้วน** ไม่มีการแก้ DB ตรง ข้อมูลทั้งหมดเป็นของปลอม:

- `vault.key` = สุ่ม 32 ไบต์ใหม่ทุกครั้งที่ build (กุญแจปลอม ไม่ใช่ของผู้ใช้) · cookie ปลอม (`sessionid=fakesess0001`…), stream key ปลอม
- `library/clip-a.mp4`, `clip-b.mp4` (testsrc 2 วิ 320x240 15fps + เสียง sine, 14–30 KB), `assets/overlay.png` 16x16,
  `assets/not-video.mp4` (ไฟล์ข้อความ), `fake-tools/ffmpeg` (ไฟล์ข้อความที่ไม่ใช่โปรแกรม — ใช้ทำให้ ffmpeg เปิดไม่ขึ้นแบบแน่นอน)
- บัญชี A1 (มี cookie, เพลย์ลิสต์ P1, โหมดทดสอบ), A2 (บัญชีตอบกลาง มี cookie), A3 (ไม่มีปลายทาง), A4 (ไว้ลบ)
- วิดีโอ V1, V2 และ V3 (นำเข้าแล้วลบไฟล์ทิ้ง = "ไฟล์หาย"), เพลย์ลิสต์ P1 (มี pin cue) / P2 ว่าง / P3 คลิปหาย / P4 ไว้ลบ
- กฎคำค้น R1, R2 + กฎของเพลย์ลิสต์ PR1, ตะกร้าสินค้า 2 ชิ้น, options ของ A1
- ตอบคอมเมนต์รวม: เปิดใช้, ช่องนอกแอป X1 (ได้ "ห้อง" ในหน่วยความจำโดยไม่ต้องเปิด ffmpeg) และ X2 (ไว้ลบ), สคริปต์ตอบ, ข้อความโปร (ปิดตัวจับเวลา)
- Telegram มีแค่ chat id (ใส่ bot token ต้องคุยกับ api.telegram.org), AI มีแค่ model (ไม่มี key)

ไม่มีอะไรมาจาก `~/Library/Application Support/ผังไลฟ์`

## สร้าง fixture ใหม่ / record ใหม่ / replay

```sh
# 0) build binary Go (ไปที่ rust/bin/ ซึ่ง ignore ไว้แล้ว)
(cd backend && go build -o ../rust/bin/phanglive-backend-go .)

# 1) สร้าง fixture ใหม่ (id ทุกตัวจะเปลี่ยน → inputs.jsonl ถูก render ใหม่ให้เอง) — ต้องมี ffmpeg, ffprobe, sqlite3
python3 -I fixtures/golden/build_fixture.py
#    แก้แค่ request: แก้ inputs.template.jsonl แล้ว
python3 -I fixtures/golden/build_fixture.py --render-only

# 2) record กับ Go เดิม (≈15 วินาที)
fixtures/golden/record.sh

# 3) replay กับ Go เดิม ต้องได้ 100%
rust-anything app replay .

# 4) replay กับ build Rust (อาร์กิวเมนต์ต้องเหมือน Go: รันในโฟลเดอร์ข้อมูล, -data ., port จาก {port})
rust-anything app replay . --build "target/release/phanglive-backend -data . -web golden-no-ui -port {port}"
rust-anything app replay . --build "..." --case 0312-live-start-ffmpeg-fails   # ไล่ทีละ case
```

คำสั่ง record ที่ใช้จริง (อยู่ใน `record.sh`):

```sh
rust-anything app record . --http --sandbox --timeout 300 \
  --inputs fixtures/golden/inputs.jsonl --fresh fixtures/golden/data/ \
  --effects http --db-dump "sqlite3 phanglive.db .dump" \
  --normalize timestamps --normalize uuids \
  --normalize 'stamp=\b20\d{6}-\d{6}\b' --normalize 'unixtime=\b1[7-9]\d{8}\b' \
  --normalize 'day=\b20\d\d-\d\d-\d\d\b' \
  --normalize 'fftool=(?:/opt/homebrew|/usr/local|/usr)/bin/ff(?:mpeg|probe)' \
  -- rust/bin/phanglive-backend-go -data . -web golden-no-ui -port {port}
```

- `--fresh fixtures/golden/data/` (มี `/` ท้าย) = คัดลอก *เนื้อใน* ไปไว้ที่รากของโฟลเดอร์ทำงาน server จึงรันด้วย `-data .`
  และ `--db-dump` รันในโฟลเดอร์เดียวกัน (`sqlite3 phanglive.db .dump`)
- `-web golden-no-ui` = โฟลเดอร์ที่ไม่มีอยู่ (ทำงานเหมือนโฟลเดอร์ว่าง: ทุก path ที่ไม่ใช่ API ได้ 404)
- `--effects http` ตั้ง `HTTP(S)_PROXY` ไปที่ sink ในเครื่อง: ทุกการเรียก https ของ Go ออกมาเป็น `CONNECT host:443`
  ถูกปฏิเสธ (Bad Gateway) และถูกบันทึกเป็น effect — ไม่มีอะไรถึงอินเทอร์เน็ต; `--sandbox` ปิดเน็ตและทำให้ repo อ่านอย่างเดียวอีกชั้น
- **build Rust ต้องเคารพ `HTTPS_PROXY`** (และไม่บายพาส `NO_PROXY` ที่ว่าง) ไม่งั้น effect จะไม่ตรง และ replay ไม่ได้รัน `--sandbox` ให้
  (ค่า `--sandbox` ไม่ถูกบันทึกลง `rust-anything.json`) — build ที่ไม่ใช้ proxy จะออกเน็ตจริงด้วย cookie/คีย์ปลอม

## Normalizer

| ชื่อ | regex | ใช้กับ |
| --- | --- | --- |
| `timestamps` | (built-in) | `createdAt`, `at`, `startedAt` ฯลฯ ใน body และ dump |
| `uuids` | (built-in) | ตามที่ผู้สั่งงานขอ (engine ใช้ id hex 24 ตัว ไม่ใช่ UUID) |
| `stamp` | `\b20\d{6}-\d{6}\b` | ชื่อไฟล์ทดสอบ `20261208-161500-video.flv` ใน log, ชื่อไฟล์ diagnostics |
| `unixtime` | `\b1[7-9]\d{8}\b` | ชื่อไฟล์ overlay `overlays/<id>-<unix>.png` |
| `day` | `\b20\d\d-\d\d-\d\d\b` | `series[].date` ของ `/api/sessions/summary` (ไม่ให้ golden เสียเมื่อข้ามวัน) |
| `fftool` | `(?:/opt/homebrew\|/usr/local\|/usr)/bin/ff(?:mpeg\|probe)` | path ของ ffmpeg/ffprobe ใน `/api/system` (ต่างเครื่อง) |

id สุ่ม (hex 24) **ไม่** normalize: id ของ fixture ต้องตรงตัวอักษร ส่วน id ที่เกิดระหว่าง record ต่างกันทุกรอบ
rust-anything จึงแปลงเป็น `[..]` ให้เองจากการรันสองรอบ (cookie/คีย์ที่เข้ารหัสใหม่ด้วย nonce สุ่มก็เช่นกัน)

## ความครอบคลุม (72 route + UI fallback)

261 case จาก `--inputs` + 300 trap ที่ rust-anything สร้างเอง + 1 case เขียนมือ = 562
"สำเร็จ" = มี case ที่ผ่าน happy path; "เฉพาะ validation" = บันทึกได้แต่ทางผิดพลาด (เหตุผลในคอลัมน์ขวา)

| route | สถานะ | หมายเหตุ |
| --- | --- | --- |
| `GET /api/health`, `GET /api/system`, `PUT /api/settings` | สำเร็จ | settings: JSON เสีย, key ที่ไม่รู้จัก, ตั้ง/ล้าง `ffmpeg_path` |
| `GET/POST /api/accounts`, `GET/PUT/DELETE /api/accounts/{id}` | สำเร็จ | rtmp ผิด, เวลาปิด/เปิดใหม่อัตโนมัติเกินช่วง, 404, JSON เสีย (POST ที่ JSON เสียยังสร้างบัญชี) |
| `GET/PUT /api/accounts/{id}/options` | สำเร็จ | proxy ผิด, ข้อความยาวเกิน 4000/1000, ชนิดผิด, 404 |
| `POST/DELETE /api/accounts/{id}/overlay`, `GET …/overlay/image` | สำเร็จ | นามสกุลผิด, คัดลอกไม่ได้, ไม่มีรูป 404 |
| `POST/DELETE /api/accounts/{id}/cookie` | สำเร็จ | cookie อ่านไม่ได้, ไม่มี sessionid, จาก cURL, `verify:true` (เน็ตถูกปฏิเสธ → 502) |
| `POST /api/accounts/{id}/verify` | เฉพาะ validation | ต้องคุย tiktok.com จริง: บันทึก `CONNECT www.tiktok.com:443` → 502 `NETWORK`, ไม่มี cookie, 404 |
| `POST /api/accounts/{id}/api-call` | เฉพาะ validation | host ไม่ใช่ tiktok.com, ไม่มี cookie, เน็ตถูกปฏิเสธ (effect `CONNECT`), 404 |
| keyword rules ทั้ง 5 route + `POST …/keyword-test` | สำเร็จ | ว่าง, ยาวเกิน 64/500, matchType ผิด, บัญชีไม่มี (FK), echo, กฎปิด |
| `POST /api/accounts/{id}/live` | เฉพาะ validation | ทุกทางปฏิเสธ + การเปิดจริงที่ ffmpeg เปิดไม่ขึ้น (`FFMPEG_START_FAILED`, สร้าง session สถานะ error) |
| `DELETE /api/accounts/{id}/live`, `GET /api/live` | `NOT_LIVE` / รายการว่าง | ไลฟ์จริงข้าม (ดูด้านล่าง) |
| `GET /api/sessions`, `GET /api/sessions/summary` | สำเร็จ | มี session จากเคส ffmpeg เปิดไม่ขึ้น; summary 7/30 วัน |
| `GET /api/sessions/{sid}` | เฉพาะ validation (404) | id ของ session ที่เกิดระหว่าง record สุ่ม อ้างไม่ได้ (ดู "ช่องโหว่ที่รู้") |
| `GET /api/videos`, `POST /api/videos/import`, `DELETE /api/videos/{vid}` | สำเร็จ | นำเข้าแบบผสม: สำเร็จ / ไม่ใช่ .mp4 / อ่านไม่ได้ / ไม่พบ / เป็นโฟลเดอร์ |
| `GET /api/videos/{vid}/thumb`, `…/file` | สำเร็จ (Range ≤ 512 ไบต์ → 206) | ดู bug sendfile ด้านล่าง; ไฟล์หาย → 404 |
| `POST /api/videos/{vid}/prepare` | 202 + 404 | ใช้ ffmpeg ปลอม → สถานะ `error` ทันที; การ encode จริงข้าม (async, เวลาไม่แน่นอน) |
| playlists ทั้ง 8 route + playlist keyword-rules 2 route | สำเร็จ | ชื่อว่าง/ยาวเกิน 200, วิดีโอไม่มี (FK), cue เลยคลิป/ติดลบ/เกิน 24 ชม./สินค้าซ้ำ |
| products 4 route | สำเร็จ | รหัสสั้น, replace ว่าง, บัญชีไม่มี |
| `GET/PUT /api/telegram` | สำเร็จ | token → `CONNECT api.telegram.org:443` → `TELEGRAM_BAD_TOKEN`; events/title/unlink สำเร็จ |
| `POST /api/telegram/discover`, `…/test` | เฉพาะ validation | ต้องมี bot token ที่ใช้ได้ (ต้องคุย Telegram จริง) |
| `GET/PUT /api/ai` | สำเร็จ | URL ไม่ใช่ https |
| `POST /api/ai/try` | เฉพาะ validation | ไม่มีคำถาม, ไม่มี key, key ปลอม → `CONNECT api.openai.com:443` → `AI_FAILED` |
| `GET/PUT /api/reply-hub`, `POST …/test` | สำเร็จ | gap 3–120, โปร 30–3600 วิ (และ max < min), คอมเมนต์แกล้งเป็นผู้ซื้อ (ไทย+อังกฤษ), บรรทัดยาวเกิน 150, สคริปต์เสีย, handle ผิด, ไม่มีบัญชี/ช่อง, ไม่มีอะไรให้โพสต์ |
| `POST /api/reply-hub/channels`, `DELETE …/channels/{cid}` | สำเร็จ | kind ผิด, handle ผิด/ไม่มี, ไม่ยืนยันว่าเป็นเจ้าของ, ซ้ำ, ไม่มีชื่อ, 404 |
| `POST /api/reply-hub/promo/now` | สำเร็จ | hub ปิด, ไม่มีบรรทัด, ไม่มีไลฟ์, ส่งแล้ว, รอคิว |
| `GET /api/live/{sid}/room`, `POST …/reply`, `POST …/pin` | สำเร็จ (ห้องของช่อง X1) | ข้อความว่าง, สินค้า/คำสั่งผิด, 404 |
| keeper ทั้ง 6 route (`state`, `chat`, `outbox`, `result`, `gmv`, `room`) | สำเร็จ | ใช้ห้องของ X1: แชทซ้ำ/ว่าง/ของบัญชีกลาง/echo, คิวของ hub เว้นช่วง, ผลลัพธ์ pin/reply |
| `GET /api/audit` | สำเร็จ | |
| `GET /api/diagnostics.zip` | สถานะ + header เท่านั้น | case เขียนมือ (ดูด้านล่าง) |
| UI fallback `/`, `/assets/…`, route API ที่ไม่มี, method ผิด | 404 | `-web` ว่าง |

ที่ **ข้าม** และเหตุผล:

- **เปิดไลฟ์สำเร็จ / ปิดไลฟ์สำเร็จ / ตัวจับเวลาปิด-เปิดใหม่ / silence stop**: ต้องรัน ffmpeg จริง (แม้โหมด `test` จะเขียนลงไฟล์)
  สถานะ `starting→live`, จำนวนคลิป, pin ที่ยิง และ log ขึ้นกับจังหวะเวลาของ ffmpeg และ `-re` → ไม่ deterministic.
  ส่วนที่ทำได้ถูกบันทึกแทน: ทุกเงื่อนไขปฏิเสธ, การเปิดที่ ffmpeg เปิดไม่ขึ้น (สร้าง session/log/audit จริง), และโค้ดห้องไลฟ์ทั้งหมดผ่านห้องของช่องนอกแอป
- **การคุย TikTok/Telegram/OpenAI สำเร็จ**: ไม่มีเน็ต (sandbox) และห้ามใช้ข้อมูลจริง — บันทึกเฉพาะ effect `CONNECT` ที่ถูกปฏิเสธและข้อความ error
- **prepare (encode จริง)**: ทำงานเบื้องหลัง เสร็จเมื่อไหร่ไม่แน่นอน
- **Host guard (403 `forbidden`)**: rust-anything เขียน header `Host` ทับเป็น `127.0.0.1:<port>` เสมอ ส่ง Host อื่นจาก `--inputs` ไม่ได้

## ช่องโหว่ที่รู้ / ข้อควรระวัง

1. **`GET /api/sessions/{sid}` สำเร็จยังไม่มี case**: session เกิดระหว่าง record (id สุ่ม) จึงอ้างไม่ได้ ถ้าใส่ session ไว้ใน fixture
   ตั้งแต่ตอน build, `/api/sessions/summary` จะเปลี่ยนเมื่อผ่านไป 7/30 วัน (golden เสียเองตามเวลา) ทางแก้ที่ต้องขออนุมัติ:
   สร้าง session ผ่าน API ตอน build แล้วเลื่อน `started_at/ended_at` ย้อนไปเกิน 30 วันด้วย SQL (ผิดกฎ "seed ผ่าน API เท่านั้น")
2. **diagnostics.zip**: เนื้อ zip มีเวลาที่สร้างอยู่ในข้อมูลที่ถูก deflate → เทียบไบต์ไม่ได้ จึงเป็น case เขียนมือ
   (`rust/app-cases/http/1110-diagnostics-zip.toml`) เทียบแค่ status, `content-type`, `content-disposition` ไม่เทียบ body และ dump.
   ควรเขียน unit test แยกที่เปิด zip แล้วเทียบรายการไฟล์/JSON
3. **ข้อความ error ที่มาจาก Go/driver** ถูกบันทึกตามตัว ฝั่ง Rust ต้องสร้างข้อความเดียวกันเป๊ะ เช่น
   `Get "https://www.tiktok.com/...": Bad Gateway`, `Post "https://api.openai.com/v1/chat/completions": Bad Gateway`,
   `fork/exec fake-tools/ffmpeg: permission denied` (อยู่ใน session_logs), ข้อความ FK ของ SQLite ใน `0208`, `0611`, `0643`
   ถ้าตัดสินใจไม่เลียนแบบ ให้บันทึกเป็นการตัดสินใจใน `rust/DECISIONS.md` แล้วแก้ golden ให้ตรงกับข้อตกลงใหม่
4. **ความเสี่ยง flaky (ต่ำ, ไม่เกิดใน 8 รอบ replay ล่าสุด)**: `seconds` ของ session = ended−started ปกติ 0 แต่ถ้าคร่อมรอยต่อวินาทีจะเป็น 1;
   `0313` prepare ด้วย ffmpeg ปลอมเปลี่ยนสถานะใน goroutine (dump แทบทุกครั้งเห็น `error` แล้ว);
   `promoNextIn` ใน `1041` คาด 59 (ต้องอ่านภายใน 1 วินาทีหลัง `1040`); ห้อง X1 ต้องถูก "เห็น" ภายใน 30 วินาทีก่อน `1040` (มี heartbeat `1039` แล้ว)
5. **ลำดับ map ของ Go**: ห้อง (rooms) เก็บใน map → ทุก case จัดให้มีห้องนอกแอปทีละห้องเท่านั้น; `handles` ใน reply hub เป็น object
   ที่ key เป็น id → ไม่ให้มี key id สุ่มปนกับ id คงที่ (case `0946a`) — Rust ต้องเรียง key ของ object แบบ Go (ตามตัวอักษร)
6. **ขนาด**: fixture ~240 KB แต่ `rust/app-cases/` ~9 MB (du 15 MB) เพราะ `.effects` เก็บ `sqlite3 .dump` ทั้งฐานหลังทุก request
   (562 ครั้ง) ข้อความซ้ำกันมาก git บีบอัดได้ดี ถ้าอยากเล็กลงให้ใช้ dump เฉพาะตารางข้อมูลแทน `.dump` ทั้งหมด หรือ `--no-traps`
7. **trap**: rust-anything สร้างเอง 300 จาก 4,695 ตัว (ส่วนเกินถูกตัด) รันหลัง case ของเราทั้งหมด (ชื่อ `trap-…` เรียงท้าย)

## ปัญหาของ rust-anything ที่เจอ (5.1.1, macOS)

1. **อาร์กิวเมนต์ของ server ที่ตรงกับ path ใน repo ถูกแปลงเป็น path เต็มของ repo — แม้เป็น path ของ `--fresh`**:
   `-- rust/bin/phanglive-backend-go -data fixtures/golden/data …` ถูกรันเป็น `-data /Users/…/phanglive/fixtures/golden/data`
   server จึงเปิด DB ใน repo แทนสำเนา (ด้วย `--sandbox` ล้มด้วย `attempt to write a readonly database (8)`; ถ้าไม่มี sandbox
   จะเขียนทับ fixture ใน repo) ทางเลี่ยง: `--fresh fixtures/golden/data/` (มี `/`) + `-data .` (`.` ไม่ถูกแปลง แต่ `./` ถูกแปลง)
   และ `-web` ต้องเป็นชื่อที่ไม่มีใน repo (`web` จะชี้ไปโฟลเดอร์ UI จริง)
2. **`--sandbox` บน macOS ทำให้ sendfile(2) ใช้ไม่ได้**: คำตอบของ `http.ServeFile` ที่ยาวเกิน 512 ไบต์ไม่เคยส่งครบ →
   `error: 1 of 560 cases did not answer (timed out or no response) and were not recorded: 0505-video-thumb`
   (ทดสอบ Range: `bytes=0-511` ผ่าน, `bytes=0-512` ขึ้นไปไม่ตอบ; ไม่มี `--sandbox` ผ่านทั้งไฟล์) — Go เขียน 512 ไบต์แรกเอง
   (sniff content-type) ที่เหลือใช้ sendfile. ทางเลี่ยง: case ไฟล์ใช้ `Range` ≤ 512 ไบต์
3. **`headers.Host` ใน `--inputs` ถูกเขียนทับ** เป็น `127.0.0.1:<port>` → ทดสอบ Host guard ไม่ได้
4. **`body` ใน `--inputs` ต้องเป็น string** (object ถูกปฏิเสธ: `invalid type: map, expected a string`) — `build_fixture.py` แปลงให้
5. ครั้งหนึ่ง record ใช้เวลา 41 วินาทีและ trap หนึ่งตัว (`trap-293-post-api`) "did not answer" รอบถัดมาผ่านปกติ (ยังหาสาเหตุไม่ได้;
   record ใหม่ได้เลย)
6. ไฟล์ `rust-anything.cases.json` ที่เอกสารพูดถึงไม่ถูกสร้างใน `rust/app-cases/` (replay ยังผ่านปกติ)
