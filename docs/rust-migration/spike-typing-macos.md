# ทดลอง: พิมพ์คอมเมนต์ใน WKWebView แบบ trusted (macOS)

วันที่ 2026-12-08 · เครื่อง macOS 14.5 (Darwin 23.5) · Swift 6.0.3 · โค้ด: `spikes/typing-webkit/main.swift`

## คำถาม
Tauri บน macOS ใช้ `WKWebView` ซึ่งไม่มีคำสั่งอย่าง `webContents.insertText` / `sendInputEvent` ของ Electron
ถ้าแอปพิมพ์ข้อความและกด Enter ให้หน้าเว็บ หน้าเว็บจะเห็นเป็นการพิมพ์จริง (`isTrusted === true`) ไหม
และยังได้ผลไหมถ้าหน้าต่างไม่ได้อยู่บนจอ

## วิธีทดลอง
- หน้า HTML ในเครื่องที่มีกล่อง `contenteditable` คอยบันทึก `keydown`, `keypress`, `beforeinput`, `input` และ `keyup`
  ว่า `isTrusted` เป็นอะไร กด Enter แล้วจะส่งข้อความในกล่อง (บันทึกด้วยว่า Enter เป็น trusted หรือไม่)
- ไม่ใช้เน็ต ไม่ใช้ TikTok
- ข้อความทดสอบ: `ราคาเท่าไหร่คะ 🔥 ส่งฟรี ok` (ไทย + อีโมจิ + อังกฤษ)
- **วิธี A:** ใช้ JS ในหน้าเว็บ ได้แก่ `document.execCommand('insertText')` และ `dispatchEvent(new KeyboardEvent('keydown', Enter))`
- **วิธี B:** ใช้ native คือเรียก `insertText:replacementRange:` ของ `WKWebView` (NSTextInputClient) แล้วสร้าง `NSEvent` keyDown/keyUp
  keyCode 36 ส่งเข้า `keyDown:` / `keyUp:` ของ view ตรงๆ หลัง `makeFirstResponder(webView)` และ `box.focus()`
- สถานะหน้าต่าง: อยู่นอกจอ, โปร่งใส (alpha 0), อยู่บนจอแต่ไม่ใช่หน้าต่างที่ active, ซ่อน (`orderOut`), ย่อลง Dock, active ปกติ
  ทุกสถานะ (ยกเว้น active ปกติ) แอปไม่ได้เป็นแอปที่ active (activation policy `.accessory`)

## ผล (รัน 3 รอบ ได้ผลเหมือนกันทุกรอบ)

| วิธี | สถานะหน้าต่าง | ข้อความถูกต้อง | input trusted | Enter trusted | ส่งสำเร็จ |
|---|---|---|---|---|---|
| A | ทุกสถานะ | ✓ | ✓ | ✗ | ✗ |
| B | นอกจอ | ✓ | ✓ | ✓ | ✓ |
| B | โปร่งใส | ✓ | ✓ | ✓ | ✓ |
| B | บนจอ ไม่ active | ✓ | ✓ | ✓ | ✓ |
| B | **ซ่อน (orderOut)** | ✓ | ✓ | ✓ | ✓ |
| B | ย่อลง Dock | ✓ | ✓ | ✓ | ✓ |
| B | active ปกติ | ✓ | ✓ | ✓ | ✓ |

เพิ่ม: ซ่อนหน้าต่างไว้ **120 วินาที** ก่อนพิมพ์ (ซ่อน และนอกจอ) วิธี B ยังผ่านครบ ส่วนวิธี A ยังได้ Enter ไม่ trusted เหมือนเดิม

## สรุป
- **วิธี B ใช้แทน Electron ได้:** ได้ทั้งข้อความและ Enter แบบ trusted ในทุกสถานะ รวมถึงหน้าต่างที่ซ่อนอยู่
  หน้าต่างผู้ช่วยจึงซ่อนได้เหมือนตอนใช้ Electron โดยไม่ต้องเปิดค้างไว้บนจอ
- **วิธี A ใช้ได้ครึ่งเดียว:** ข้อความเป็น trusted แต่ Enter ไม่ trusted ใช้ได้เฉพาะหน้าเว็บที่ส่งข้อความด้วยการคลิกปุ่ม
  (และการคลิกด้วย JS ก็ไม่ trusted เหมือนกัน)
- **วิธีย้ายไป Tauri:** ใช้ `WebviewWindow::with_webview` เอา `WKWebView` ตัวจริงออกมา แล้วเรียกสองคำสั่งเดียวกันผ่าน crate `objc2` / `objc2-app-kit`
- **ข้อควรรู้:** `evaluateJavaScript` แบบ async ของ Swift จะค้าง ถ้าสคริปต์คืนค่า `undefined` ต้องให้คืนค่าอะไรสักอย่างเสมอ เช่น `...; true`
  ฝั่ง Rust ก็ควรทำแบบเดียวกัน

## ยังไม่ได้พิสูจน์
- **ช่องคอมเมนต์ของ TikTok:** ไม่ได้ลองกับหน้าไลฟ์จริง เพราะเป็นตัว editor ของเขาเอง และอาจตรวจอย่างอื่นเพิ่มนอกจาก `isTrusted`
  ต้องให้เจ้าของร้านลองกับไลฟ์ของร้านเองในเฟส 2
- **ซ่อนนานเป็นชั่วโมง:** ยังไม่ได้ลองกรณีหน้าต่างซ่อนอยู่หลายชั่วโมง ซึ่ง WebKit อาจพัก process ของหน้าเว็บ
  ใน Tauri ให้ตั้ง `background_throttling` เป็น disabled (macOS 14+) แล้วลองซ้ำ
- **Windows (WebView2):** ยังไม่ได้ลอง แผนคือใช้ CDP `Input.insertText` + `Input.dispatchKeyEvent` ผ่าน
  `ICoreWebView2::CallDevToolsProtocolMethod` ต้องทดสอบบนเครื่อง Windows หรือ CI ที่เป็น Windows
