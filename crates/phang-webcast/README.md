# phang-webcast

ตัวถอดเฟรมแชทไลฟ์ TikTok ของหน้าไลฟ์ร้านตัวเอง (M7 ในแผนย้ายไป Rust) แทนส่วนที่ `electron/keeper.js` เรียก `tiktok-live-connector` ไม่ต้องใช้ Node และไม่ต้องมี `protoc`

## ถอดอะไร

รับไบต์ดิบ 2 แบบ (ตามช่อง IPC เดิม)

| `FrameKind` | มาจาก | รูปแบบ |
|---|---|---|
| `Ws` (`"ws"`) | `phang:ws-frame` WebSocket แชทของหน้า | `WebcastPushFrame` → ถ้า `payloadEncoding == "pb"` payload เป็น `ProtoMessageFetchResult` (gunzip ก่อนถ้าขึ้นต้น `1f 8b 08`) |
| `ImFetch` (`"fetch"`) | `phang:im-fetch` คำตอบ `/webcast/im/fetch/` | `ProtoMessageFetchResult` (gunzip ก่อนถ้าขึ้นต้น `1f 8b` ถ้าถอดไม่ได้ใช้ไบต์เดิม) |

แล้วดึงเฉพาะที่ keeper.js ใช้

- `WebcastChatMessage` → ข้อความแชท `{id, user, text, uniqueId}`
- `WebcastRoomUserSeqMessage` → `viewers: {viewerCount, totalUser}` (ตัวสุดท้ายในเฟรม)
- `common.roomId` → `roomId` (ตัวแรกที่ไม่ใช่ 0 จาก message ชนิดใน `ROOM_ID_TYPES` แชทไม่นับ เพราะ `simplifyObject` ลบ `common` ของแชทก่อน `extractRoomId` จะอ่าน)
- message ชนิดอื่นข้าม · message ข้างในที่ถอดไม่ได้ข้ามเฉพาะตัวนั้น

## API

```rust
use phang_webcast::{decode, ChatPost, FrameKind};

let decoded = decode(&bytes, FrameKind::Ws)?;      // Result<Decoded, DecodeError>
if !decoded.is_empty() {                            // keeper.js ส่งเฉพาะตอนมีอะไร
    let body = ChatPost::new(session_id, via_hub, decoded);
    // POST /api/keeper/chat  ด้วย serde_json::to_string(&body)
}
```

JSON ที่ได้ตรงกับที่ keeper.js ส่งให้ engine ทุกตัวอักษร (ลำดับ key ด้วย)

```json
{"sessionId":"…","via":"hub","roomId":"7445566778899001122",
 "messages":[{"id":"m7445000000000000001","user":"น้องฟ้า 🌸","text":"สนใจค่ะ 😍","uniqueId":"fah_shopper"}],
 "viewers":{"viewerCount":128,"totalUser":4521}}
```

`via` มีเฉพาะเมื่อเป็นบัญชีตอบแชทกลาง (`"hub"`) · `roomId`/`viewers` ไม่มีถ้าเฟรมไม่มี

กติกาที่ลอกจาก keeper.js: ตัดช่องว่างแบบ `String.prototype.trim` ของ JS (ไม่ใช่ของ Rust), ตัดชื่อ 40 / ข้อความ 300 หน่วย UTF-16 แบบ `.slice()`, `id` = `"m" + msgId` (`"m0"` ถ้ามี `common` แต่ไม่มี id, ไม่มี `common` ใช้ `"m" + ชื่อ + "|" + ข้อความ`), ชื่อว่างใช้ uniqueId ว่างอีกใช้ `"?"`

`DecodeError`: ไบต์ว่าง, เกิน 8 MiB (`MAX_FRAME_BYTES` เท่ากับ preload), gzip เสีย, gzip ขยายเกิน 64 MiB (`MAX_INFLATED_BYTES` กัน decompression bomb, ของเดิมไม่มี), protobuf ของเฟรมนอกเสีย ไม่ panic กับข้อมูลใดๆ

## ต่างจาก keeper.js ตรงไหน

- ตัด emoji ครึ่งตัวตอนตัดชื่อ/ข้อความ: JS ได้ surrogate เดี่ยว ส่งเป็น `"\ud83d"` แล้ว Go แปลงเป็น U+FFFD ฝั่ง Rust ใส่ U+FFFD ตรงนั้นเลย ผลที่ engine เก็บเท่ากัน
- ข้อมูลเสีย: Rust ถอดเฉพาะ field ที่ใช้ ส่วน JS ถอดทั้ง message ถ้าส่วนที่ไม่ได้ใช้เสีย JS ข้ามทั้ง message แต่ Rust อาจถอดได้ และ prost เข้มกว่าในบางกรณี (wire type ผิดของ field ที่ใช้, tag 0) ข้อมูลจริงที่ถูกต้องได้ผลเท่ากัน
- `ImFetch` ที่ gzip ขยายเกิน 64 MiB: JS ถอดได้ Rust ถือว่า gunzip ไม่สำเร็จ

## License

ใช้แค่หมายเลข field และชนิดของ field (ดู `proto/webcast.proto`) ที่อ่านจากแพ็กเกจ npm `tiktok-live-connector` **2.1.1-beta1** ที่ติดตั้งใน `node_modules` ซึ่งเป็น **MIT** (ตรวจแล้วทั้ง `LICENSE`, `dist/LICENSE` และ `package.json`) ข้อความ MIT ใส่ไว้ที่หัว `proto/webcast.proto` และรายชื่อชนิด message ใน `ROOM_ID_TYPES` มาจากแพ็กเกจเดียวกัน ไม่ได้คัดลอกอะไรจาก repo ต้นทางบน GitHub ซึ่งเปลี่ยนเป็น AGPL-3.0 ตั้งแต่ 2026-07-11

`src/proto.rs` เป็น struct `#[derive(prost::Message)]` ที่เขียนเองตาม `proto/webcast.proto` (ไม่มี build.rs ไม่ต้องมี protoc) แก้ไฟล์หนึ่งต้องแก้อีกไฟล์ด้วย field ที่เป็นข้อความประกาศเป็น `bytes` เพื่อแปลง UTF-8 เสียเป็น U+FFFD แบบเดียวกับ `TextDecoder` ของ JS

## ทดสอบ

```sh
. "$HOME/.cargo/env"
cargo test -p phang-webcast
cargo clippy -p phang-webcast --all-targets -- -D warnings
cargo fmt -p phang-webcast --check
```

- `tests/golden.rs` อ่าน `tests/fixtures/cases.json` แล้วเทียบ JSON กับผลของ keeper.js แบบตรงทุกตัวอักษร (ทั้งส่วนที่ถอดได้และ body เต็มที่ POST) ไม่ต้องมี Node
- `tests/robustness.rs` ไบต์สุ่ม (proptest), ตัดท้ายทุกความยาว, พลิกบิตทุกไบต์ของทุก fixture, เฟรมขนาดพอดี 8 MiB
- unit test ใน `src/` เรื่อง trim/slice แบบ JS, UTF-8 เสีย, ขนาด 8 MiB, gzip bomb

### สร้าง fixture ใหม่ (ต้องมี Node และ `node_modules` ของ repo)

```sh
node crates/phang-webcast/tests/js/gen-fixtures.js
```

สคริปต์ encode เฟรมสมมติด้วย encoder ของ `tiktok-live-connector` ที่ติดตั้งอยู่ (ชื่อ/ข้อความไทย + emoji, gzip และไม่ gzip, gzip หลาย member, หลายชนิด message รวมชนิดที่ไม่รู้จัก, เฟรมเสีย) แล้วถอดด้วยโค้ดจริงของ `electron/keeper.js` (ตัดส่วน `// ---------- chat decoding ----------` ถึง `let ipcReady` มารันโดยจำลองสถานะ Electron) ผลแต่ละเคสเป็น `posted` (พร้อม JSON), `nothing` หรือ `error` ข้อมูลทั้งหมดสมมติ ไม่ต่อเน็ต ถ้า keeper.js ถูกลบไปแล้วสคริปต์จะใช้ไม่ได้ แต่ fixture ที่ commit ไว้ยังใช้ทดสอบได้
