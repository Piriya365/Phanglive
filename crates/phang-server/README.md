# phang-server (M3/M5)

เครื่องยนต์ HTTP ของผังไลฟ์ที่ใช้แทน `bin/phanglive-backend` (Go) แบบสลับแทนกันได้ตรงตัว
port จาก `backend/main.go`, `api.go`, `features.go`, `replyhub.go`, `promo.go` และส่วนจัดการไลฟ์ของ `stream.go`

```
phanglive-backend -data <โฟลเดอร์ข้อมูล> -web <โฟลเดอร์ UI> -port <พอร์ต>
```

- flag เหมือน Go ทุกตัว (`-data`, `-web`, `-port`, `-h`) อ่านด้วย `phang_core::cli` ผิดแล้วออกด้วยรหัส 2 เหมือน `flag.ExitOnError`
- ฟังที่ `127.0.0.1` แล้วพิมพ์ `LISTEN <port>` (flush ทันที) ให้ Electron รอ
- ตอนเปิด: `recover_interrupted_prepares` (แถวที่ค้าง `preparing` จากรอบที่แอปตาย → `error`)
- ใช้ในแอปอื่นได้ (phang-desktop): `server::start(Config{port: 0, ..})` → `Engine { app, port }` เปิดเหมือน binary ทุกอย่างยกเว้นไม่พิมพ์ `LISTEN` และไม่ดัก signal · `Engine::call(method, path, body)` ส่งคำขอผ่านทางเดียวกับ HTTP (Host guard → mux → handler) โดยไม่ผ่าน socket · `Engine::shutdown()` = ขั้นตอนเดียวกับ SIGTERM ด้านล่าง
- SIGINT/SIGTERM: `media.stop_all().await` (ปิดไลฟ์ทุกห้องและรอจน ffmpeg ทุกตัวตาย แถว session ปิดครบ) → ให้คำขอที่ค้างอยู่ ≤3 วิ → checkpoint WAL

## สิ่งที่ตรงกับ Go

- **Host guard**: รับเฉพาะ `127.0.0.1` / `localhost` นอกนั้น `403 forbidden`
- **ตัวจับเส้นทาง** (`router.rs`): กติกา `ServeMux` ของ Go 1.22 ทั้งหมด ได้แก่
  - path segment ถอดรหัสทีละท่อน และ segment ตรงตัวชนะ `{wildcard}`
  - path ไม่สะอาดได้ `301`
  - ได้ `405` พร้อม `Allow` เฉพาะเมื่อไม่มี catch-all (ถ้ามี `-web` ทุกอย่างที่ไม่ตรงจะได้ `404`)
  - `%` ผิดรูปได้ `400`
  - `OPTIONS *`
- **JSON** (`gojson.rs`): ตรงกับ `encoding/json`
  - escape แบบ HTML (`<` `>` `&` → `<`…) และ U+2028/2029
  - ตัวเลขทศนิยมพิมพ์แบบ Go
  - ลำดับ field ตาม struct และ key ของ map เรียงตามตัวอักษร
  - `null` ต่างจาก `[]`
  - มีขึ้นบรรทัดท้าย
- **อ่าน body** แบบ `readBody`:
  - อ่านแค่ค่าแรกภายใน 1 MiB ข้อมูลที่ตามหลัง object ไม่ถูกสนใจ
  - key ไม่สนตัวพิมพ์เล็กใหญ่ และ key ซ้ำตัวหลังชนะ
  - ชนิดผิดถือเป็น error แต่ยังถอด field อื่นต่อ
  - ใช้กับ handler ที่ Go ทิ้ง error เช่น `hCreateAccount`, `hTestRules`, `hCreatePlaylist`, `hKeeperRoom`
- **ข้อผิดพลาด SQLite** เป็นข้อความแบบ modernc เช่น `constraint failed: FOREIGN KEY constraint failed (787)`
- **exec error** เป็นข้อความแบบ Go เช่น `fork/exec fake-tools/ffmpeg: permission denied`
- **ส่งไฟล์** (`servefile.rs`) พอร์ตจาก `http.ServeFile` / `FileServer`:
  - `Last-Modified`, เงื่อนไข `If-*`, `Range`/`206`/`416`, multipart byteranges
  - ชนิดไฟล์จากนามสกุล (ตารางของ Go + `mime.types` ของระบบ)
  - หน้า listing โฟลเดอร์ และ redirect `…/index.html` → `./`
  - ใช้กับ thumb / ไฟล์วิดีโอ / รูป overlay / UI
- **UI**: ไฟล์ที่ไม่มีจริงตกไปที่ `index.html` ยกเว้นใต้ `/assets/` ซึ่งได้ `404`

## โครงสร้าง

| ไฟล์ | หน้าที่ |
|---|---|
| `app.rs` | `App` (state ทั้งหมด) + ทางเดินคำขอ: guard → mux → handler |
| `router.rs` | ตารางเส้นทาง API 72 ตัว (ลำดับเดียวกับ Go) + UI catch-all เมื่อมี `-web` + กติกา ServeMux |
| `api/accounts.rs` | system, settings, accounts, cookie, verify, api-call |
| `api/library.rs` | videos, playlists, pin cues, เตรียมคลิป |
| `api/misc.rs` | keyword rules, sessions, products, playlist rules, audit, diagnostics.zip |
| `api/options.rs` | options ต่อบัญชี, overlay |
| `api/net.rs` | Telegram, AI |
| `live.rs` | route ไลฟ์ (`POST/DELETE /api/accounts/{id}/live`, `/api/live`, สถานะในหน้าบัญชี) แปลงคำตอบของ `phang_media::Media` เป็น JSON แบบ Go |
| `rooms.rs` | ห้องไลฟ์: แชท, ตอบคำค้น/สคริป/AI, ปักหมุด, ยอดขาย, endpoint ของหน้าต่างผู้ช่วย (`/api/keeper/*`) และ `/api/live/{sid}/*` |
| `hub.rs` | ตอบคอมเมนต์รวม 6 เส้นทาง + ห้องของช่องนอกแอป + ตัวจับเวลาประกาศโปร 5 วิ |
| `media.rs` | `ServerHooks` (`LiveHooks` ของ phang-media: ห้อง, Telegram, บัญชีกลาง, คิวปักหมุด) + ตัวช่วย (`ffmpeg -version`, `OverlayOpt`) |
| `goclient.rs` | AI/Telegram บน `phang_vault::gohttp` (proxy จาก env หรือ URL ตายตัว: http/https/socks5, CONNECT, ข้อความ error แบบ `*url.Error`) |
| `servefile.rs`, `gojson.rs`, `gopath.rs`, `resp.rs`, `model.rs`, `text.rs`, `zip.rs` | ตัวช่วยเลียนแบบ Go |
| `server.rs` | start-up, accept loop (hyper http1, ReadHeaderTimeout 10 วิ), graceful shutdown, `start`/`Engine` สำหรับรันในแอป |

### state และการใช้ DB แบบ sync

- `Db` ของ phang-core เป็น `rusqlite::Connection` เดียวใต้ mutex (เท่ากับ Go `SetMaxOpenConns(1)`)
- handler ที่แตะแค่ DB/ไฟล์ทำงานทั้งก้อนบน `spawn_blocking`
- handler ที่ออกเน็ต (verify, set cookie, api-call, Telegram ×3, ai/try) เป็น async และกระโดดไป blocking ทีละขั้นด้วย `App::run`
- ไม่ถือ `conn()` ข้ามการเรียกที่ล็อกซ้ำ
- ห้องไลฟ์อยู่ใน `App.rooms` (map ใต้ mutex) แต่ละห้องมี `Mutex<RoomInner>`
  - `RoomInner` ห่อ `phang_replyhub::RoomState` (outbox, sent texts, hub/keeper seen, promo)
  - มี `CancellationToken` แทน `stop chan`
- ตัวสุ่มใช้ `fastrand::Rng` ใต้ mutex และ pacer ของบัญชีกลางคือ `phang_replyhub::HubPacer`

### ตัวจับเวลา (tokio)

- **ประกาศโปร**: `interval` 5 วิ (ติ๊กแรกที่ 5 วิ เหมือน `time.NewTicker`) → `phang_replyhub::promo_tick` กับห้องที่บัญชีกลางดูแล แล้วเติมบรรทัดแชท "ร้าน" ให้ห้องที่โพสต์
- **ตอบคำค้น/สคริป**: หน่วงสุ่ม 0–7 วิ ถ้าไลฟ์จบก่อน (token ถูกยกเลิก) จะไม่ตอบ
- **`roomLoop`**: หา room id ทันทีแล้วทุก 15 วิ และรอบ AI ทุก 15 วิ เว้นระหว่างคำตอบ 5–8 วิ
- **auto-stop / auto-restart**: task ที่ยกเลิกได้ (`AbortHandle`)

## ffmpeg และไลฟ์ = `phang-media`

`App.media` คือ `phang_media::Media` ตัวเดียว (สร้างใน `App::new` พร้อม `ServerHooks` ที่ถือ `Weak<App>`) ทำทุกอย่างที่เกี่ยวกับ ffmpeg:
probe/thumbnail ตอนนำเข้า, เตรียมคลิป, เริ่ม/หยุด/สถานะไลฟ์, ต่อใหม่เมื่อหลุด (ไม่เล่นคลิปซ้ำ), ไล่คลิป/pin cue, ปิดเมื่อเสียงเงียบ, auto-stop/auto-restart

- **เจ้าของแถว `sessions` มีที่เดียว** คือ phang-media (SQL เดียวกับ Go) server ไม่เขียน state/clips_played/pins_fired เอง
  ส่วนที่ server ยังเขียน: `close_room` (ยอดแชท/คำตอบ/ผู้ชม/GMV เหมือน Go `closeRoom`, เรียกผ่าน hook) และ `close_stale_sessions` ตอนเปิด
- `session_logs` จาก feature ห้องไลฟ์ (`App::logf`) ใช้ `phang_media::store::session_log`
- handler ที่เป็น sync (นำเข้าวิดีโอ) เรียก async ของ Media ด้วย `rt.block_on` บน thread blocking; `POST …/live` และ `POST …/prepare` เป็น async
- hook ทุกตัวถูกเรียกบน thread blocking

## ต่างจาก Go (ตั้งใจ/ยังไม่ทำ)

1. **ไลฟ์**: พฤติกรรมที่ต่างจาก Go โดยตั้งใจของ phang-media (ต่อใหม่ไม่เล่นคลิปซ้ำ, ไม่มี ffmpeg กำพร้า, ปิดบังรหัสสตรีม, ปิดแอประหว่างเตรียมคลิป → `error`, `list()` เรียงตามเวลาเริ่ม ฯลฯ) ดู `crates/phang-media/README.md`
2. **HTTP ขาออก** (cookie/verify/api-call และ AI/Telegram) ใช้ `phang_vault::gohttp`: HTTP/1.1 เท่านั้น (Go อาจใช้ h2), เปิด connection ใหม่ทุกคำขอ (Go มี keep-alive pool)
   - ข้อความ error ของ CONNECT (`Bad Gateway`), dial, DNS, `proxyconnect`, SOCKS5 เหมือน Go · ข้อความ TLS ยังเป็นของ rustls
4. **`DetectContentType`** มีเฉพาะลายเซ็นที่ใช้บ่อย (html/xml/pdf/รูป/zip/gzip/mp4/webm + text-vs-binary)
5. **ลำดับห้องไลฟ์**: Go วน map แบบสุ่ม แต่ที่นี่ promo tick และ promo now เรียงตาม session id ทำให้ผลคงที่
6. **ไลฟ์ที่ ffmpeg หยุดทันทีหลัง spawn** ไม่ค้างอยู่ใน map ไลฟ์ (Go ใส่ map หลัง spawn จึงอาจค้าง)
7. **ตอนปิดโปรแกรม** ทำ `wal_checkpoint(TRUNCATE)` เพิ่ม
8. **multipart byteranges** ประกอบในหน่วยความจำ (ช่วงเดียวยัง stream ตามปกติ)
9. **`strings.EqualFold`** ของ handle ใช้ lowercase แทน (handle เป็น ASCII อยู่แล้ว)

## ทดสอบ

```
cargo test -p phang-server        # unit + tests/server.rs (เซิร์ฟเวอร์จริงบน 127.0.0.1, data ใน temp dir)
rust-anything app replay . --build "target/debug/phanglive-backend -data . -web golden-no-ui -port {port}"
```

```
cargo test -p phang-server --test live_ffmpeg -- --nocapture   # ffmpeg จริง (ข้ามพร้อมเหตุผลถ้าไม่มี)
```

`tests/live_ffmpeg.rs` เปิด binary จริงบน temp dir: สร้างบัญชีโหมดทดสอบ → นำเข้า 3 คลิป testsrc → เพลย์ลิสต์ → เริ่มไลฟ์ → รอ `live` และคลิปเลื่อน → `kill -9` ffmpeg กลางคลิป 2 → ต่อใหม่แล้วเล่นต่อ 3 → 1 (ไม่เล่นคลิป 2 ซ้ำ) → หยุด → เริ่มใหม่ → SIGTERM → ไม่มี process ค้าง (`pgrep -f <temp>`) และแถว session ปิดครบ (`manual`, `shutdown`)

ผล replay ล่าสุด (2026-12-09, debug build): 562/562
