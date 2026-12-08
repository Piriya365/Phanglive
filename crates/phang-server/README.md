# phang-server (M3/M5)

เครื่องยนต์ HTTP ของผังไลฟ์ที่ใช้แทน `bin/phanglive-backend` (Go) แบบสลับแทนกันได้ตรงตัว
port จาก `backend/main.go`, `api.go`, `features.go`, `replyhub.go`, `promo.go` และส่วนจัดการไลฟ์ของ `stream.go`

```
phanglive-backend -data <โฟลเดอร์ข้อมูล> -web <โฟลเดอร์ UI> -port <พอร์ต>
```

- flag เหมือน Go ทุกตัว (`-data`, `-web`, `-port`, `-h`) อ่านด้วย `phang_core::cli` ผิดแล้วออกด้วยรหัส 2 เหมือน `flag.ExitOnError`
- ฟังที่ `127.0.0.1` แล้วพิมพ์ `LISTEN <port>` (flush ทันที) ให้ Electron รอ
- SIGINT/SIGTERM: ปิดไลฟ์ทุกห้อง (`StopAll`, รอ ffmpeg ห้องละ ≤5 วิ) → ให้คำขอที่ค้างอยู่ ≤3 วิ → checkpoint WAL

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
| `live.rs` | ฝั่งจัดการของ `manager` (เริ่ม/หยุด/สถานะ/auto-stop/auto-restart/ล็อกเซสชัน) |
| `rooms.rs` | ห้องไลฟ์: แชท, ตอบคำค้น/สคริป/AI, ปักหมุด, ยอดขาย, endpoint ของหน้าต่างผู้ช่วย (`/api/keeper/*`) และ `/api/live/{sid}/*` |
| `hub.rs` | ตอบคอมเมนต์รวม 6 เส้นทาง + ห้องของช่องนอกแอป + ตัวจับเวลาประกาศโปร 5 วิ |
| `media.rs` | `MediaBackend` trait + ตัวชั่วคราว `GoCompatMedia` |
| `goclient.rs` | HTTP client แบบ Go สำหรับ AI/Telegram (proxy จาก env, CONNECT, ข้อความ error แบบ `*url.Error`) |
| `servefile.rs`, `gojson.rs`, `gopath.rs`, `resp.rs`, `model.rs`, `text.rs`, `zip.rs` | ตัวช่วยเลียนแบบ Go |
| `server.rs` | start-up, accept loop (hyper http1, ReadHeaderTimeout 10 วิ), graceful shutdown |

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

## `MediaBackend` (ทุกเมธอดเป็น blocking เรียกจาก thread blocking)

```rust
trait MediaBackend: Send + Sync {
    fn find_tool(&self, name: &str, override_path: &str) -> String;            // Go findTool
    fn probe(&self, ffprobe: &str, path: &str) -> Result<Probe, String>;      // probeVideo
    fn make_thumb(&self, ffmpeg: &str, src: &str, dst: &str, duration: f64) -> Result<(), String>;
    fn prepare(&self, ffmpeg: &str, src: &str, dst: &str) -> Result<(), String>; // Err = combined output
    fn push_args(&self, list_path: &str, target: &str, encode_mode: &str, to_file: bool,
                 overlay: Option<&OverlayOpt>) -> Vec<String>;                // buildPushArgs
    fn start_push(&self, spec: PushSpec, events: Arc<dyn PushEvents>)
        -> Result<Arc<dyn PushHandle>, String>;                               // spawn + wait/restart/progress/pins/silence
    fn ffmpeg_version(&self, ffmpeg: &str) -> String;                         // diagnostics
}
trait PushHandle: Send + Sync { fn stop(&self, reason: &str); fn status(&self) -> PushStatus; fn exited(&self) -> bool; }
trait PushEvents: Send + Sync {   // server เป็นคนเขียน DB/ห้อง/Telegram/audit
    fn log(&self, sid: &str, level: &str, stage: &str, message: &str);
    fn went_live(&self, sid: &str);
    fn clips_played(&self, sid: &str, n: i64);
    fn pins_fired(&self, sid: &str, n: i64);
    fn pin(&self, sid: &str, account_id: &str, op: &str, product_id: &str);   // pin/unpin เข้าคิวเมื่อเปิด auto-pin
    fn finished(&self, sid: &str, reason: &str, detail: &str);              // → finish(ls, reason, detail)
}
```

`Err` ของ `start_push` ต้องเป็นข้อความแบบ Go (`fork/exec <bin>: <errno>`) เพราะไปอยู่ใน session_logs

ตัวชั่วคราว `GoCompatMedia` ทำ probe, thumbnail และ prepare เหมือน Go ส่วน push ทำแค่ขั้นต่ำ:

- spawn ได้
- ส่ง `q` แล้ว kill หลัง 5 วิ
- รายงาน "live" เมื่อเห็น `out_time_us`
- จบด้วย error เมื่อ ffmpeg หยุดเอง

ยังไม่มี restart/backoff, การไล่คลิป/pin cue (`clipIndex`, `clips_played`, `pins_fired` ไม่ขยับ) และตัวจับเสียงเงียบ — รอ `phang-media` มาเสียบแทน

## ต่างจาก Go (ตั้งใจ/ยังไม่ทำ)

1. **push ชั่วคราว**: ดูหัวข้อด้านบน (Go ลองต่อใหม่สูงสุดตาม `ffmpegMaxRestarts`)
2. **ข้อความ network error ของ cookie/verify/api-call** มาจาก phang-vault (reqwest) เช่น `tunnel error: unsuccessful` แทน `Bad Gateway`
   - ต้องแก้ใน phang-vault: เก็บข้อความสถานะของ CONNECT ไว้ใน `CookieGetError::Network.reason`
   - golden 3 เคสตกเพราะข้อนี้
3. **goclient**: ใช้แค่ HTTP/1.1 (Go อาจใช้ h2)
   - ข้อความ dial/DNS error เขียนให้ใกล้ Go ที่สุด
   - proxy socks จาก env ยังไม่รองรับ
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

ผล replay ล่าสุด: 559/562 ตกแค่ 3 เคสในข้อ 2 (0175, 0176, 0187)
