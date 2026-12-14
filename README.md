# ผังไลฟ์

แอปจัดผังคลิปและเปิดไลฟ์ พร้อมระบบคอมเมนต์ในไลฟ์ของร้าน ภาพบันทึกหน้าไลฟ์ และดาวน์โหลดคอมเมนต์

## ดาวน์โหลด

| เครื่อง | ไฟล์ |
|---|---|
| **Mac** (ชิป Apple M1–M4 และ Intel, macOS 14 ขึ้นไป) | [**ดาวน์โหลด ผังไลฟ์ สำหรับ Mac (.dmg)**](https://github.com/Piriya365/Phanglive/releases/latest/download/Phanglive-mac.dmg) |
| **Windows** 10/11 (64 บิต) — *ทดลอง* | [**ดาวน์โหลด ผังไลฟ์ สำหรับ Windows (.exe)**](https://github.com/Piriya365/Phanglive/releases/latest/download/Phanglive-windows-setup.exe) |

ทุกรุ่นที่เคยออก: [หน้า Releases](https://github.com/Piriya365/Phanglive/releases)

> repo นี้เป็น private: ต้องล็อกอิน GitHub ด้วยบัญชีที่มีสิทธิ์เข้า repo ก่อน ลิงก์ถึงจะโหลดได้

## ติดตั้งบน Mac

1. เปิดไฟล์ `Phanglive-mac.dmg` แล้วลากไอคอน **ผังไลฟ์** ไปไว้ที่โฟลเดอร์ **Applications**
2. เปิดครั้งแรก: แอปยังไม่ได้ลงทะเบียนกับ Apple ระบบจึงขึ้นเตือนว่าตรวจสอบผู้พัฒนาไม่ได้ ให้เปิดแบบนี้
   - คลิกขวาที่แอป → **Open** → กด **Open** อีกครั้ง
   - ถ้าไม่มีปุ่ม Open: ไปที่ **System Settings → Privacy & Security** เลื่อนลงไปหา "ผังไลฟ์ was blocked" แล้วกด **Open Anyway**
   - ทำแค่ครั้งแรกครั้งเดียว
3. ถ้าจะเปิดไลฟ์จากคลังวิดีโอ ต้องมี ffmpeg ในเครื่อง: ติดตั้ง [Homebrew](https://brew.sh) แล้วพิมพ์ใน Terminal

   ```
   brew install ffmpeg
   ```

   (ระบบคอมเมนต์ ภาพบันทึก และดาวน์โหลดคอมเมนต์ ใช้ได้โดยไม่ต้องมี ffmpeg)

## ติดตั้งบน Windows (ทดลอง)

1. เปิดไฟล์ `Phanglive-windows-setup.exe` แล้วกดติดตั้งตามขั้นตอน (ไม่ต้องใช้สิทธิ์ admin)
2. ถ้าขึ้นหน้าจอสีน้ำเงิน "Windows protected your PC": กด **More info** → **Run anyway** (แอปยังไม่ได้ซื้อใบรับรอง ทำแค่ครั้งแรก)
3. ถ้าจะเปิดไลฟ์จากคลังวิดีโอ ต้องมี ffmpeg: เปิด PowerShell แล้วพิมพ์

   ```
   winget install Gyan.FFmpeg
   ```

รุ่น Windows ยังไม่ได้ทดสอบกับไลฟ์จริง โดยเฉพาะภาพบันทึกหน้าไลฟ์และการอ่านคอมเมนต์ตอนหน้าต่างซ่อนอยู่ เจออะไรแปลกแจ้งได้เลย

## อัปเดต

ตั้งแต่รุ่นที่มีระบบอัปเดต แอปจะเช็กรุ่นใหม่เองตอนเปิดและทุก 6 ชั่วโมง ถ้ามีจะขึ้น **"มีเวอร์ชันใหม่"** ที่มุมซ้ายล่าง กด **อัปเดตเลย** แล้วแอปจะดาวน์โหลด ติดตั้ง และเปิดใหม่เอง

- ระหว่างมีไลฟ์ หรือตอนบัญชีกลางกำลังอ่านคอมเมนต์ แอปจะไม่ยอมอัปเดต (ให้ดาวน์โหลดคอมเมนต์เก็บไว้ก่อน แล้วอัปเดตหลังไลฟ์จบ)
- Mac: แอปต้องอยู่ใน Applications ถึงจะอัปเดตตัวเองได้
- ไฟล์อัปเดตทุกไฟล์มีลายเซ็น แอปจะไม่ติดตั้งไฟล์ที่ถูกแก้ หรือรุ่นเก่าที่ถูกอ้างเป็นรุ่นใหม่

## ข้อควรรู้

- ข้อมูลในเครื่อง (บัญชี, stream key, คลังคลิป, ภาพบันทึก) อยู่ที่ Mac `~/Library/Application Support/ผังไลฟ์/data`, Windows `%APPDATA%\ผังไลฟ์\data` · บัญชีและ stream key ไม่ถูกส่งไปไหน
- **ภาพหน้าไลฟ์และคอมเมนต์ (ชื่อ, @ไอดี, ข้อความ, เวลา) ของทุกช่องถูกส่งไปเก็บที่เซิร์ฟเวอร์ของผู้พัฒนา (Supabase) เสมอ** ตั้งแต่รุ่น 0.3.0 ภาพบนเซิร์ฟเวอร์เก็บ 90 วัน · ถ้าเน็ตหลุด ข้อมูลรอในเครื่องแล้วส่งต่อเอง · จะเก็บสำเนาภาพไว้ในเครื่องด้วยหรือไม่ เลือกได้ในการ์ด "ถ่ายภาพหน้าไลฟ์"
- แอปตัวเก่า (Electron) ใช้โฟลเดอร์ข้อมูลเดียวกัน **อย่าเปิดสองตัวพร้อมกัน**
- เปลี่ยนเครื่องใหม่ต้องล็อกอิน TikTok และตั้งค่าใหม่บนเครื่องนั้น

## สำหรับนักพัฒนา

โค้ดแอป (Rust + Tauri) อยู่ใน `crates/` ดูรายละเอียดที่ [`crates/phang-desktop/README.md`](crates/phang-desktop/README.md)

```
npm install
cargo run -p phang-desktop                                   # รันแบบพัฒนา
npm run bundle:mac                                           # ทำไฟล์ .dmg (Mac ทั้งชิป Apple และ Intel) ไว้ลองในเครื่อง
```

### ออกรุ่นใหม่ (ให้แอปทุกเครื่องอัปเดต)

1. เปลี่ยน `version` ใน `Cargo.toml` (ส่วน `[workspace.package]`) เช่น `0.2.0` แล้ว commit และ push เข้า `main`
2. เขียนสิ่งที่เปลี่ยนลงไฟล์ เช่น `notes.md` (ข้อความนี้ขึ้นในแอปตอนมีอัปเดต)
3. `npm run release -- notes.md`: build ไฟล์ Mac ในเครื่องนี้ เซ็น และขึ้น GitHub release
4. GitHub (workflow "Windows build") build ไฟล์ Windows แล้วเขียน `latest.json` ราว 15 นาที แอปจะเห็นรุ่นใหม่หลังจากนั้น

กุญแจเซ็นไฟล์อัปเดตอยู่ที่ `~/.tauri/phanglive-updater.key` (รหัสผ่านอยู่ใน Keychain ชื่อ `phanglive-updater-key`) และใน GitHub Secrets `TAURI_SIGNING_PRIVATE_KEY` + `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` **ต้องสำรองไว้: ถ้ากุญแจหาย แอปที่ติดตั้งไปแล้วจะรับอัปเดตไม่ได้อีก** ส่วนที่อยู่ของ `latest.json` ตั้งไว้ใน `crates/phang-desktop/tauri.conf.json` (`plugins.updater.endpoints`) และ `UPDATE_BASE` ใน `.github/workflows/windows.yml`
