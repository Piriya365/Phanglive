# phang-media (M4)

port ของ `backend/media.go` + `backend/stream.go` (และ `hPrepareVideo`/`overlayFilter` ใน `features.go`) เป็น Rust:
หา ffmpeg/ffprobe, อ่านข้อมูลคลิป, ทำรูปตัวอย่าง, เตรียมคลิป (re-encode) และตัวคุมไลฟ์ (ffmpeg push, เล่นตามเพลย์ลิสต์,
ปักหมุดตามเวลา, ต่อใหม่เมื่อหลุด, ปิด/เปิดใหม่อัตโนมัติ, ปิดเมื่อเสียงเงียบ, โลโก้ทับภาพ, แถว `sessions`/`session_logs`)

SQL ทุกคำสั่งคัดลอกจาก Go ตรงตัว จึงเขียนแถว session เหมือนกัน (เทสต์ `go_crosscheck` เทียบแถวและ log กับ Go จริง)
ไม่แตะ schema

## สิ่งที่ server ต้องเรียก

```rust
use phang_media::{Media, LiveHooks, Tunables};

// ตอนเปิด (หลัง Db::open + close_stale_sessions + Vault::load_or_create)
let media = Media::new(db.clone(), vault.clone(), &data_dir, Arc::new(MyHooks{..}), Tunables::default());
media.recover_interrupted_prepares().await;        // แถวที่ค้าง 'preparing' จากรอบที่แอปตาย → 'error'
let mut events = media.subscribe();                // broadcast LiveEvent (ส่งต่อให้หน้าจอ / SSE)

// handler
POST   /api/accounts/{id}/live   → media.start(id, true).await
         Ok(Started{session_id, warnings})  → 201 {"sessionId","warnings"} (warnings = None → null เหมือน Go)
         Err(e) → e.status (400/500), {"error":{"code":e.code,"message":e.message}}
DELETE /api/accounts/{id}/live   → media.stop(id)  Err(NotLive) → 409 NOT_LIVE "บัญชีนี้ไม่ได้ไลฟ์อยู่", Ok → 204
GET    /api/live                 → {"items": media.list()}
GET    /api/accounts/{id} (live/nextRestart) → media.status(id) → (Option<LiveStatus>, next_restart)
GET    /api/system liveCount     → media.active_count();  ffmpeg/ffprobe → media.ffmpeg().await / ffprobe().await (tools::display)
POST   /api/videos/import        → normalize_video_filename, media.probe_video(p).await, media.make_thumb(src,dst,dur).await
POST   /api/videos/{vid}/prepare → media.prepare_video(vid).await  Ok("preparing") → 202 {"state":"preparing"}; Err(ApiError) → status/code/message
DELETE /api/videos/{vid}         → media.video_airing(vid) → 409 VIDEO_AIRING
DELETE /api/playlists/{pid}      → media.playlist_airing(pid) → 409 PLAYLIST_IN_USE
replyhub isLive                  → media.is_live(id);  features ที่เขียน log ของไลฟ์ (m.logf) → media.log(sid, level, stage, msg).await

// ตอนปิดแอป (แทน s.mgr.StopAll()) — ต้อง await ให้จบก่อนออกจาก process
media.stop_all().await;
```

`LiveHooks` (ทุก method มี default ว่าง และถูกเรียกบน blocking thread จึงใช้ DB ได้ตรงๆ):

| hook | Go | เรียกเมื่อ |
|---|---|---|
| `hub_account_name(account_id) -> Option<String>` | `hubFor` (คืนชื่อบัญชีกลางเมื่อ viaHub) | ตอน start เพื่อสร้างคำเตือน |
| `open_room(sid, &Account)` | `openRoom` | หลัง ffmpeg เริ่ม |
| `close_room(sid)` | `closeRoom` | ตอนไลฟ์จบ (ลำดับเดียวกับ Go `finish`) |
| `notify(event, account_name, text)` | `notify` (Telegram) | started / stopped / auto_stopped / silence_stopped / errored / restart_failed |
| `enqueue_pin(sid, op, product_id)` | `enqueuePin` | cue มี product id และเปิด auto-pin (อ่าน option จาก DB ตอนนั้นเหมือน Go) |

`LiveEvent` (JSON มี `type`): `started`, `live`, `clipChanged`, `pin`, `unpin`, `restarting`, `recovered`, `ended`,
`autoRestartScheduled`, `autoRestartFailed`, `prepareFinished`

## Go → Rust

| Go | Rust | หมายเหตุ |
|---|---|---|
| `findTool`, `ffmpegCandidates` | `tools::find_tool`, `tools::candidate_dirs` | override → `PATH` (+ `/opt/homebrew/bin`, `/usr/local/bin` แบบที่ Electron เติมให้แอปที่เปิดจาก Finder) → candidates · บน Windows หา `ffmpeg.exe` และโฟลเดอร์ติดตั้งทั่วไป |
| `(*server).ffmpeg` / `ffprobe` | `tools::ffmpeg_path(&Db)` / `ffprobe_path`, `Media::ffmpeg()` / `ffprobe()` | setting `ffmpeg_path`; ffprobe อยู่ข้าง override |
| `probe`, `probeVideo` | `Probe`, `Media::probe_video`, `probe_with`, `probe::parse_probe` | args เดิม timeout 30 วิ |
| `makeThumb` | `Media::make_thumb`, `args::thumb_args` | `-ss 0.5` (คลิปสั้นกว่า 1 วิ → `0.0`) `scale=540:-2 -q:v 3` |
| `normalizeVideoFilename`, `safeName` | `filename::normalize_video_filename`, `safe_name` | |
| `hPrepareVideo` (+ `prepareMu`) | `Media::prepare_video` | คิวทีละงาน · ไฟล์ `library/<vid>-prepared-<unix>.mp4` · ข้อความ error เดิม |
| `overlayOpt`, `overlayFilter` | `args::Overlay`, `args::overlay_filter` | |
| `buildPushArgs` | `args::build_push_args` | |
| `startSilenceWatch` args | `args::silence_args` | |
| `restartDelay` + ค่าคงที่ใน stream.go | `consts::restart_delay`, `consts::*`, `Tunables` (default = ค่า Go) | |
| `readProgress` | `progress::parse_progress_line` | |
| `onProgress` | `progress::Tracker::on_progress` → `Action` (pure) แล้ว `apply` เขียน DB/log/pin ตามลำดับ Go | |
| `manager.Start` | `Media::start` | ข้อความ/รหัส error และคำเตือนเหมือน Go ทุกตัวอักษร |
| `Stop` / `StopAll` / `Status` / `hLiveAll` / `activeCount` / `isLive` | `stop` / `stop_all` / `status` / `list` / `active_count` / `is_live` | + `stop_and_wait`, `session_id`, `ffmpeg_pid` |
| `spawn`, `wait`, `stopSession`, `finish`, `cancelAutoRestart` | `live.rs` (task ต่อไลฟ์) | |
| `videoAiring`, `playlistAiring`, `duplicateClip` | `video_airing`, `playlist_airing`, ใน `start` | |
| `m.logf` | `Media::log`, `store::session_log` | |
| `loadAccount`, `loadClips`, `loadCues`, `clipFormatWarning`, `options` | `store::*` | |
| `thaiDuration`, `truncate` | `text::thai_duration`, `phang_core::text::truncate_runes` | |
| `exec.ExitError.Error()` | `proc::exit_text` | `exit status N`, `signal: killed` |
| `exec.Cmd.Start` error, `syscall.Errno` | `proc::start_error_text`, `proc::errno_text` | |
| `filepath.Join(dataDir, …)` | `Media::new` ตัด `.` ออกจาก data dir | `-data .` → `library/…` เหมือน Go |

## พฤติกรรมที่ต่างจาก Go (ตั้งใจ)

1. **ต่อใหม่แล้วไม่เล่นคลิปซ้ำ** Go เปิด ffmpeg ใหม่ด้วย args เดิม เพลย์ลิสต์จึงเริ่มจากคลิปแรกทุกครั้งที่หลุด (คนดูเห็นคลิปซ้ำ, `clips_played` นับเพิ่ม)
   Rust จำตำแหน่งสุดท้ายที่ ffmpeg รายงาน แล้วเขียน `tmp/<sid>-r<n>.txt`: คลิปที่ค้างอยู่ + `inpoint <วินาที>` → คลิปที่เหลือ → ทั้งเพลย์ลิสต์ซ้ำ (ยาวพอ 48 ชม., ไม่เกิน 20,000 บรรทัด)
   ถ้าค้างอยู่ใกล้ท้ายคลิป (< 0.5 วิ) หรือพอดีขอบคลิป จะใช้รายการที่หมุนให้เริ่มคลิปถัดไปแทน · เวลาใน tracker ต่อเนื่อง (`RunMap`) จึงไม่นับคลิปซ้ำ ไม่ปักหมุดซ้ำ
   ข้อจำกัด: โหมด copy จะตัดที่ keyframe ก่อน inpoint (คลิปที่ GOP ยาวอาจเห็นซ้ำไม่กี่วินาที) · ถ้าไม่รู้ความยาวคลิป (duration 0) หรือยังไม่มี progress เลย จะเริ่มแบบ Go
2. **ไม่มี ffmpeg กำพร้า** ดูหัวข้อแพลตฟอร์ม · `stop_all` รอจน ffmpeg ทุกตัวตาย (Go รอสูงสุด 5 วิแล้วออกเลย และ `finish` อาจยังไม่ได้เขียนแถว)
3. **ปิดแอประหว่างเตรียมคลิป** Go ปล่อย ffmpeg ทำงานต่อและแถวค้าง `preparing` ตลอดไป (กดเตรียมใหม่ไม่ได้) · Rust ฆ่า ffmpeg ลบไฟล์ครึ่งๆ และตั้ง `prepare_state='error'`, `prepare_error=PREPARE_INTERRUPTED` · `recover_interrupted_prepares()` เก็บแถวค้างจากรอบที่แอปตาย
4. **ปิดบังรหัสสตรีม** Go เก็บ stderr ของ ffmpeg (มี URL พร้อม key) ลง `session_logs`/`audit` ตรงๆ · Rust แทน key ด้วยรูปแบบเดียวกับ `maskKey` ของ Electron (`abc•••xyz`, ≤6 ตัว → `••••`) ทุกข้อความก่อนเขียน · ไม่มีที่ไหน log args · key ยังเห็นได้จาก `ps` เพราะ ffmpeg รับทาง argv (ข้อจำกัดเดิม)
5. **กด stop ระหว่างรอต่อใหม่** Go รอให้ครบเวลา backoff ก่อนจบ · Rust จบทันที
6. **start ซ้อนกัน** Go มี race (กดเริ่มพร้อมกันสองครั้งอาจได้ ffmpeg สองตัว) · Rust ทำ `start` ทีละครั้ง · หลัง `stop_all` จะตอบ `SHUTTING_DOWN` "แอปกำลังปิด" และไม่ตั้งเปิดรอบใหม่
7. ~~ข้อความ error ของ OS~~ ตอนนี้เหมือน Go แล้ว: เปิด ffmpeg ไม่ได้ → `fork/exec <bin>: permission denied` (`proc::start_error_text`), เขียนรายการคลิปไม่ได้ → `open <path>: …` (golden ต้องใช้ข้อความนี้)
8. `list()` เรียงตามเวลาเริ่ม (Go สุ่มตามลำดับ map) · `LiveEvent` เป็นของใหม่
9. options JSON: จับ key แบบไม่สนตัวพิมพ์เฉพาะ ASCII (Go ใช้ Unicode fold) ค่าชนิดผิดถูกข้ามรายช่องเหมือน Go

## แพลตฟอร์ม

- ทุก process: `kill_on_drop(true)`
- **macOS/Linux**: ffmpeg เป็นหัวหน้า process group ของตัวเอง (`process_group(0)`) ฆ่าด้วย `killpg(SIGKILL)` เฉพาะตอนที่ยังไม่ได้ reap (กัน pgid ถูกใช้ซ้ำ) · ตัวที่รันนาน (push, silence, prepare) มี **watchdog** `/bin/sh` เล็กๆ อยู่ใน group เดียวกัน เช็กทุก 1 วิว่าแอปยังอยู่ไหม ถ้าแอปตายแบบไม่ทันเก็บกวาด (crash, kill -9, Force Quit) มันจะ `kill -KILL 0` ทั้ง group (ดูใน `ps` เป็น `phang-media-watchdog <pid แอป> <pgid>`)
- **Windows**: `CREATE_NO_WINDOW` (ไม่มีหน้าต่าง console เด้ง) + ทุก child ถูกใส่ใน Job Object เดียวที่ตั้ง `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (crate `win32job`, ไม่มี `unsafe` ในโค้ดเรา) handle ของ job อยู่จนแอปจบ แล้ว Windows ฆ่าทุก process ใน job ให้ · หา `ffmpeg.exe` จาก `PATH`, โฟลเดอร์ของแอป (`<app>\ffmpeg\bin`, `<app>`), WinGet Links, Chocolatey, Scoop, `C:\ffmpeg\bin`, `%ProgramFiles%\ffmpeg\bin`

### ทดสอบแล้วบน macOS (14, Apple Silicon, ffmpeg 9.0.2)
ทุกเทสต์ด้านล่าง รวมถึง: kill -9 ffmpeg กลางไลฟ์ → backoff → ต่อจากกลางคลิปเดิม, kill -9 ตัวแอป → watchdog ฆ่า ffmpeg ภายในไม่กี่วินาที (เทสต์กำหนดไม่เกิน 4 วิ),
`stop_all` ระหว่างไลฟ์ + silence watcher + prepare ที่ค้าง → ไม่เหลือ process (ตรวจด้วย `pgrep -f <temp dir>`)

### ยังต้องรันบน Windows
- `cargo check`/`clippy` ของ `proc.rs` + `tools.rs` สำหรับ `x86_64-pc-windows-msvc` ผ่านแล้ว (คอมไพล์ข้ามจาก mac; ทั้ง crate คอมไพล์ข้ามไม่ได้เพราะ SQLite bundled ต้องใช้ C compiler ของ Windows) **ยังไม่เคยรันจริง**
- ที่ต้องลองบนเครื่อง Windows: (1) `cargo test -p phang-media` ที่ไม่ใช่ `#![cfg(unix)]` (unit tests) (2) ไลฟ์ไฟล์ทดสอบด้วย ffmpeg.exe จริง ส่ง "q" แล้ว ffmpeg ปิดเองใน 5 วิ (3) ปิดแอปด้วย Task Manager (End task) ระหว่างไลฟ์ → ffmpeg.exe ต้องหายทันที (Job Object) (4) path ภาษาไทย/มีช่องว่าง/มี `'` ในรายการ concat (5) ไม่มีหน้าต่าง console เด้ง (6) หา ffmpeg จาก WinGet/Chocolatey/วางข้างแอป
- เทสต์ integration (`ffmpeg_live.rs`, `go_crosscheck.rs`) ใช้ `pgrep`, `mkfifo`, `/bin/sh` จึงรันเฉพาะ Unix ถ้าจะรันบน Windows ต้องเขียนส่วนตรวจ process ใหม่ (เช่น `tasklist`)
- ช่องว่างเล็กๆ บน Windows: child ถูกใส่ job หลัง spawn (ถ้าแอปตายในเสี้ยววินาทีนั้น ffmpeg ตัวนั้นจะไม่อยู่ใน job)

## เทสต์

```sh
. "$HOME/.cargo/env"
cargo fmt -p phang-media --check
cargo clippy -p phang-media --all-targets -- -D warnings
cargo test -p phang-media
```

- unit (22): args ทุกโหมด encode/target + overlay, mask key, ลำดับ restart delay, parse progress, `Tracker` (ปักหมุด/เลิกปักหมุด/วนรอบ), แผน resume, options JSON, ชื่อไฟล์, thai duration, หา tool
- `tests/ffmpeg_live.rs` (ffmpeg จริงที่ `/opt/homebrew/bin/ffmpeg`, ข้ามพร้อมเหตุผลถ้าไม่มี; temp dir เท่านั้น ไม่ใช้เน็ต target mode `test` เขียน `.flv`):
  เล่นตามลำดับ + kill -9 กลางคลิป + ต่อใหม่ไม่ซ้ำ (เช็กทั้ง event, `session_logs`, แถว `sessions` และสีของภาพใน .flv ที่ได้), silence stop,
  auto-stop → auto-restart, crash loop ครบจำนวนแล้วหยุด + key ไม่หลุดลง DB, probe/thumb/prepare, `stop_all` ฆ่า live+silence+prepare, แอปโดน kill -9 แล้วไม่มี ffmpeg กำพร้า
- `tests/go_crosscheck.rs`: build Go backend (`GOPROXY=off`) รันบน data dir เดียวกัน ชี้ `ffmpeg_path` ไปที่ ffmpeg/ffprobe ปลอมที่บันทึก argv
  แล้วเทียบ command line ของ ffprobe, thumbnail, prepare, push ทั้ง 5 โหมด (copy/encode × file/rtmp, overlay) และ silence watcher รวมทั้งคำเตือนตอน start แถว `sessions` และ `session_logs` — ตรงกันทุกตัว (หลังแทน session id/เวลา)
