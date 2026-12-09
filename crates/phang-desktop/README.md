# phang-desktop (เฟส 2a)

แอป Tauri 2.13 (binary `phanglive`) ที่แทน Electron เฉพาะส่วน **คอมเมนต์** ก่อน:
เครื่องยนต์ทำงานใน process เดียวกัน, หน้าต่างหลักเปิด UI React เดิม, บัญชีตอบกลาง (อ่านแชท + พิมพ์คอมเมนต์), จอมอนิเตอร์ไลฟ์, ล็อกอิน/ล็อกเอาต์ TikTok ต่อบัญชี

```
cargo run -p phang-desktop                      # ใช้ข้อมูลจริง: <user data>/ผังไลฟ์/data
PHANGLIVE_DATA=/tmp/x cargo run -p phang-desktop # ใช้โฟลเดอร์อื่น
```

| env | ผล |
|---|---|
| `PHANGLIVE_DATA` | โฟลเดอร์ข้อมูล (ไม่ตั้ง = `~/Library/Application Support/ผังไลฟ์/data` บน mac, `%APPDATA%\ผังไลฟ์\data` บน Windows เหมือน Electron) |
| `PHANGLIVE_WEB` | โฟลเดอร์ UI (ไม่ตั้ง = `web` ใน resources ของ bundle ถ้ามี ไม่งั้น `web/dist` ของ repo) |
| `PHANGLIVE_ROUTE` | เปิดหน้า `#/<route>` เหมือน Electron |
| `PHANGLIVE_TYPING_SELFTEST=<url>` | ทดสอบพิมพ์คอมเมนต์ (ดูด้านล่าง) ต้องตั้ง `PHANGLIVE_DATA` ด้วย ไม่งั้นแอปไม่ยอมรัน |

ต้องใช้ macOS 14 ขึ้นไป (profile แยกต่อบัญชี, proxy ต่อบัญชี, ปิด background throttling)

## โครงสร้าง

| ไฟล์ | หน้าที่ |
|---|---|
| `src/app.rs` | เริ่มเครื่องยนต์ (`phang_server::server::start`, 127.0.0.1 พอร์ตสุ่ม), capability `main-ui` ของ origin นั้น, หน้าต่างหลัก + `window.phang`, ถามก่อนปิดถ้ามีไลฟ์, ปิดแอป = `media.stop_all` + checkpoint WAL (เหมือน SIGTERM ของ binary) |
| `src/commands.rs` | command ของ `window.phang` (เรียกได้จากหน้าต่างหลักเท่านั้น) + `phang_ingest_frame` |
| `src/hub.rs` | ลูปบัญชีตอบกลางจาก keeper.js: ทุก 3 วิ `GET /api/keeper/state` → เปิด/ปิดหน้าต่างซ่อนต่อไลฟ์ → `GET /api/keeper/outbox?via=hub` → พิมพ์ → `POST /api/keeper/result` |
| `src/ingest.rs` | รับเฟรมแชทจากหน้า TikTok (≤ 8 MiB/เฟรม, ≤ 40 เฟรม และ ≤ 16 MiB ต่อวินาทีต่อหน้าต่าง) → `phang-webcast` → `POST /api/keeper/chat` (`via:"hub"`) |
| `src/monitor.rs` | จอไลฟ์ช่องเดียว / จอรวม (ย้ายจาก monitor.js) |
| `src/login.rs` | ล็อกอินด้วยหน้า TikTok เอง ใน profile ของบัญชี, อ่าน cookie jar แล้วส่งให้เครื่องยนต์เข้ารหัสเก็บ, ล็อกเอาต์ = ลบ profile |
| `src/scripts.rs` | สคริปต์ที่ฉีดในหน้า: `window.phang`, ตัวส่งเฟรมแชท (preload-webcast.js), ปิดเสียง, สคริปต์ล็อกอินจาก main.js |
| `../phang-native` | `type_comment(webview, text)`: พิมพ์แบบ native (macOS WKWebView / Windows WebView2) |

## ความปลอดภัยของ IPC

- ทุก command มี permission ของ ACL (`build.rs` → `AppManifest`) จึงไม่มีหน้าไหนเรียกได้ ถ้าไม่มี capability ให้
- `main-ui` (เพิ่มตอนรัน เพราะพอร์ตสุ่ม): หน้าต่าง `main` + origin `http://127.0.0.1:<port>` เท่านั้น → 11 command ของ `window.phang`
- `capabilities/hub-frames.json`: หน้าต่าง `hub-*` + `https://*.tiktok.com` → `phang_ingest_frame` อย่างเดียว command นี้ตรวจซ้ำว่ามาจากหน้าต่างตอบกลางที่เปิดอยู่จริง และจำกัดขนาด/อัตรา
- หน้าต่างล็อกอินและจอมอนิเตอร์ไม่มีสิทธิ์เรียก command ใดเลย, plugin dialog ไม่เปิดให้หน้าไหนเรียก, opener ใช้จากฝั่ง Rust เท่านั้น
- `openExternal` เปิดเฉพาะ http/https

## ทดสอบพิมพ์คอมเมนต์ (ไม่ใช้ TikTok)

```
cargo build -p phang-desktop && crates/phang-desktop/selftest/run.sh
```

`run.sh` เปิด `selftest/comment-box.html` ที่ 127.0.0.1 พอร์ตสุ่ม แล้วรันแอปด้วย `PHANGLIVE_DATA` ใหม่ในโฟลเดอร์ชั่วคราว
แอปจะตรวจ `window.phang` ในหน้าต่างหลัก (ซ่อน, incognito), ตรวจว่าหน้า origin อื่นเรียก command ไม่ได้, พิมพ์ `ราคาเท่าไหร่คะ 🔥 ส่งฟรี ok` ในหน้าต่างที่ซ่อนอยู่ แล้วดูว่าหน้าได้ข้อความ + input/Enter ที่ trusted และลองกรณีผิดพลาดสองแบบของ keeper.js จากนั้นพิมพ์ `SELFTEST PASS` หรือ `SELFTEST FAIL: …` แล้วปิดแอปตามขั้นตอนปกติ

## ยังไม่ได้ทำในเฟสนี้

- **TODO:** การตอบในไลฟ์ของบัญชีผู้ขายเอง (`drainOutbox` / `ensureHelper` ใน keeper.js ที่ยิง API ภายในของ TikTok `message/chat`, `live_product/pin`) ยังไม่ port และ **จะไม่ port แบบเดิม**: ภายหลังให้ใช้ทางพิมพ์เดียวกันนี้ (`phang_native::type_comment` ในหน้าไลฟ์ของบัญชีนั้น) แทนการเรียก API ภายใน
- ยอดขาย (GMV), นำเข้าสินค้า, ดึง Stream key (`fetchStreamKey` / `importProducts` ตอบ `ยังไม่รองรับในรุ่นนี้`)
- กันเครื่อง sleep ตอนมีไลฟ์ (power guard), โหมด `--screenshot`
- `GET /api/keeper/state` ที่ลูปเรียกยัง mark ว่า "หน้าต่างผู้ช่วยของบัญชีผู้ขายติดต่ออยู่" เหมือนตอน Electron เรียก ทั้งที่รุ่นนี้ยังไม่มีหน้าต่างนั้น
