# ผังไลฟ์: เขียนใหม่ทั้งหมดเป็น Rust ได้ไหม และควรทำอย่างไร (รายงานวิจัย)

วันที่ 2026-12-08 · ขอบเขต: โค้ดใน `/Users/imac/Downloads/phanglive` (commit `aa12249` รวมกับงานที่ยังไม่ commit) · ไม่ได้เปิดแอป ไม่ได้แตะ `~/Library/Application Support/ผังไลฟ์` และไม่ได้เรียก endpoint ของ TikTok

> หมายเหตุสถานะ: ข้อที่มีลิงก์กำกับตรวจจากเอกสารหรือซอร์สต้นทางแล้ว ข้อที่เขียนว่า **ยังไม่ยืนยัน** คือยังไม่ได้ลองจริงหรือหาแหล่งยืนยันไม่ได้ ข้อมูลเวอร์ชันดึงจาก crates.io API ณ 2026-12-08

---

## 0. สรุปสั้น

| เรื่อง | คำแนะนำ |
|---|---|
| Shell | **Tauri 2.13** (wry 0.58) · ส่วนที่ Tauri ยังไม่มี API ให้ลงไปใช้ native ผ่าน `Webview::with_webview` เช่น `WKWebView`/`ICoreWebView2` |
| UI (ผู้ใช้เลือกแล้วว่าต้องเป็น Rust ทั้งหมด) | **Leptos 0.8 (CSR/WASM) ที่รันใน main webview ของ Tauri** ใช้ `styles.css` เดิมได้แทบทั้งหมด ส่วนภาษาไทย (การจัดรูปตัวอักษร การตัดบรรทัด IME) ให้ WebKit/Chromium จัดการ · GPUI เป็นตัวเลือกที่สองสำหรับระยะยาว ยังไม่แนะนำตอนนี้ (ดูข้อ 2) |
| Backend | `axum` 0.8 + `tokio` · `rusqlite` 0.43 (`bundled`) · `aes-gcm` 0.11 + `base64` · `reqwest` 0.13 (`gzip`, `socks`) · `prost` สำหรับ protobuf ของแชท · `zip` · `regex` |
| สถาปัตยกรรม | ให้ backend Rust **รันใน process เดียวกับแอป** แต่ยังเปิด HTTP บน `127.0.0.1` เหมือนเดิม (UI, `<video>`/Range, golden test ยังใช้ API ชุดเดิมได้) · ใช้ Tauri IPC เฉพาะงานฝั่งเดสก์ท็อป (11 ฟังก์ชันของ `window.phang`) และงานรับเฟรมแชทจากหน้า TikTok |
| อุปสรรคสำคัญ | (1) **พิมพ์คอมเมนต์ให้หน้าเว็บนับเป็นการพิมพ์จริง (trusted input)** ไม่มี API ข้ามแพลตฟอร์ม ต้องเขียน native แยก macOS กับ Windows · (2) **CDP `Network.getResponseBody` และ `webRequest.onSendHeaders` ไม่มีบน WKWebView** ต้องเปลี่ยนไปดักผ่านสคริปต์ที่ฉีดตอน document start · (3) แยกข้อมูลรายบัญชีบน macOS ต้องใช้ **macOS 14 ขึ้นไป** · (4) license ของ schema แชท TikTok (ต้นทางเปลี่ยนเป็น AGPL-3.0 แล้ว) · (5) ล็อกอิน TikTok ในหน้าต่างของแอปต้องทำใหม่ทุกบัญชี |
| ปริมาณงาน (ประมาณ) | ~100 วัน-คน แบ่งเป็น 12 โมดูลที่ทำขนานกันได้ (ข้อ 5) |

---

## 1. สิ่งที่โค้ดใช้อยู่จริง (อ่านจากซอร์ส)

### 1.1 Electron APIs ที่ใช้ (electron/*.js)

| ไฟล์ | API ที่ใช้ |
|---|---|
| `main.js` | `app.userAgentFallback` (เปลี่ยนชื่อแอปภาษาไทยใน UA เป็น ASCII), `app.getPath('userData')`, `app.getVersion`, `before-quit`/`window-all-closed`/`activate`; `BrowserWindow` (`show:false` + `paintWhenInitiallyHidden`, `minWidth`, `backgroundColor`, `autoHideMenuBar`, `webPreferences.partition/preload/contextIsolation/sandbox`); `win.on('close')` + `preventDefault`; `dialog.showMessageBoxSync` (ปุ่มกำหนดเอง), `dialog.showOpenDialog` (filters, multiSelections); `session.fromPartition('persist:tt-<id>')`, `ses.setUserAgent`, `ses.clearStorageData`, `ses.cookies.get/remove`, **`ses.webRequest.onSendHeaders`** (ดัก header `Cookie` ที่มี `sessionid` + `multi_sids`), `ses.setProxy` (ผ่าน keeper); `webContents.setAudioMuted`, `setWindowOpenHandler` (allow + `overrideBrowserWindowOptions` สำหรับ popup ล็อกอิน Google/Facebook/Apple / deny + `shell.openExternal`), `did-create-window`, `executeJavaScript`, `loadURL` (รวม `data:` URL ตอน error), **`webContents.debugger`** (`attach('1.3')`, `Network.enable`, `Network.getResponseBody`) ในหน้า LIVE Producer, `page-title-updated` + `preventDefault`, **`webContents.capturePage().toPNG()`** (โหมด `--screenshot`), `shell.openPath` (เปิดโฟลเดอร์ data), `shell.openExternal`, **`powerSaveBlocker.start('prevent-app-suspension')`**, `ipcMain.handle` 11 ช่อง |
| `keeper.js` | `BrowserWindow({show:false})` ต่อบัญชีที่กำลังไลฟ์ + หน้าต่าง GMV + หน้าต่าง hub ต่อไลฟ์ (`backgroundThrottling:false`), preload `preload-webcast.js` แบบ **`contextIsolation:false`** (ห่อ `window.WebSocket` และ `window.fetch` ใน main world), `ipcMain.on('phang:ws-frame'/'phang:im-fetch')` รับ ArrayBuffer, `webRequest.onSendHeaders` เก็บ URL `streamer_desktop` ที่เซ็นแล้ว, `debugger` + `Network.getResponseBody` (GMV, นำเข้าสินค้า), `executeJavaScript` (ส่ง `fetch` จากในหน้าให้หน้าเว็บเซ็นเอง), **`webContents.insertText(text)` + `sendInputEvent(keyDown/char/keyUp Enter)`** (พิมพ์คอมเมนต์ในหน้าไลฟ์), `render-process-gone`, `hide/show/isVisible`, `close` → `preventDefault` + `hide` |
| `monitor.js` | **`BaseWindow` + `WebContentsView` หลายตัว** (สูงสุด 16 ไทล์ + แถบหัว `data:` URL ที่ปิด JS), `contentView.addChildView`, `setBounds`, `getContentSize`, `on('resize')`, `setZoomFactor`, `will-navigate` + `preventDefault` (อนุญาตเฉพาะ `*.tiktok.com`), `did-navigate-in-page` (ใช้ `#sound`/`#reload` เป็นปุ่ม), `setAudioMuted` |
| `preload.js` | `contextBridge.exposeInMainWorld('phang', …)` 11 ฟังก์ชัน → `ipcRenderer.invoke` |
| `preload-webcast.js` | ห่อ `WebSocket` (URL ตรง `/webcast|im-ws|\/im\//`) และ `fetch` (`/webcast/im/fetch/`) แล้วส่งไบต์ดิบด้วย `ipcRenderer.send` (จำกัด 8 MiB) |

### 1.2 `tiktok-live-connector` ยังถูกใช้อยู่จริง

`keeper.js` บรรทัด 15–20 `require('tiktok-live-connector')` แล้วเรียก `deserializeWebSocketMessage` (decode `WebcastPushFrame` → gunzip ถ้าขึ้นต้น `1f 8b 08` → `ProtoMessageFetchResult`), `deserializeMessage('ProtoMessageFetchResult', …)` และ `simplifyObject` (มาจาก `dist/lib/_legacy/data-converter`) ใช้ **ถอด protobuf** ของเฟรมแชทเท่านั้น ไม่ได้ใช้ส่วนที่เชื่อมต่อกับ TikTok เอง ข้อความที่ใช้จริงมี `WebcastChatMessage` (comment, nickname/uniqueId, msgId), `WebcastRoomUserSeqMessage` (viewerCount, totalUser) และ `common.roomId`

- ฝั่ง Rust ใช้ `prost` สร้าง struct จาก `.proto` เฉพาะ message ที่ใช้ (ประมาณ 7 ตัว: `WebcastPushFrame`, `ProtoMessageFetchResult`, `BaseProtoMessage`, `Common`, `User`, `WebcastChatMessage`, `WebcastRoomUserSeqMessage`) แล้วตัด `node_modules` ออกได้ทั้งหมด
- **license**: แพ็กเกจที่ติดตั้งอยู่ (2.1.1-beta1) เป็น MIT (`node_modules/tiktok-live-connector/LICENSE`) แต่ repo ต้นทาง **เปลี่ยนเป็น AGPL-3.0 เมื่อ 2026-07-11** ([LICENSE history](https://github.com/zerodytrash/TikTok-Live-Connector/commits/main/LICENSE)) ถ้าจะนำ `src/proto/tiktokSchema.proto` มาใช้ ให้ใช้ฉบับก่อนวันเปลี่ยน license (commit ล่าสุดของไฟล์ก่อนวันนั้นคือ `666a1fdc55`, 2025-03-16) หรือเขียนเฉพาะ field ที่ใช้ขึ้นเอง และให้คนดูข้อกฎหมายก่อน (**ยังไม่ยืนยัน**ทางกฎหมาย)

### 1.3 Go backend (~5.5k บรรทัด)

- ใช้ stdlib เป็นหลัก: `net/http` (ServeMux แบบ pattern `GET /api/x/{id}` ทั้งหมด 72 route), `database/sql` + `modernc.org/sqlite` v1.62.0 (ฝัง SQLite 3.54.1 ตาม `doc.go` ของแพ็กเกจ), `crypto/aes`+`cipher` (vault), `compress/gzip`, `archive/zip` (diagnostics.zip), `os/exec` (ffmpeg/ffprobe), `regexp`, `encoding/json`, `math/rand`
- ไม่มี dependency ภายนอกอื่นนอกจาก SQLite driver (`backend/go.mod`)
- HTTP ขาออก: `www.tiktok.com/node-webapp/api/common-app-context`, `www.tiktok.com/passport/web/account/info/`, `www.tiktok.com/api-live/user/room/` (ผ่าน `cookieGET` จำกัดเฉพาะ `https://*.tiktok.com`, redirect ≤ 5, gzip เอง, proxy รายบัญชี http/https/socks5), `api.telegram.org/bot…`, AI แบบ OpenAI-compatible (`ai_base_url`, ค่าเริ่ม `https://api.openai.com/v1`)
- ไฟล์ที่ UI ดึง: `/api/videos/{vid}/file` (`http.ServeFile` รองรับ Range สำหรับ `<video>`), thumbnail, overlay image
- เทสต์: `replyhub_test.go` มี 9 test (parse script, match, pacing, promo)

---

## 2. UI แบบ Rust ทั้งหมด: เลือกอะไร

### 2.1 ข้อจำกัดที่ตัวเลือกไหนก็หนีไม่พ้น

หน้า TikTok (ล็อกอิน, LIVE Producer, keeper/GMV/นำเข้าสินค้า, hub, monitor wall) ต้องเป็น **webview ของระบบ** เสมอ ไม่ว่า UI หลักจะใช้อะไร และสคริปต์ที่ฉีดเข้าหน้า TikTok (ห่อ WebSocket/fetch, หาช่องคอมเมนต์) ต้องเป็น **JavaScript string** ที่ฝังในไบนารี Rust เพราะต้องรันในหน้าเว็บ คำว่า "Rust ทั้งหมด" จึงหมายถึงโค้ดของแอปเป็น Rust ทั้งหมด ยกเว้นสคริปต์สั้นๆ ที่ฉีดเข้าหน้า TikTok (ตอนนี้รวมประมาณ 150 บรรทัด)

### 2.2 เปรียบเทียบ

| เกณฑ์ | **Leptos (CSR/WASM) ใน Tauri** | **Dioxus 0.7 desktop** | **GPUI (Zed) + gpui-component** | egui 0.38 | iced 0.14 |
|---|---|---|---|---|---|
| วาดตัวอักษรไทย (สระ/วรรณยุกต์ซ้อน) | WebKit/Chromium วาดได้ถูกต้อง ไม่มีความเสี่ยง | เหมือนกัน (ใช้ wry webview) | ใช้ text system ของ OS: macOS `CTLine` ของ CoreText, Windows `IDWriteTextLayout` ของ DirectWrite (ตรวจในซอร์ส `crates/gpui_apple/src/text_system.rs`, `crates/gpui_windows/src/direct_write.rs`) ทำให้การวาดน่าจะถูก แต่ Zed ยังมีบั๊กไทยในปี 2026 เช่น [#61158](https://github.com/zed-industries/zed/issues/61158) (สระลอยผิดที่ บน Linux, ปิดแล้ว), [#46942](https://github.com/zed-industries/zed/issues/46942) (Windows terminal, ปิดแล้ว), [#46028](https://github.com/zed-industries/zed/issues/46028) (backspace ลบทั้งกลุ่ม เช่น "ก็", ยังเปิดอยู่) | **มีปัญหาที่ยังเปิดอยู่**: [#8811](https://github.com/emilk/egui/issues/8811) TextEdit ตัดหัวสระไทย, [#8825](https://github.com/emilk/egui/issues/8825) cursor ไม่เดินตาม grapheme | ใช้ cosmic-text จัดรูปได้ (**ยังไม่ยืนยัน**กับฟอนต์ไทย) |
| ตัดบรรทัดภาษาไทย (ไม่มีวรรค) | ใช้ ICU dictionary ของเบราว์เซอร์ ตัดตามคำ | เหมือนกัน | **ไม่ตัดตามคำ**: `LineWrapper::break_indices` ใช้ `icu_segmenter::LineSegmenter::new_for_non_complex_scripts` (ซอร์ส `crates/gpui/src/text_system/line_wrapper.rs`) ข้อความไทยยาวจึงตกไปที่ emergency wrap ตัดกลางคำ (**ยังไม่ยืนยัน**ด้วยภาพจริง แต่โค้ดชัด) | ไม่มี ([#8826](https://github.com/emilk/egui/issues/8826) ยังเปิดอยู่) | **ยังไม่ยืนยัน** |
| แป้นไทย / IME | ของเบราว์เซอร์ | ของเบราว์เซอร์ | macOS `NSTextInputClient`, Windows IMM32 `WM_IME_COMPOSITION` (ตรวจใน `crates/gpui_macos/src/window.rs`, `crates/gpui_windows/src/events.rs`) แป้นไทยไม่ใช่ IME จึงน่าจะใช้ได้ | ปรับปรุงหลายรอบในปี 2026 | ยังมี issue IME เปิดอยู่ ([#3290](https://github.com/iced-rs/iced/pull/3290), [#3189](https://github.com/iced-rs/iced/issues/3189)) |
| ใช้ `styles.css` (308 บรรทัด) ต่อได้ | **ได้เกือบ 100%** (คง className เดิม) | ได้เกือบ 100% | ไม่ได้ ต้องเขียน style ใหม่ทุกจอ | ไม่ได้ | ไม่ได้ |
| ฟอร์ม/ตาราง/modal/toast | เขียน component เองตาม `ui.tsx` เดิม (185 บรรทัด) ใช้ HTML table/input ปกติ | เหมือน Leptos | gpui-component มีตาราง virtual, input, dock ฯลฯ ([gpui-kit](https://github.com/longbridge/gpui-kit)) แต่ออก **0.x ทุกสัปดาห์** (0.8.0 2026-10-19 … 0.13.0 2026-12-07) และ pin `gpui-pre =0.3.16` แบบตายตัว | มี | มี |
| ดึง API ทุก 2–5 วินาที | `gloo-timers` + `fetch` หรือ `invoke` | `use_future` + `tokio` | `cx.spawn` + timer | loop ปกติ | `Subscription::run` |
| อยู่ร่วมกับ webview TikTok | **ใช้ runtime เดียวกับ Tauri** หน้าต่าง TikTok เป็น `WebviewWindow` ธรรมดา ใช้ profile/cookies/init script/multiwebview ของ Tauri ได้ทันที | อยู่บน wry/tao แต่ webview ที่โหลด URL ภายนอกพร้อม data store แยกและ init script **ไม่มี API ระดับ Dioxus** ต้องสร้าง tao window + wry เองผ่าน `create_wry_event_handler` ([DesktopService](https://docs.rs/dioxus-desktop/latest/dioxus_desktop/struct.DesktopService.html)) **ยังไม่ยืนยัน**ว่าทำได้สะอาด · `with_data_directory` ใช้ได้เฉพาะ Windows และทั้งแอปใช้ค่าเดียว ([Config](https://docs.rs/dioxus-desktop/latest/dioxus_desktop/struct.Config.html)) | ทำได้ด้วย wry ตรงๆ (wry ต้องการแค่ raw window handle) แต่ตัวช่วยสำเร็จรูป `gpui-wry` 0.7.3 ยัง "experimental" มีเฉพาะ macOS/Windows และ webview จะ "render on top of the GPUI window" ([README](https://docs.rs/crate/gpui-wry/latest/source/README.md)) อีกทั้ง pin `gpui-pre =0.3.9` + fork `lb-wry ^0.53` ซึ่งไม่ตรงกับ gpui-component 0.13 จึงต้องเขียน glue เอง | ต้องใช้ `EmbeddedView`/`egui_webview` ซึ่งยังทำ backend WKWebView/WebView2 ไม่เสร็จ ([CHANGELOG 0.38](https://github.com/emilk/egui/blob/main/CHANGELOG.md)) | ไม่มีตัวสำเร็จรูป |
| ความนิ่งของ API | Leptos 0.8.23 (2026-12-04) · Tauri มีคู่มือ Leptos ([v2.tauri.app](https://v2.tauri.app/start/frontend/leptos/), เขียนตาม Leptos 0.6) | 0.7.10 | crates.io `gpui` ล่าสุด 0.2.2 (2025-10-22) ขณะที่ Zed main ไปไกลกว่านั้นมาก ระบบนิเวศแตกเป็น `gpui-pre`, `gpui-fast`, `gpui-ce`, `parallax-gpui` | 0.38 | 0.14.0 (2025-12-07, ยังไม่มีรุ่นใหม่ในปี 2026) |
| โหมด `--screenshot` | `WKWebView.takeSnapshot` / WebView2 `CapturePreview` | เหมือนกัน | ไม่มี API ถ่ายภาพหน้าต่าง ต้องใช้การจับหน้าจอระดับ OS (**ยังไม่ยืนยัน**) | มี screenshot ผ่าน viewport command | ไม่แน่ใจ |

### 2.3 GPUI กับข่าว Discord

- CTO ของ Discord ประกาศบน X (รายงานว่า 4 พ.ย. 2026) ว่ากำลังเขียน client ใหม่ด้วย Rust ชื่อโค้ด "Phoenix" โดย desktop ใช้ GPUI ไม่ใช่ Tauri build แรกใช้ RAM ประมาณ 290 MB ตอนล็อกอิน 2 บัญชี และยังไม่เปิดให้ทดสอบทั่วไป ("into testing with users soon™") ([InfoQ 2026-11-19](https://infoq.com/news/2026/11/discord-rust-rewrite-gpui-zed)) ผมเปิดบทความ ghacks ที่แนบมาไม่ได้ (HTTP 403)
- InfoQ รายงานว่า Discord ก็ยังใช้ **OS webview** สำหรับเนื้อหาเว็บที่ฝังในแอป (YouTube, Activities) ซึ่งเป็นรูปแบบเดียวกับที่ผังไลฟ์ต้องใช้
- ความต่างคือ Discord มีทีมใหญ่ที่ maintain fork ของ GPUI เองได้ ผังไลฟ์เป็นงาน ~3k บรรทัดที่เป็นฟอร์มภาษาไทยเกือบทั้งหมด จุดแข็งของ GPUI (render 120fps, editor) ไม่ช่วยงานนี้ ส่วนจุดอ่อนตรงกับงานนี้พอดี คือ ตัดบรรทัดไทยไม่ตามคำ, API 0.x ที่เปลี่ยนทุกสัปดาห์, webview ที่ยัง experimental และไม่มี CSS ให้ใช้ต่อ

### 2.4 คำแนะนำ: **Leptos (CSR) ใน Tauri 2**

เหตุผล:
1. **ภาษาไทยไม่มีความเสี่ยง** เพราะ WebKit/WebView2 ทำ shaping, ตัดคำ และ IME ให้ทั้งหมด ฟอนต์ `@fontsource/ibm-plex-sans-thai` ฝังเป็นไฟล์ woff2 ใน assets ได้เหมือนเดิม
2. **ใช้ `styles.css` และโครง HTML เดิมได้** การ port ส่วนใหญ่จึงเป็นการแปลง JSX เป็น `view!` และ `useState` เป็น signal แบบตรงไปตรงมา
3. **TikTok webview อยู่ใน runtime เดียวกับ UI** ไม่ต้องเขียน glue ระหว่าง event loop สองตัว
4. **ใช้ type ร่วมกับ backend ได้** ทำ crate `phang-types` (serde) ที่ทั้ง axum และ Leptos ใช้ แทน `api.ts` 385 บรรทัด ทำให้ JSON ฝั่ง UI กับ backend ไม่หลุดกัน
5. เป็น CSR ล้วน ตรงกับที่ Tauri รองรับ (SSG/CSR ไม่มี server)

ความเสี่ยงของทางนี้: ขนาด WASM (Leptos CSR ปกติอยู่ราวหลักร้อย KB หลังบีบอัด, **ยังไม่ยืนยัน**กับแอปนี้), compile time และการ debug WASM ซึ่งยากกว่า React เล็กน้อย

ตัวเลือกสำรอง: Dioxus desktop (ได้ CSS ต่อเหมือนกัน แต่ webview TikTok ต้องลงไปใช้ wry เอง) · GPUI ควรกลับมาดูใหม่เมื่อ (ก) `gpui` บน crates.io ออกตามรอบของ Zed สม่ำเสมอ (ข) line breaker รองรับ complex script (ค) มี wry integration ที่ดูแลจริง

### 2.5 ประเมินงาน port UI ทีละหน้า (วัน-คน, 1 คนที่คล่อง Rust)

| ไฟล์ React | บรรทัด | useState | Leptos ใน Tauri | GPUI (เทียบ) | หมายเหตุ |
|---|---|---|---|---|---|
| `api.ts` → `phang-types` + client | 385 | – | 3 | 3 | ใช้ struct เดียวกับ backend |
| `ui.tsx` (toast, Modal, Confirm, usePoll, useNow) | 185 | – | 2 | 5 | GPUI ใช้ของ gpui-component ได้บางส่วน |
| `format.ts` + `App.tsx` (router/nav) | 162 | – | 1.5 | 3 | Leptos ใช้ `leptos_router` hash/path |
| `Accounts.tsx` | 206 | 4 | 2 | 5 | การ์ดบัญชี + polling สถานะไลฟ์ |
| `AccountDetail.tsx` | 602 | 23 | 5 | 13 | ฟอร์มยาวที่สุด, ปุ่มล็อกอิน/ดึง stream key ผ่าน bridge |
| `AccountExtras.tsx` | 398 | 11 | 4 | 10 | ตารางสินค้า, overlay preview (รูปซ้อนแบบ absolute) |
| `Videos.tsx` | 400 | 21 | 4 | 11 | เลือกไฟล์, `<video>` preview (GPUI ไม่มี video player ต้องเปิด webview หรือแอปภายนอก) |
| `History.tsx` | 148 | 2 | 1.5 | 3 | |
| `ReplyHub.tsx` | 577 | 20 | 5 | 13 | textarea สคริปต์ภาษาไทยยาว (GPUI เสี่ยงเรื่องตัดบรรทัดมากที่สุด) |
| `Settings.tsx` | 122 | 2 | 1 | 3 | |
| `SettingsExtras.tsx` | 135 | 7 | 1.5 | 3.5 | |
| **รวม** | **~3.3k** | | **~30 วัน** | **~72 วัน + spike Thai/webview** | GPUI ไม่รวมงานจัด style ให้เหมือนเดิม |

---

## 3. Shell: ฟีเจอร์ Electron แต่ละตัวเทียบกับ Tauri 2 / wry

เวอร์ชันที่อ้างอิง: **tauri 2.13.0** (ออก 2026-11-28, [releases](https://github.com/tauri-apps/tauri/releases)) และ **wry 0.58.2** (2026-11-26)
สถานะ: ✅ stable · 🧪 ต้องเปิด feature `unstable` · ⚠️ ใช้ได้บางแพลตฟอร์ม/บางเวอร์ชัน · ❌ ไม่มี (มีวิธีเลี่ยงให้)

| # | ฟีเจอร์ (Electron) | Tauri 2 / wry | macOS | Windows | สถานะ / วิธีเลี่ยง |
|---|---|---|---|---|---|
| 1 | แยก storage ถาวรต่อบัญชี (`persist:tt-<id>`) | `WebviewBuilder::profile_identifier([u8;16])` (ใหม่ใน 2.13.0, [PR #16054](https://github.com/tauri-apps/tauri/pull/16054) merge 2026-11-18) แทน `data_store_identifier` ที่ deprecated แล้ว ([WebviewBuilder](https://docs.rs/tauri/latest/tauri/webview/struct.WebviewBuilder.html)) · wry: `WebViewBuilderExtDarwin::with_data_store_identifier`, `WebViewBuilderExtWindows::with_profile_name` ([wry src/lib.rs](https://github.com/tauri-apps/wry/blob/dev/src/lib.rs)) | ⚠️ `WKWebsiteDataStore(forIdentifier:)` ต้อง **macOS ≥ 14** · `data_directory` ใช้ไม่ได้บน WKWebView ("replacement for data_directory not being available in WKWebView") | ✅ WebView2 named profile (Runtime ≥ 101) อยู่ใน data directory เดียวกัน | macOS < 14: ใช้ `incognito(true)` (nonPersistent store) แล้ว `set_cookie` คืนค่าจาก vault ทุกครั้งที่เปิดหน้าต่าง (**ยังไม่ยืนยัน**ว่า TikTok ยอมรับ) หรือกำหนดให้ขั้นต่ำเป็น macOS 14 · จัดการ profile ด้วย `AppHandle::fetch_profile_identifiers` / `remove_profile` · ใช้ UUIDv5 จาก account id เพื่อให้ identifier คงที่ |
| 2 | อ่าน cookie รวม HttpOnly (`ses.cookies.get`) | `Webview::cookies_for_url(url)` / `cookies()` "including HTTP-only and secure ones" ([Webview](https://docs.rs/tauri/latest/tauri/webview/struct.Webview.html)) · wry macOS อ่านผ่าน `WKHTTPCookieStore.getAllCookies` + `isHTTPOnly` (ซอร์ส `src/wkwebview/mod.rs`) | ✅ | ✅ แต่ **deadlock ถ้าเรียกจาก sync command/event handler** ต้องเรียกจาก async command หรือ thread แยก | ✅ · `delete_cookie`/`clear_all_browsing_data` ใช้แทน `cookies.remove`/`clearStorageData` |
| 3 | ดัก header `Cookie` ของ request จริง (`webRequest.onSendHeaders`) | ไม่มีใน Tauri (`on_web_resource_request` ทำงานเฉพาะโปรโตคอล `tauri` เท่านั้น) | ❌ WKWebView ไม่เปิดให้ดู request ของหน้า | ⚠️ native: `ICoreWebView2_2::add_WebResourceResponseReceived` ให้ request headers ที่ส่งจริง ([MS Learn](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_2)) ผ่าน `with_webview` → `controller()` | ใช้ cookie jar แทน (`cookies_for_url("https://www.tiktok.com")` ได้ `sessionid` + `multi_sids` ครบเพราะรวม HttpOnly) ซึ่งเป็นทาง fallback ที่ `main.js` มีอยู่แล้ว · URL `streamer_desktop` ที่เซ็นแล้วให้ init script ห่อ `fetch`/`XMLHttpRequest.open` ส่งกลับมา (query ที่หน้าเว็บเซ็นอยู่ใน URL ที่ JS เห็น **ยังไม่ยืนยัน**กับหน้าจริง) |
| 4 | Preload ฉีดสคริปต์ก่อนสคริปต์ของหน้า ทุก frame (ห่อ WebSocket/fetch) | `initialization_script_for_all_frames(js)` ([WebviewWindowBuilder](https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html)) · wry ใช้ `WKUserScript … AtDocumentStart, forMainFrameOnly` | ✅ document start ทุก frame | ✅ Windows "scripts are always added to subframes" | ✅ · สคริปต์รันใน **main world** เหมือน `contextIsolation:false` ตอนนี้ ห่อ `window.WebSocket` ได้ · wry ไม่มี API ให้ใช้ isolated world (`WKContentWorld`) แต่ไม่จำเป็นสำหรับงานนี้ |
| 5 | ส่งข้อมูลจากหน้า `tiktok.com` กลับมา (`ipcRenderer.send` ArrayBuffer) | Capability แบบ `"remote": {"urls": ["https://*.tiktok.com"]}` + `"webviews": ["keeper-*","hub-*"]` อนุญาตเฉพาะ command ที่ระบุ ([capabilities](https://v2.tauri.app/security/capabilities/)) · command รับพารามิเตอร์ `Webview` จึงรู้ label ว่ามาจากบัญชีไหน (แทน `wcToAccount`) | ✅ | ✅ | ✅ ข้อควรระวัง: สคริปต์ของ TikTok เองเรียก `window.__TAURI_INTERNALS__.invoke` ได้ด้วย จึงต้องให้ command นี้ทำได้แค่ "ส่งเฟรมเข้า" อย่างเดียว พร้อมจำกัดขนาด (8 MiB) และอัตรา ห้ามเปิด command อื่นให้ remote · ส่งไบต์เป็น base64 หรือ `Uint8Array` (Tauri 2 รองรับ raw payload) · ไม่แนะนำให้หน้า https ยิงมาที่ `http://127.0.0.1` เพราะติด mixed content/Private Network Access |
| 6 | Proxy ต่อบัญชี (`ses.setProxy`) | `proxy_url(Url)` (http/socks5) | ⚠️ ต้องเปิด feature `macos-proxy` และ **macOS ≥ 14** ตั้งค่าที่ data store (`proxyConfigurations`) จึงแยกตาม profile ได้ | ⚠️ wry ทำผ่าน `--proxy-server` ใน browser args ซึ่งเป็นค่าระดับ environment ("webviews with different browser args must also use different data directories") | Windows: บัญชีที่ใช้ proxy ต่างกันต้องใช้ **data directory แยก** (ไม่ใช่แค่ profile) จึงกินดิสก์/RAM มากขึ้น |
| 7 | พิมพ์ข้อความเป็น trusted input (`insertText` + `sendInputEvent` Enter) | **ไม่มีใน Tauri/wry** | ❌ → native: เอา `WKWebView` จาก `with_webview` แล้ว `makeFirstResponder` → เรียก `insertText:replacementRange:` (WKWebView เป็น `NSTextInputClient`) → สร้าง `NSEvent keyEventWithType:KeyDown keyCode:36` ส่งเข้า `keyDown:` ผ่าน `objc2-app-kit` (**ยังไม่ยืนยัน**ว่าทำงานตอนหน้าต่างซ่อนหรือไม่ได้เป็น key window) | ⚠️ native: `ICoreWebView2::CallDevToolsProtocolMethod("Input.insertText")` และ `"Input.dispatchKeyEvent"` ([CDP ใน WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/how-to/chromium-devtools-protocol), [CDP Input](https://chromedevtools.github.io/devtools-protocol/tot/Input/)) ใช้กลไกเดียวกับ Electron จึงไม่ต้องมี focus | ทางสำรองด้วย JS ล้วน: `document.execCommand('insertText')` สร้าง `beforeinput`/`input` (ผมเชื่อว่า `isTrusted=true` เพราะ UA เป็นผู้ยิง แต่ **ยังไม่ยืนยัน**) ส่วน Enter สร้างจาก JS ให้เป็น trusted ไม่ได้ **นี่คือ blocker อันดับ 1 ต้อง spike ก่อน** |
| 8 | `debugger` CDP `Network.getResponseBody` (LIVE Producer, GMV, นำเข้าสินค้า) | ไม่มีใน Tauri | ❌ WKWebView ไม่มี CDP → ให้ init script ห่อ `fetch`/`XHR` แล้วส่ง body ของ URL ที่ตรงเงื่อนไข (`insights/…/core/stats`, `pc_product_set`, JSON ที่มี `rtmp://`) กลับผ่าน command ข้อ 5 | ✅ native: `CallDevToolsProtocolMethod` + `GetDevToolsProtocolEventReceiver("Network.loadingFinished")` หรือ `WebResourceResponseReceived` → `Response.GetContent` | ใช้วิธีห่อด้วย JS กับทั้งสองแพลตฟอร์มเพื่อให้โค้ดชุดเดียว ส่วน Windows ใช้ CDP เป็นทางสำรอง · LIVE Producer ยังอ่าน DOM ด้วย `eval` ได้เหมือนเดิม |
| 9 | `executeJavaScript` ที่ต้องได้ค่ากลับ | `Webview::eval` ไม่คืนค่า · wry `evaluate_script_with_callback` คืน JSON ("Exception is ignored … Windows WebView2 before 121.0.2277.86") ([WebView](https://docs.rs/wry/latest/wry/struct.WebView.html)) | ✅ | ✅ | ใน Tauri ให้สคริปต์ `invoke` ผลกลับมาเอง (ต้องเปิด capability ให้ command `eval_result`) หรือใช้ `with_webview` เรียก `evaluateJavaScript:completionHandler:` / `ExecuteScript` · ห่อ `try/catch` คืนเป็น `{ok,msg}` เหมือนโค้ดเดิม |
| 10 | หลาย webview ในหน้าต่างเดียว (monitor wall) | `Window::builder` + `Window::add_child` 🧪 **ต้องเปิด feature `unstable`** ([Window](https://docs.rs/tauri/latest/tauri/window/struct.Window.html)) · `set_bounds`/`set_auto_resize`/`set_zoom` | 🧪 ✅ (`set_zoom` macOS 11+) | 🧪 ✅ แต่ `add_child` **deadlock ถ้าเรียกจาก sync command** | ใช้ได้ (unstable หมายถึง API อาจเปลี่ยน ไม่ใช่ใช้ไม่ได้) · แถบหัวไทล์ไม่ต้องเป็น `data:` webview อีกต่อไป ให้ main UI (Leptos) แสดงปุ่มแทน หรือทำเป็น webview `tauri://` ขนาดเล็ก · ทางเลือกที่ไม่ใช้ unstable คือเปิดหน้าต่างละช่อง |
| 11 | ปิดเสียง (`setAudioMuted`) | ไม่มี | ❌ WKWebView ไม่มี public API ปิดเสียงทั้งหน้า → init script บังคับ `HTMLMediaElement.muted=true` ทุกตัว (**ยังไม่ยืนยัน**ว่าครอบ WebAudio ด้วย) | ✅ native `ICoreWebView2_8::put_IsMuted` (**ยังไม่ยืนยัน**ใน wry) | |
| 12 | หน้าต่างซ่อนห้ามหน่วงเวลา (`backgroundThrottling:false`) | `background_throttling(BackgroundThrottlingPolicy::Disabled)` | ⚠️ macOS ≥ 14 | ❌ "Unsupported. Workarounds like a pending WebLock transaction might suffice." | Windows: วางหน้าต่างนอกจอแต่ไม่ซ่อน หรือให้ init script ถือ WebLock ค้างไว้ (**ยังไม่ยืนยัน**) · กระทบ hub/keeper ที่ต้องพิมพ์ตามเวลา |
| 13 | `setWindowOpenHandler` (popup ล็อกอิน Google/Facebook/Apple ใน storage เดียวกัน) | `on_new_window` → `NewWindowResponse::Allow/Create{window}/Deny` ([NewWindowResponse](https://docs.rs/tauri/latest/tauri/webview/enum.NewWindowResponse.html)) | ⚠️ `Create` ต้องใช้ "same webview configuration as the caller" (`NewWindowFeatures::webview_configuration`) | ⚠️ ต้องใช้ environment เดียวกัน (`with_environment`) | ✅ ถ้าใช้ `Allow` จะได้ `window.opener` ครบ แต่ต้องตรวจว่ายังอยู่ใน profile เดียวกัน (**ยังไม่ยืนยัน**) |
| 14 | `will-navigate` กันออกนอก tiktok.com | `on_navigation(|url| bool)` | ✅ | ✅ | ✅ |
| 15 | ล็อกชื่อหน้าต่าง (`page-title-updated`) | `on_document_title_changed` (Tauri ไม่เปลี่ยนชื่อหน้าต่างตาม `<title>` เอง) | ✅ | ✅ | ✅ |
| 16 | User-Agent (`userAgentFallback`/`setUserAgent`) | `user_agent(&str)` | ✅ | ✅ (Runtime ≥ 86) | UA จะเปลี่ยนจาก "Electron/33" เป็นของ WebKit/Edge ซึ่งไม่เป็นปัญหา เพราะ backend เก็บ UA ที่หน้าต่างล็อกอินใช้จริงคู่กับ cookie อยู่แล้ว ห้ามปลอมเป็น Chrome (ตามคอมเมนต์เดิมใน `main.js`) |
| 17 | หน้าต่าง renderer ตาย (`render-process-gone`) | wry macOS `with_on_web_content_process_terminate_handler` · Windows `ProcessFailed` (native) | ✅ (wry) | ⚠️ native | |
| 18 | ถามก่อนปิดตอนมีไลฟ์ (`close` + `showMessageBoxSync`) | `WindowEvent::CloseRequested { api }` → `api.prevent_close()` ([CloseRequestApi](https://docs.rs/tauri/latest/tauri/struct.CloseRequestApi.html)) + `RunEvent::ExitRequested` → `prevent_exit()` · dialog: `MessageDialogButtons::OkCancelCustom("ยกเลิก","ปิดแอปและหยุดไลฟ์ทั้งหมด")` ([plugin-dialog 2.9.0](https://docs.rs/tauri-plugin-dialog/latest/tauri_plugin_dialog/enum.MessageDialogButtons.html)) | ✅ | ✅ | ✅ dialog ทำแบบ async: กัน close ไว้ก่อน ถาม แล้วค่อย `destroy()` |
| 19 | กันเครื่อง sleep (`prevent-app-suspension`) | crate **`keepawake` 0.6.1** `Builder::idle(true)` → macOS `IOPMAssertionCreateWithName(PreventUserIdleSystemSleep)`, Windows `SetThreadExecutionState(ES_SYSTEM_REQUIRED)` ปล่อยเมื่อ drop ([keepawake-rs](https://github.com/segevfiner/keepawake-rs)) | ✅ | ✅ | ✅ ถือ guard ไว้ใน state ขณะ `liveCount > 0` |
| 20 | เลือกไฟล์ (`showOpenDialog`) | `tauri-plugin-dialog` `FileDialogBuilder::add_filter("วิดีโอ",["mp4"]).pick_files(cb)` ("not a blocking operation" ใช้บน main thread ได้) · `blocking_pick_files` ห้ามใช้บน main thread ([FileDialogBuilder](https://docs.rs/tauri-plugin-dialog/latest/tauri_plugin_dialog/struct.FileDialogBuilder.html)) | ✅ | ✅ | ✅ |
| 21 | เปิดโฟลเดอร์ / ลิงก์ภายนอก (`shell.openPath/openExternal`) | `tauri-plugin-opener` 2.7.3 (`open_path`, `open_url`, `reveal_item_in_dir`) | ✅ | ✅ | ✅ (ชื่อเมธอดตามที่รู้จัก **ยังไม่ยืนยัน**กับ docs รุ่นนี้) |
| 22 | ถ่ายภาพหน้าต่างเป็น PNG (`capturePage`) | ไม่มีใน Tauri | ❌ → `with_webview`: `WKWebView takeSnapshotWithConfiguration:completionHandler:` → `NSBitmapImageRep` PNG ([Apple](https://developer.apple.com/documentation/webkit/wkwebview/takesnapshot(with:completionhandler:))) | ❌ → `ICoreWebView2::CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, stream)` ([MS Learn](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2#capturepreview)) | ประมาณ 1–2 วัน · หน้าต่างที่ซ่อนอยู่อาจได้ภาพว่าง (Electron ใช้ `paintWhenInitiallyHidden`) ให้วางหน้าต่างนอกจอแทนการซ่อน (**ยังไม่ยืนยัน**) |
| 23 | IPC ของ UI หลัก (`contextBridge` 11 ฟังก์ชัน) | `#[tauri::command]` + `invoke` (Leptos เรียกผ่าน `wasm-bindgen` กับ `window.__TAURI__` เมื่อเปิด `withGlobalTauri`) | ✅ | ✅ | ✅ ช่วงเปลี่ยนผ่านที่ยังใช้ React ให้ init script สร้าง `window.phang = {…invoke…}` แทน preload ทำให้ไม่ต้องแก้ UI |
| 24 | spawn backend + อ่าน `LISTEN <port>` | ไม่ต้องทำแล้ว backend รันใน process เดียวกัน (ข้อ 4) | | | |

**ตำแหน่งข้อมูลของแอป**: Tauri `app_data_dir()` คือ `~/Library/Application Support/<bundle identifier>` ไม่ใช่ชื่อแอป ([PathResolver](https://docs.rs/tauri/latest/tauri/path/struct.PathResolver.html)) ถ้าจะใช้ data เดิม ต้องระบุ path `dirs::data_dir()/ผังไลฟ์/data` เอง (Windows คือ `%APPDATA%\ผังไลฟ์\data`) หรือใช้ `app > appDirectoriesOverride` (มีกล่าวไว้ใน docs, **ยังไม่ยืนยัน**รูปแบบ) และยังรองรับ `PHANGLIVE_DATA` เหมือนเดิม

---

## 4. Backend crates

### 4.1 HTTP server: **axum 0.8** (+ `tower-http`)
- มี route แบบ path param ตรงกับ Go ServeMux 1.22 (`/api/accounts/{id}`) ทำให้ย้ายตารางเส้นทางได้ทีละบรรทัด
- `tower_http::services::ServeFile`/`ServeDir` รองรับ Range (แทน `http.ServeFile` สำหรับ `<video>`) และ fallback SPA (`index.html`)
- middleware: ตรวจ Host (เทียบกับ `guard()` ใน `main.go`) และ**ควรเพิ่ม token ต่อการเปิดแอป** (header/cookie) เพราะตอนนี้โปรแกรมอื่นในเครื่องเรียก API ได้ ซึ่งรวมการตั้ง stream key/ cookie
- ตัวเลือกอื่น (`actix-web`, `poem`) ไม่ได้มีข้อดีที่ต่างกันสำหรับงานนี้ ส่วน axum เป็นของทีม tokio

### 4.2 SQLite: **rusqlite 0.43 + feature `bundled`** (ไม่ใช้ sqlx)
- `modernc.org/sqlite` คือ SQLite ตัวจริงที่แปลงจาก C เป็น Go (ฝัง 3.54.1) จึงเขียนไฟล์รูปแบบมาตรฐาน SQLite 3 และ WAL ปกติ rusqlite ที่ bundle 3.55.0 (ตาม `libsqlite3-sys/upgrade.sh` บน master, ตัวเลขของ release 0.43 **ยังไม่ยืนยัน**) อ่านไฟล์ที่ SQLite รุ่นเก่ากว่าเขียนไว้ได้ (backward compatible, [sqlite.org/fileformat2](https://www.sqlite.org/fileformat2.html))
- ตั้งค่าให้ตรงกับ Go: `PRAGMA foreign_keys=ON; journal_mode=WAL; busy_timeout=5000` · **ใช้ connection เดียว** (`Mutex<Connection>` หรือ `tokio-rusqlite`) ให้ตรงกับ `SetMaxOpenConns(1)`
- migration: รัน `CREATE TABLE IF NOT EXISTS` + `ALTER TABLE … ADD COLUMN` ชุดเดิมตามลำดับเดิม และข้าม error "duplicate column" เหมือน Go ห้ามเปลี่ยนชื่อคอลัมน์หรือรูปแบบข้อมูล (เวลาเป็น TEXT RFC3339 แบบ `2006-01-02T15:04:05Z` → `chrono::SecondsFormat::Secs, true`, id เป็น hex 24 ตัว)
- ห้าม Go กับ Rust เปิดไฟล์ DB เดียวกันพร้อมกัน (ระบบล็อก/`-shm` ของ modernc เป็นการแปลงอัตโนมัติจาก C **ยังไม่ยืนยัน**ว่าทำงานร่วมกับ C SQLite ข้าม process ได้) ตอนสลับให้ปิดแอปเดิมก่อน แล้ว `PRAGMA wal_checkpoint(TRUNCATE)` ตอนปิด
- sqlx ไม่เหมาะ เพราะ async pool และ macro ตรวจ query ตอน compile ไม่ได้ช่วยงานที่ใช้ connection เดียวกับ SQL ที่ประกอบขึ้นตอนรัน

### 4.3 Vault (`cookie.go`) ให้ไบต์ตรงกับ Go
รูปแบบจริง (อ่านจาก `openVault`/`seal`/`open`):
- ไฟล์ key: `<dataDir>/vault.key` เป็น **ไบต์ดิบ 32 ไบต์** (ไม่ได้ encode) สิทธิ์ `0600` · ถ้าไม่มีไฟล์ **หรือยาวไม่ใช่ 32** Go จะสุ่ม key ใหม่**เขียนทับ** (ความลับเดิมหายทั้งหมดโดยไม่มีอะไรเตือน ฝั่ง Rust ควรปฏิเสธที่จะเขียนทับไฟล์ที่มีอยู่แล้ว)
- cipher: **AES-256-GCM** (`cipher.NewGCM`, nonce 12 ไบต์, tag 16 ไบต์) ไม่มี AAD
- ciphertext ที่เก็บ: `base64.StdEncoding( nonce(12) ‖ ciphertext ‖ tag(16) )` (มี padding `=`) · plaintext ว่างจะเก็บเป็น `""` · ถ้าถอดไม่ผ่านจะคืน `""` โดยไม่แจ้ง error
- ใช้กับ: `accounts.cookie_enc`, `accounts.stream_key_enc`, settings `ai_key` (และค่าลับอื่นใน settings เช่น token ของ Telegram ต้องตรวจตอน port)
- Rust: `aes-gcm` 0.11 (`Aes256Gcm`, `encrypt(nonce, plain)` คืน `ciphertext‖tag` เหมือน Go `Seal`) + `base64` 0.22 `engine::general_purpose::STANDARD` + `rand`/`getrandom` สำหรับ nonce
- เทสต์: ให้ Go เข้ารหัสด้วย key ตายตัวแล้ว Rust ถอด และทำกลับทาง (fixture อยู่ใน repo ห้ามใช้ `vault.key` จริง)

### 4.4 ffmpeg supervision (`stream.go`, `media.go`)
- `tokio::process::Command` + `kill_on_drop(true)` (ช่วยแค่ best effort, [tokio docs](https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop))
- หยุดแบบเดิม: เขียน `"q"` ลง stdin → รอ `stopGraceSeconds` → `start_kill()`
- macOS: `process_group(0)` ([std CommandExt](https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html#tymethod.process_group)) แล้วใช้ `killpg` ตอนปิดแอป เพื่อเก็บ ffmpeg กำพร้า (เคยเป็นบั๊กที่แก้ไปแล้ว ดู memory 2026-11-05)
- Windows: `creation_flags(CREATE_NO_WINDOW)` กันหน้าต่าง console เด้ง + **Job Object** `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (crate `windows` หรือ `win32job`) ให้ ffmpeg ตายตามแอป · หาที่อยู่ ffmpeg ด้วย `which` และตำแหน่งบน Windows (ตอนนี้ `ffmpegCandidates` มีแค่ path ของ macOS)
- อ่าน `-progress pipe:1` (`out_time_us`) และ stderr 20 บรรทัดท้ายด้วย `BufReader::lines()` · backoff 1→2→4→…→30 วินาที สูงสุด 8 ครั้ง, recover-after 10 วิ, startup grace 3 วิ (ค่าคงที่ตาม MECHANICS.md) · ตัว silence watcher เป็น process ที่สอง
- `buildPushArgs`, `restartDelay`, `onProgress` เป็นฟังก์ชันที่ไม่มี side effect จึงทำ table test เทียบผลกับ Go ได้ตรงตัว

### 4.5 HTTP client: **reqwest 0.13** (`rustls-tls`, `gzip`, `socks`, `json`)
- `cookieGET`: `redirect::Policy::custom` จำกัด 5 ครั้ง, ต้องได้ `final URL` (`Response::url()`), timeout 15 วิ, จำกัด body 4 MiB, `Accept-Encoding: gzip` (ให้ reqwest ถอดเอง แต่ต้องไม่ใส่ header ซ้ำ), proxy ต่อบัญชี (`Proxy::all`) → สร้าง client ต่อ proxy แล้ว cache ไว้
- Telegram (`application/x-www-form-urlencoded`), AI แบบ OpenAI-compatible `/chat/completions` (JSON) · ใช้ client เดียวกัน
- ห้ามส่ง cookie ไปนอก `https://*.tiktok.com` (`allowedHost`) ต้องคงไว้

### 4.6 อื่นๆ
- `regex` (syntax เดียวกับ RE2 ของ Go รวม `(?is)`) · `serde`/`serde_json` (เทียบ JSON แบบ semantic ไม่สนลำดับ key; map ใช้ `BTreeMap` ถ้าต้องการลำดับเหมือน Go) · `zip` (diagnostics.zip) · `flate2` (gunzip เฟรมแชท) · `prost` (protobuf) · `chrono` · `hex`/`rand` (`newID` 12 ไบต์ → hex) · `unicode-segmentation` (นับความยาวตาม rune ให้ตรงกับ `utf8.RuneCountInString`: ใช้ `.chars().count()` ไม่ใช่ grapheme) · `tracing`

---

## 5. สถาปัตยกรรม: in-process + ยังมี HTTP บน 127.0.0.1

**แนะนำ**: แอปเป็น binary เดียว ใน `setup()` ของ Tauri รัน axum บน `tokio` (runtime ของ Tauri) ที่ `127.0.0.1:0` แล้วส่ง port ให้หน้าต่างหลัก โหลด UI จาก `http://127.0.0.1:<port>/` เหมือนตอนนี้

เหตุผล:
1. **ใช้ API เดิมเป็นสัญญาระหว่างทีมได้**: backend Rust ไปแทน Go ได้โดยไม่แตะ Electron/React (เฟส 1) และ golden test เทียบ Go กับ Rust ผ่าน HTTP ได้ตรงๆ
2. **`<video src="/api/videos/x/file">` และรูป** ใช้ Range ของ HTTP ได้เลย ส่วน asset/custom protocol ของ Tauri ต้องจัดการ Range เองในบางแพลตฟอร์ม
3. keeper ไม่ต้องเรียก HTTP อีกแล้ว: command ฝั่ง Rust เรียกฟังก์ชันของ backend ได้ตรง (`state.keeper.ingest(...)`) แทนวง `api.get('/api/keeper/state')` ทุก 3 วิ
4. ภายหลังถ้าอยากตัด HTTP ออก ก็ย้าย handler ไปเป็น `#[tauri::command]` ได้ เพราะ logic อยู่ใน crate `phang-core` ที่ไม่ผูกกับ axum

สิ่งที่ต้องทำเพิ่ม: capability `remote` ให้ origin `http://127.0.0.1:<port>` เรียกเฉพาะ command ของ bridge (port สุ่มทุกครั้ง จึงเพิ่ม capability ตอนรันด้วย `Manager::add_capability` **ยังไม่ยืนยัน**ว่ารองรับ pattern ที่มี port) และใส่ token ป้องกัน API ตามข้อ 4.1

ทางเลือกที่ไม่แนะนำ: (ก) ให้ backend เป็น sidecar process เหมือนตอนนี้ ซึ่งยังต้องจัดการ process ซ้อนและ ffmpeg กำพร้า (ข) ใช้ IPC ล้วนตั้งแต่วันแรก ซึ่งต้องแก้ทุกจุดของ UI และ golden test ใช้ไม่ได้

โครง crate ที่เสนอ:
```
crates/phang-types   # DTO serde ใช้ร่วม backend + Leptos
crates/phang-core    # db, vault, cookie, media, stream, features, replyhub, promo (ไม่มี axum)
crates/phang-http    # axum router → phang-core
crates/phang-webcast # prost decoder ของเฟรมแชท
crates/phang-shell   # Tauri app: windows, keeper/hub/monitor, bridge commands, native typing
crates/phang-ui      # Leptos CSR (wasm32)
tests/golden         # ตัวเทียบ Go vs Rust
```

---

## 6. แผนย้ายแบบเป็นเฟส (แอปต้องใช้ได้ทุกเฟส)

### ข้อเท็จจริงเรื่องความเข้ากันของข้อมูล
- **DB, vault.key, ไฟล์ในคลังวิดีโอ, overlay**: อยู่ใน `~/Library/Application Support/ผังไลฟ์/data` (Electron `userData` + `/data`, ดู `startBackend()`) ใช้ต่อได้ 100% ถ้า Rust อ่าน path เดิมและรูปแบบเดิม
- **Cookie ของหน้าต่าง TikTok (ต้องล็อกอินใหม่)**: Electron เก็บ partition `persist:` ไว้ใต้ `userData/Partitions/<name>` เป็นฐานข้อมูล cookie ของ Chromium ([Electron session](https://www.electronjs.org/docs/latest/api/session)) ส่วน Tauri macOS ใช้ `WKWebsiteDataStore` ของ WebKit (คนละ engine อ่านกันไม่ได้) และ Windows ใช้ user data folder ของ WebView2 ใต้ `%LOCALAPPDATA%\<identifier>` (คนละโฟลเดอร์ และ cookie ของ Chromium เข้ารหัสด้วย key ของ profile นั้น) **จึงเกือบแน่นอนว่าทุกบัญชีต้องกด "เข้าสู่ระบบ TikTok" ใหม่ 1 ครั้ง** (ข้อสรุปจากสถาปัตยกรรม ยังไม่ได้ลองย้ายจริง)
  - สิ่งที่ไม่หาย: cookie header ที่ backend เข้ารหัสเก็บใน `accounts.cookie_enc` ยังใช้กับ `cookieGET` (ตรวจบัญชี, หา room id) ได้ต่อ คนที่ต้องล็อกอินใหม่มีแค่ฟีเจอร์ที่ใช้หน้าเว็บ (keeper ตอบ/ปักหมุด, GMV, นำเข้าสินค้า, hub, monitor, LIVE Producer)
  - ทางเลือกแบบทดลอง: เอา cookie จาก vault ไปใส่ profile ใหม่ด้วย `set_cookie` (`.tiktok.com`, Secure, HttpOnly สำหรับ `sessionid`) แต่ vault เก็บแค่ name=value ไม่มี attribute และ TikTok อาจผูก session กับ localStorage/device id ด้วย (**ยังไม่ยืนยัน** อย่าตั้งเป็นแผนหลัก)
- โฟลเดอร์ `Partitions/` เดิมเก็บไว้ก่อน ลบหลังผู้ใช้ยืนยันว่าล็อกอินใหม่ครบแล้ว

### เฟส 0: spike + สร้างตัวทดสอบ (1–2 สัปดาห์, ทำก่อนสัญญาเรื่องเวลา)
1. **พิมพ์แบบ trusted (blocker 1)**: หน้า HTML ในเครื่องที่มี `contenteditable` และบันทึก `isTrusted` ของ `beforeinput/input/keydown` ลองบน WKWebView (หน้าต่างแสดง/ซ่อน/นอกจอ) และ WebView2 (CDP `Input.*`) **ไม่ต้องใช้ TikTok**
2. **init script + IPC จาก remote**: หน้า https ทดสอบ (เช่น `https://localhost` ที่ใช้ cert self-signed หรือ origin ทดสอบ) ที่เปิด WebSocket ไปหา server ในเครื่องซึ่งส่งเฟรม protobuf สังเคราะห์ ตรวจว่าห่อได้ก่อนสคริปต์ของหน้า และ frame ย่อยได้ด้วย
3. **profile + cookie HttpOnly** บน macOS 14+/Windows: ตั้ง cookie HttpOnly จาก server ทดสอบ แล้วอ่านด้วย `cookies_for_url`
4. **Leptos + ภาษาไทย**: port `Settings.tsx` + `ui.tsx` ให้ครบ วัดขนาด WASM และเวลา build
5. **rusqlite เปิด DB ที่ modernc สร้าง**: ให้ backend Go เดิมสร้าง DB ทดสอบใน temp dir แล้ว Rust เปิดอ่าน/เขียน แล้วให้ Go เปิดกลับ **ห้ามใช้ไฟล์จริงของผู้ใช้** ถ้าจะลองกับข้อมูลจริง ให้ผู้ใช้ copy มาให้เอง
6. **golden harness** (ข้อ 6.3)

### เฟส 1: backend Rust แทน Go แบบไม่แก้ shell (Electron + React เหมือนเดิม)
- build `bin/phanglive-backend` จาก Rust ที่รับ flag เดิม (`-data`, `-web`, `-port`) และพิมพ์ `LISTEN <port>` เหมือนเดิม (ตรงกับ `startBackend()`) แล้ว Electron จะใช้ได้ทันที
- ปล่อยเมื่อ golden test ผ่านครบทุก route + port เทสต์ Go ครบ
- rollback: เปลี่ยนไบนารีกลับเป็นตัว Go (DB รูปแบบเดิมจึงไม่มี migration ทางเดียว)

### เฟส 2: Tauri แทน Electron (React UI ยังเป็นตัวเดิมชั่วคราว)
- backend เป็น crate ที่รันใน process เดียวกับแอป · หน้าต่างหลักโหลด `http://127.0.0.1:<port>/` · init script สร้าง `window.phang` ที่เรียก `invoke` จึงไม่ต้องแก้ React
- port login, LIVE Producer, keeper/GMV/นำเข้าสินค้า, hub, monitor, power guard, close guard, screenshot
- ผู้ใช้ต้องล็อกอิน TikTok ใหม่ทุกบัญชี (ทำหน้าจอแจ้งตอนเปิดครั้งแรก)
- ลบ `electron/`, `tiktok-live-connector`, `node_modules` ฝั่ง runtime

### เฟส 3: Leptos UI แทน React
- backend เสิร์ฟ UI ทั้งสองชุดพร้อมกัน (`/` = React, `/v2/` = Leptos) มีสวิตช์ในหน้าตั้งค่า/ตัวแปร `PHANGLIVE_UI` port ทีละหน้าได้ เพราะใช้ API ชุดเดียวกัน
- เมื่อครบทุกหน้า ให้ `/` เป็น Leptos แล้วลบ `web/`, `package.json`, Vite

### เฟส 4: เก็บงาน
- Windows: ติดตั้ง WebView2 bootstrapper, หา ffmpeg, Job Object, ทดสอบ proxy ต่อ data directory
- macOS: sign + notarize, กำหนด `LSMinimumSystemVersion` = 14.0 (ถ้าเลือกตามข้อ 3 แถว 1)
- อาจย้าย HTTP ไปเป็น command (ไม่บังคับ)

### 6.1 แบ่งโมดูลให้หลายคนทำพร้อมกัน

| # | โมดูล | จาก | ขึ้นกับ | วัน-คน | วิธีทดสอบ |
|---|---|---|---|---|---|
| M1 | core: เปิด DB, schema/migration, settings, audit, `newID`/`nowISO`, Host guard + token | `db.go`, `main.go` | – | 3 | DB เปล่า + DB ที่ Go สร้าง → เทียบ `sqlite3 .schema` · เทียบ dump หลังรันชุดคำสั่งเดียวกัน |
| M2 | vault + cookie parsing/judge/profile | `cookie.go` | M1 | 4 | vector ข้ามภาษา Go↔Rust · table test ของ `extractCookieHeader` (cURL, `Cookie:`), `uidFromCookie`, `judgeProfile` ด้วย JSON fixture · HTTP mock (`wiremock`) แทน TikTok |
| M3 | API บัญชี/วิดีโอ/playlist/cue/session/history | `api.go` | M1, M2 | 8 | golden HTTP |
| M4 | media + stream supervisor | `media.go`, `stream.go` | M1 | 8 | table test `buildPushArgs`/`restartDelay`/`onProgress` · integration ด้วย ffmpeg จริงที่ `targetMode=test` (เขียน .flv ลงไฟล์) · ฆ่า ffmpeg กลางทางแล้วตรวจ backoff · ตรวจว่าไม่มี process กำพร้า |
| M5 | features: options, overlay, products, telegram, AI, diagnostics, room/keeper endpoints | `features.go` | M1–M3 | 10 | golden HTTP · mock Telegram/OpenAI · เทียบรายชื่อไฟล์ใน zip |
| M6 | reply hub + promo | `replyhub.go`, `promo.go` | M1 | 6 | **port 9 test จาก `replyhub_test.go` ตรงตัว** (ข้อความไทยเดิม) + golden HTTP |
| M7 | webcast decoder | `keeper.js` (ส่วน tlc) | – | 3 | fixture protobuf ที่สร้างเอง (encode ด้วย prost เทียบกับ decode ของ tlc ในเฟส 0) · gzip/ไม่ gzip · เฟรม 8 MiB |
| M8 | shell: Tauri app, bridge 11 คำสั่ง, login, LIVE Producer, dialogs, power, close guard, screenshot | `main.js`, `preload.js` | spike เฟส 0 | 8 | ทดสอบ e2e ด้วย `tauri-driver` (WebDriver) กับหน้าทดสอบในเครื่อง · โหมด `--screenshot` ต้องได้ PNG |
| M9 | keeper / hub / monitor: init script, ingest, ส่ง fetch ในหน้า, **native typing mac+win**, GMV/นำเข้าสินค้าแบบห่อ fetch, multiwebview | `keeper.js`, `monitor.js`, `preload-webcast.js` | M7, M8 | 12 | หน้าเว็บจำลองในเครื่อง (WebSocket + `/webcast/im/fetch/` ปลอม + กล่อง contenteditable ที่บันทึก `isTrusted`) · ทดสอบกับ TikTok จริงให้ผู้ใช้ทำเองกับไลฟ์ของร้านเท่านั้น |
| M10 | Leptos UI | `web/src/**` | `phang-types` | 30 | `wasm-bindgen-test` ของ component · Playwright/WebDriver เทียบภาพกับ React เดิมทีละหน้า (ทั้งสองชุดเรียก backend เดียวกัน) |
| M11 | golden harness + CI | – | – | 4 | ดู 6.3 |
| M12 | packaging/sign/notarize, WebView2, ffmpeg บน Windows | `package.json` | M8 | 4 | ติดตั้งบนเครื่องสะอาด macOS 14/15, Windows 10/11 |
| | **รวม** | | | **~100** | |

M1, M2, M4, M6, M7, M10 (ใช้ API ของ Go เป็นเป้าระหว่างทาง) และ M11 เริ่มพร้อมกันได้ตั้งแต่วันแรก M3/M5 เริ่มหลัง M1 มีโครงแล้ว M8/M9 เริ่มหลัง spike เฟส 0

### 6.2 กติกาข้อมูลจริง
- ทุกเทสต์ใช้ data dir ชั่วคราว (`PHANGLIVE_DATA`) และ vault.key ของ fixture เท่านั้น (ตามข้อห้ามเดิมในโปรเจกต์)
- เพิ่ม `PRAGMA user_version` เป็นตัวบอกรุ่น schema **หลัง**ยกเลิกตัว Go แล้วเท่านั้น ระหว่างทางห้ามเปลี่ยน schema เพื่อให้ rollback ได้

### 6.3 Golden test (Go เทียบ Rust)
1. สร้าง data dir ตั้งต้นที่เหมือนกันสองชุด (fixture: วิดีโอ mp4 สั้นที่สร้างด้วย ffmpeg `testsrc`, vault.key ตายตัว)
2. รัน Go และ Rust ด้วย `-port 0` แต่ละตัว
3. เล่นลำดับ request ชุดเดียวกัน (ไฟล์ YAML/JSON: method, path, body) แล้วเก็บ response
4. normalize: id hex สุ่ม → map ตามลำดับที่ปรากฏ, เวลา → `<ts>`, ค่าที่เข้ารหัส → ถอดด้วย key fixture แล้วเทียบ plaintext
5. เทียบ status, `Content-Type`, JSON แบบ semantic และเทียบ `sqlite3 .dump` ของทั้งสองชุดหลังจบ
6. route ที่เรียกภายนอก (verify cookie, Telegram, AI, room lookup) ชี้ไปที่ mock server ด้วยตัวแปรสภาพแวดล้อมสำหรับทดสอบ (ต้องเพิ่ม hook ทั้งฝั่ง Go และ Rust)

---

## 7. ความเสี่ยงและ blocker (เรียงตามความรุนแรง)

1. **พิมพ์คอมเมนต์แบบ trusted ไม่มี API ข้ามแพลตฟอร์ม** (Electron `insertText`/`sendInputEvent`) → ต้องใช้ native ของ AppKit/CDP ของ WebView2 ถ้า WKWebView ไม่รับ input ตอนหน้าต่างซ่อน ฟีเจอร์ "คอมเมนต์อัตโนมัติ" บน macOS จะต้องเปิดหน้าต่างค้างไว้ (นอกจอ) · ฟีเจอร์นี้ยังไม่เคยลองกับไลฟ์จริงแม้ในเวอร์ชัน Electron (ตาม memory 2026-12-08) จึงเสี่ยงสองชั้น
2. **ไม่มี CDP/webRequest บน macOS** → GMV, นำเข้าสินค้า, LIVE Producer และการจับ URL `streamer_desktop` ต้องเปลี่ยนไปห่อ fetch/XHR ด้วย JS ซึ่งอาจพลาด request ที่ยิงจาก Worker/ServiceWorker หรือก่อน init script ทำงาน (**ยังไม่ยืนยัน**)
3. **ต้องใช้ macOS 14+** สำหรับ profile แยกต่อบัญชี, proxy ของ webview และ background throttling · ถ้าผู้ใช้มีเครื่องที่ต่ำกว่านี้ (เครื่องที่ใช้พัฒนาตอนนี้เป็น Darwin 23.5 = macOS 14.5 ซึ่งผ่าน) ต้องใช้วิธีเลี่ยง incognito + คืน cookie ซึ่งยังไม่ยืนยัน
4. **Windows: proxy ต่างกันต้องแยก data directory, ห้าม background throttling ไม่ได้, deadlock ถ้าเรียก cookies/add_child จาก sync handler** ต้องออกแบบให้ทุกอย่างที่แตะ webview เป็น async ตั้งแต่ต้น
5. **ต้องล็อกอิน TikTok ใหม่ทุกบัญชี** หลังเปลี่ยนเป็น Tauri (เฟส 2) และ TikTok อาจมองว่าเป็นอุปกรณ์ใหม่ (UA/engine เปลี่ยน)
6. **License ของ schema แชท** (AGPL-3.0 ตั้งแต่ 2026-07-11) → ใช้ฉบับ MIT ก่อนวันนั้นหรือเขียน `.proto` เท่าที่ใช้เอง
7. **multiwebview ยังอยู่หลัง `unstable`** → API อาจเปลี่ยนในรุ่นย่อยของ Tauri ให้ pin รุ่น minor (`tauri = "~2.13"`) และมีทางสำรองเป็นหน้าต่างละช่อง
8. **ผลลัพธ์ JSON ไม่ตรงกับ Go ในรายละเอียด** (ลำดับ key, `null` vs `[]`, รูปแบบเวลา, จำนวนตัวอักษรที่นับเป็น rune) → ใช้ golden test เป็นตัวจับ
9. **Vault เขียน key ทับเองเมื่อไฟล์เสีย** (พฤติกรรมของ Go) → ฝั่ง Rust ให้หยุดและแจ้ง แทนการสร้างใหม่เงียบๆ
10. **ทักษะทีม**: Leptos/WASM + objc2/windows-rs FFI ต้องมีคนที่ถนัด FFI อย่างน้อย 1 คนสำหรับ M8/M9
11. (ถ้าเลือก GPUI แทน Leptos) ตัดบรรทัดไทยไม่ตามคำ, API ที่เปลี่ยนทุกสัปดาห์, webview integration ที่ยัง experimental และงาน UI ประมาณ 2.4 เท่า

**ขอบเขตที่ต้องคงไว้ระหว่าง port** (จากการตัดสินใจเดิมของโปรเจกต์): บัญชีกลางตอบเฉพาะไลฟ์ของร้านเอง · ไม่ปลอม UA เป็น Chrome · ไม่เรียก API ภายในของ TikTok เพื่อเปิดห้อง · ไม่ทำข้อความที่แกล้งเป็นลูกค้า

---

## 8. แหล่งอ้างอิง (เข้าถึงเมื่อ 2026-12-08)

- wry 0.58.2: https://docs.rs/wry/latest/wry/struct.WebViewBuilder.html · https://docs.rs/wry/latest/wry/struct.WebView.html · ซอร์ส https://github.com/tauri-apps/wry/blob/dev/src/lib.rs , `src/wkwebview/mod.rs`, `src/webview2/mod.rs`
- tauri 2.13.0: https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html · https://docs.rs/tauri/latest/tauri/webview/struct.WebviewBuilder.html · https://docs.rs/tauri/latest/tauri/webview/struct.Webview.html · https://docs.rs/tauri/latest/tauri/window/struct.Window.html · https://docs.rs/tauri/latest/tauri/struct.CloseRequestApi.html · https://docs.rs/tauri/latest/tauri/webview/enum.NewWindowResponse.html · https://docs.rs/tauri/latest/tauri/path/struct.PathResolver.html · https://github.com/tauri-apps/tauri/releases · https://github.com/tauri-apps/tauri/pull/16054
- Tauri capabilities: https://v2.tauri.app/security/capabilities/ · Leptos guide: https://v2.tauri.app/start/frontend/leptos/
- tauri-plugin-dialog 2.9.0: https://docs.rs/tauri-plugin-dialog/latest/tauri_plugin_dialog/
- keepawake 0.6.1: https://github.com/segevfiner/keepawake-rs · https://docs.rs/keepawake
- WebView2: https://learn.microsoft.com/en-us/microsoft-edge/webview2/how-to/chromium-devtools-protocol · https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_2 · https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2#capturepreview · CDP Input: https://chromedevtools.github.io/devtools-protocol/tot/Input/
- Apple: https://developer.apple.com/documentation/webkit/wkwebview/takesnapshot(with:completionhandler:) · https://developer.apple.com/documentation/webkit/wkwebsitedatastore
- Electron session/partition: https://www.electronjs.org/docs/latest/api/session
- GPUI: https://crates.io/crates/gpui (0.2.2, 2025-10-22) · ซอร์ส https://github.com/zed-industries/zed/tree/main/crates/gpui_apple/src/text_system.rs , `crates/gpui_windows/src/direct_write.rs`, `crates/gpui_macos/src/window.rs`, `crates/gpui_windows/src/events.rs`, `crates/gpui/src/text_system/line_wrapper.rs` · issue #61158, #46942, #46028
- gpui-component/gpui-kit: https://github.com/longbridge/gpui-kit · https://crates.io/crates/gpui-component (0.13.0, 2026-12-07) · gpui-wry: https://docs.rs/crate/gpui-wry/latest/source/README.md
- Discord: https://infoq.com/news/2026/11/discord-rust-rewrite-gpui-zed (ghacks ตอบ 403)
- egui: https://github.com/emilk/egui/blob/main/CHANGELOG.md · issue #8811, #8825, #8826
- iced: https://github.com/iced-rs/iced/pull/3290 · https://github.com/iced-rs/iced/issues/3189
- Dioxus: https://docs.rs/dioxus-desktop/latest/dioxus_desktop/struct.Config.html · https://docs.rs/dioxus-desktop/latest/dioxus_desktop/struct.DesktopService.html
- TikTok-Live-Connector license: https://github.com/zerodytrash/TikTok-Live-Connector/commits/main/LICENSE
- SQLite: https://www.sqlite.org/fileformat2.html · rusqlite bundled: https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/upgrade.sh · modernc: `~/go/pkg/mod/modernc.org/sqlite@v1.62.0/doc.go`
- tokio `kill_on_drop`: https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop · std `process_group`: https://doc.rust-lang.org/std/os/unix/process/trait.CommandExt.html#tymethod.process_group
- เวอร์ชัน crate (crates.io API, 2026-12-08): tauri 2.13.0, wry 0.58.2, leptos 0.8.23, dioxus 0.7.10, egui 0.38.0, iced 0.14.0, rusqlite 0.43.0, sqlx 0.9.1, axum 0.8.9, reqwest 0.13.5, aes-gcm 0.11.1, prost 0.14.6, tokio 1.54.1, keepawake 0.6.1, tauri-plugin-dialog 2.9.0, tauri-plugin-opener 2.7.3
