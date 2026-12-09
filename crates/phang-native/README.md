# phang-native

พิมพ์คอมเมนต์ลงหน้าเว็บใน webview ของ Tauri ให้หน้าเว็บเห็นเป็นการพิมพ์จริง (trusted input)

```rust
phang_native::type_comment(&webview, "ราคาเท่าไหร่คะ 🔥").await?; // Err = ข้อความภาษาไทยแบบ keeper.js
```

ขั้นตอนเหมือน `typeComment` ใน `electron/keeper.js` ทุกขั้น: `FOCUS_COMMENT_JS` (หาช่อง ล้าง โฟกัส) → รอ 250 ms → ใส่ข้อความ → รอ 400–900 ms → Enter → รอ 1.5 วิ → `COMMENT_LEFT_JS` (ถ้ายังมีข้อความค้าง = TikTok ไม่รับ)
สคริปต์ JS และข้อความ error เป็นตัวเดียวกับ keeper.js

| OS | ใส่ข้อความ | Enter | รัน JS ที่ต้องได้ค่ากลับ | สถานะ |
|---|---|---|---|---|
| macOS (`src/native/macos.rs`) | `WKWebView insertText:replacementRange:` | `NSEvent` keyDown/keyUp keyCode 36 ส่งเข้า view ตรงๆ (หลัง `makeFirstResponder`) | `evaluateJavaScript:completionHandler:` | ทดสอบแล้วกับหน้าในเครื่อง (หน้าต่างซ่อน) ด้วย self-test ของ phang-desktop |
| Windows (`src/native/windows.rs`) | CDP `Input.insertText` | CDP `Input.dispatchKeyEvent` rawKeyDown / char `"\r"` / keyUp (`Enter`, VK 13) | `ICoreWebView2::ExecuteScript` | compile ได้ (`cargo check --target x86_64-pc-windows-msvc`) **ยังไม่ได้รันบน Windows** |

- `unsafe` อนุญาตเฉพาะสองไฟล์ใน `src/native/` (เรียก Objective-C / COM ผ่าน pointer ที่ Tauri ให้มา)
- `set_muted`: Windows ใช้ `ICoreWebView2_8::SetIsMuted`, macOS ไม่มี API ให้ (ใช้สคริปต์ในหน้าแทน)
- Enter บน Windows ส่ง `rawKeyDown` (ไม่มี text) + `char` แทน `keyDown` + `char` เพราะ CDP `keyDown` ที่มี text จะกด Enter ซ้ำสองครั้ง ส่วน Electron `sendInputEvent({type:'keyDown'})` เองก็เป็น raw key down
- crate แยกจาก phang-desktop เพื่อให้ตรวจโค้ด Windows จาก mac ได้: phang-desktop มี C dependency (SQLite, aws-lc) ที่ต้องใช้ Windows SDK ตอน build
