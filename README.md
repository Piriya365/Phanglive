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

## ข้อควรรู้

- ข้อมูล (บัญชี, stream key, คลังคลิป, ภาพบันทึก) เก็บในเครื่องเท่านั้น ไม่ได้ส่งขึ้นที่ไหน: Mac ที่ `~/Library/Application Support/ผังไลฟ์/data`, Windows ที่ `%APPDATA%\ผังไลฟ์\data`
- แอปตัวเก่า (Electron) ใช้โฟลเดอร์ข้อมูลเดียวกัน **อย่าเปิดสองตัวพร้อมกัน**
- เปลี่ยนเครื่องใหม่ต้องล็อกอิน TikTok และตั้งค่าใหม่บนเครื่องนั้น

## สำหรับนักพัฒนา

โค้ดแอป (Rust + Tauri) อยู่ใน `crates/` ดูรายละเอียดที่ [`crates/phang-desktop/README.md`](crates/phang-desktop/README.md)

```
npm install
cargo run -p phang-desktop                                   # รันแบบพัฒนา
npm run bundle:mac                                           # ทำไฟล์ .dmg (Mac ทั้งชิป Apple และ Intel)
```
