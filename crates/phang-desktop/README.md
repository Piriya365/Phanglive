# phang-desktop (เฟส 2a)

แอป Tauri 2.13 (binary `phanglive`) ที่แทน Electron เฉพาะส่วน **คอมเมนต์** ก่อน:
เครื่องยนต์ทำงานใน process เดียวกัน, หน้าต่างหลักเปิด UI React เดิม, บัญชีตอบกลาง (อ่านแชท + พิมพ์คอมเมนต์), แผงจอไลฟ์ทางขวาของหน้าต่างหลัก, ล็อกอิน/ล็อกเอาต์ TikTok ต่อบัญชี

```
cargo run -p phang-desktop                      # ใช้ข้อมูลจริง: <user data>/ผังไลฟ์/data
PHANGLIVE_DATA=/tmp/x cargo run -p phang-desktop # ใช้โฟลเดอร์อื่น
```

| env | ผล |
|---|---|
| `PHANGLIVE_DATA` | โฟลเดอร์ข้อมูล (ไม่ตั้ง = `~/Library/Application Support/ผังไลฟ์/data` บน mac, `%APPDATA%\ผังไลฟ์\data` บน Windows เหมือน Electron) |
| `PHANGLIVE_WEB` | โฟลเดอร์ UI (ไม่ตั้ง = `web` ใน resources ของ bundle ถ้ามี ไม่งั้น `web/dist` ของ repo) |
| `PHANGLIVE_ROUTE` | เปิดหน้า `#/<route>` เหมือน Electron |
| `PHANGLIVE_TYPING_SELFTEST=<url>` | ทดสอบพิมพ์คอมเมนต์ + แผงจอไลฟ์ (ดูด้านล่าง) ต้องตั้ง `PHANGLIVE_DATA` ด้วย ไม่งั้นแอปไม่ยอมรัน |

ต้องใช้ macOS 14 ขึ้นไป (profile แยกต่อบัญชี, proxy ต่อบัญชี, ปิด background throttling)

## โครงสร้าง

| ไฟล์ | หน้าที่ |
|---|---|
| `src/app.rs` | เริ่มเครื่องยนต์ (`phang_server::server::start`, 127.0.0.1 พอร์ตสุ่ม), capability `main-ui` ของ origin นั้น, หน้าต่างหลัก (`Window` ชื่อ `main` + webview UI ชื่อ `main` ข้างใน) + `window.phang`, จัดขนาด webview ใหม่ทุกครั้งที่หน้าต่างเปลี่ยนขนาด/สเกล, ถามก่อนปิดถ้ามีไลฟ์, ปิดแอป = `media.stop_all` + checkpoint WAL (เหมือน SIGTERM ของ binary) |
| `src/commands.rs` | command ของ `window.phang` (เรียกได้จาก webview UI `main` เท่านั้น) + `phang_ingest_frame` |
| `src/hub.rs` | ลูปบัญชีตอบกลางจาก keeper.js: ทุก 3 วิ `GET /api/keeper/state` → เปิด/ปิดหน้าต่างซ่อนต่อไลฟ์ → `GET /api/keeper/outbox?via=hub` → พิมพ์ → `POST /api/keeper/result` |
| `src/ingest.rs` | รับเฟรมแชทจากหน้า TikTok (≤ 8 MiB/เฟรม, ≤ 40 เฟรม และ ≤ 16 MiB ต่อวินาทีต่อหน้าต่าง) → `phang-webcast` → `POST /api/keeper/chat` (`via:"hub"`) |
| `src/monitor.rs` | แผงจอไลฟ์ทางขวาของหน้าต่างหลัก: ช่องเดียว / จอรวม (ย้ายจาก monitor.js) + คณิตการแบ่งพื้นที่ (ดูด้านล่าง) |
| `src/login.rs` | ล็อกอินด้วยหน้า TikTok เอง ใน profile ของบัญชี, อ่าน cookie jar แล้วส่งให้เครื่องยนต์เข้ารหัสเก็บ, ล็อกเอาต์ = ลบ profile |
| `src/scripts.rs` | สคริปต์ที่ฉีดในหน้า: `window.phang`, ตัวส่งเฟรมแชท (preload-webcast.js), ปิดเสียง, สคริปต์ล็อกอินจาก main.js |
| `../phang-native` | `type_comment(webview, text)`: พิมพ์แบบ native (macOS WKWebView / Windows WebView2) |

## ความปลอดภัยของ IPC

- ทุก command มี permission ของ ACL (`build.rs` → `AppManifest`) จึงไม่มีหน้าไหนเรียกได้ ถ้าไม่มี capability ให้
- `main-ui` (เพิ่มตอนรัน เพราะพอร์ตสุ่ม): **webview** `main` (ไม่ใช่ทั้งหน้าต่าง เพราะ webview ของแผงจอไลฟ์อยู่ในหน้าต่างเดียวกัน) + origin `http://127.0.0.1:<port>` เท่านั้น → 11 command ของ `window.phang`
- `capabilities/hub-frames.json`: หน้าต่าง `hub-*` + `https://*.tiktok.com` → `phang_ingest_frame` อย่างเดียว command นี้ตรวจซ้ำว่ามาจากหน้าต่างตอบกลางที่เปิดอยู่จริง และจำกัดขนาด/อัตรา
- หน้าต่างล็อกอินและแผงจอไลฟ์ (หน้า TikTok + แถบหัว `data:`) ไม่มีสิทธิ์เรียก command ใดเลย, plugin dialog ไม่เปิดให้หน้าไหนเรียก, opener ใช้จากฝั่ง Rust เท่านั้น
- `openExternal` เปิดเฉพาะ http/https

## แผงจอไลฟ์

`monitorLive(handle)` / `monitorWall()` ไม่เปิดหน้าต่างใหม่แล้ว แต่เปิด **แผงทางขวาของหน้าต่างหลัก** (ฝั่งซ้ายยังเป็น UI ปกติ เช่นหน้าคอมเมนต์อัตโนมัติ กดส่งไปพร้อมดูไลฟ์ได้)

- หน้าต่างหลักเป็น `Window` ที่มี child webview: UI (`main`) ทางซ้าย, แถบหัวแผง (`panel-<n>-bar`) และหน้าไลฟ์ (`panel-<n>-page-<i>`, จอรวมมีหัวต่อช่อง `panel-<n>-head-<i>`) ทางขวา ทุกครั้งที่หน้าต่างเปลี่ยนขนาด/สเกล `monitor::place` วางใหม่ตาม `monitor::layout`
- ความกว้างแผง: 40% ของหน้าต่าง อย่างน้อย 360 px และ UI เหลืออย่างน้อย 560 px; หน้าต่างแคบกว่า 920 px แบ่งตามสัดส่วน 360 : 560 (เช่น 900 → UI 548 / แผง 352) ยังไม่มีที่ลากปรับขนาด
- ช่องเดียว: หน้าไลฟ์เต็มแผงใต้แถบหัว (มีเสียง), แถบหัว = ชื่อช่อง @handle, ปิด/ฟังเสียง, รีเฟรช, **✕ ปิดแผง**; เรียกช่องเดิมซ้ำ = คงหน้าเดิมไว้ ไม่โหลดใหม่
- จอรวม: ช่องที่บัญชีกลางตอบ (มีชื่อ @ ไม่เกิน 16 ช่อง) เป็นตาราง 1 คอลัมน์ หรือ 2 คอลัมน์เมื่อแผงกว้าง ≥ 520 px, แต่ละช่องมีหัวของตัวเอง (ฟังเสียง/รีเฟรช, เริ่มแบบปิดเสียง), แถบหัวแผง = `จอไลฟ์รวม — N ช่อง` + ✕ ปิดแผง
- หน้าไลฟ์ zoom ตามความกว้าง (`กว้าง/1100` จำกัด 0.4–1 เหมือน monitor.js), ใช้ profile ของบัญชีกลาง (ไม่มี = `monitor`) และ proxy ของบัญชีนั้น, ห้ามเปิดหน้าต่างใหม่, ออกนอก TikTok ไม่ได้
- ลิงก์ในแถบหัวชี้ไป `https://tile.invalid/<sound|reload|close>` ซึ่งถูกดักและยกเลิกใน `on_navigation` (ไม่มี IPC ในหน้าเหล่านี้)
- เปิดใหม่ระหว่างที่แผงเปิดอยู่ = แทนที่เนื้อหาเดิม, ปิดแผง = ทำลาย webview ของแผงทั้งหมดแล้วคืนความกว้างทั้งหมดให้ UI
- คำตอบให้ UI เหมือนเดิม: `{ok:true}` (ช่องเดียว), `{ok:true,count}` (จอรวม), `{ok:false,error:"…"}`

## ทดสอบพิมพ์คอมเมนต์และแผงจอไลฟ์ (ไม่ใช้ TikTok)

```
cargo build -p phang-desktop && crates/phang-desktop/selftest/run.sh
```

`run.sh` เปิด `selftest/comment-box.html` ที่ 127.0.0.1 พอร์ตสุ่ม แล้วรันแอปด้วย `PHANGLIVE_DATA` ใหม่ในโฟลเดอร์ชั่วคราว
แอปจะตรวจ `window.phang` ในหน้าต่างหลัก (ซ่อน, incognito), ตรวจว่าหน้า origin อื่นเรียก command ไม่ได้, พิมพ์ `ราคาเท่าไหร่คะ 🔥 ส่งฟรี ok` ในหน้าต่างที่ซ่อนอยู่ แล้วดูว่าหน้าได้ข้อความ + input/Enter ที่ trusted และลองกรณีผิดพลาดสองแบบของ keeper.js
แล้วทดสอบแผงจอไลฟ์ในหน้าต่างหลัก (ซ่อน) โดยใช้ `selftest/live-page.html` จากเซิร์ฟเวอร์เดียวกันแทนหน้า TikTok (ใช้ได้เฉพาะตอน self-test เท่านั้น: `Shell::panel_test_page`, incognito, ไม่มี profile/proxy):
`monitorLive`/`monitorWall` ผ่าน `window.phang` ยังตอบรูปแบบเดิม, เปิดช่องเดียว → UI หดเหลือฝั่งซ้าย แถบหัว + หน้าไลฟ์อยู่ขวาไม่ทับกัน, หน้าในแผงเรียก command ไม่ได้, ลิงก์เสียงปิดเสียง `<video>` จริง, ย่อหน้าต่างแล้วแผงตาม, เปิดจอรวม 3 ช่องแทนที่ (1 คอลัมน์ที่ 1000 px, 2 คอลัมน์ที่ 1360 px), กด ✕ ปิดแผง แล้ว UI กลับเต็มหน้าต่าง
จากนั้นพิมพ์ `SELFTEST PASS` หรือ `SELFTEST FAIL: …` แล้วปิดแอปตามขั้นตอนปกติ

## ยังไม่ได้ทำในเฟสนี้

- **TODO:** การตอบในไลฟ์ของบัญชีผู้ขายเอง (`drainOutbox` / `ensureHelper` ใน keeper.js ที่ยิง API ภายในของ TikTok `message/chat`, `live_product/pin`) ยังไม่ port และ **จะไม่ port แบบเดิม**: ภายหลังให้ใช้ทางพิมพ์เดียวกันนี้ (`phang_native::type_comment` ในหน้าไลฟ์ของบัญชีนั้น) แทนการเรียก API ภายใน
- ยอดขาย (GMV), นำเข้าสินค้า, ดึง Stream key (`fetchStreamKey` / `importProducts` ตอบ `ยังไม่รองรับในรุ่นนี้`)
- กันเครื่อง sleep ตอนมีไลฟ์ (power guard), โหมด `--screenshot`
- `GET /api/keeper/state` ที่ลูปเรียกยัง mark ว่า "หน้าต่างผู้ช่วยของบัญชีผู้ขายติดต่ออยู่" เหมือนตอน Electron เรียก ทั้งที่รุ่นนี้ยังไม่มีหน้าต่างนั้น
