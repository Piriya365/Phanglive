# phang-vault (M2)

port ของ `backend/cookie.go` เป็น Rust: vault เข้ารหัสความลับ + อ่าน/ตัดสิน cookie TikTok + `cookieGET`

## รูปแบบ vault (ตรวจจาก cookie.go แล้ว ไบต์ตรงกับ Go ทั้งสองทาง)

| เรื่อง | ค่า | cookie.go |
|---|---|---|
| ไฟล์ key | `<dataDir>/vault.key` = ไบต์ดิบ 32 ไบต์ ไม่ encode | 57–58 |
| สิทธิ์ตอนสร้าง | `0600` (ผ่าน umask เหมือน `os.WriteFile`) | 64 |
| cipher | AES-256-GCM (`aes.NewCipher` + `cipher.NewGCM`) nonce 12 ไบต์ tag 16 ไบต์ ไม่มี AAD | 68–75, 85, 97 |
| ค่าที่เก็บ | `base64.StdEncoding(nonce ‖ ciphertext ‖ tag)` อักษรมาตรฐาน มี `=` | 85 |
| ค่าว่าง | `seal("") = ""`, `open("") = ""` | 80–82, 89–91 |
| ถอดไม่ได้ | คืน `""` ไม่แจ้ง error (base64 เสีย, สั้นกว่า 12 ไบต์, tag ไม่ผ่าน) | 92–100 |
| ตัวถอด base64 ของ Go | ข้าม `\r` `\n` และยอมรับ trailing bits ที่ไม่เป็นศูนย์ (ไม่ใช่ `Strict`) — Rust ทำเหมือนกัน | 92 |

## Go → Rust

| Go (`cookie.go`) | Rust |
|---|---|
| `openVault(dir)` | `Vault::load_or_create(&Path)` (+ `Vault::from_key(&[u8;32])` สำหรับเทสต์/fixture) |
| `(*vault).seal` / `open` | `Vault::seal(&str) -> String` / `Vault::open(&str) -> String` |
| `extractCookieHeader` | `extract_cookie_header` |
| `parseCookieHeader` | `parse_cookie_header` → `BTreeMap` (เรียงตามไบต์เหมือน `sort.Strings`) |
| `normalizeCookie` | `normalize_cookie` |
| `uidFromCookie` | `uid_from_cookie` |
| `inspectCookie` / `cookieCheck` | `inspect_cookie` / `CookieCheck` (`missing` เป็น `null` เมื่อไม่ขาด เหมือน nil slice) |
| `allowedHost` | `allowed_host(&Url)` |
| `httpClient` / `clientFor` | `CookieClient` + `gohttp` (proxy ของบัญชี หรือของ env) |
| `http.Transport` (proxy, CONNECT, SOCKS5, ข้อความ error) | `gohttp::send` (ใช้ร่วมกับ AI/Telegram ของ phang-server) |
| `cookieGET` / `apiResult` | `CookieClient::cookie_get(url, cookie, ua, max_body, proxy).await` → `(ApiResult, Vec<u8>)` |
| `fetchProfile` | `CookieClient::fetch_profile(cookie, ua, proxy).await` → `ProfileCheck { profile, http, verdict }` |
| `judgeProfile` / `profileInfo` | `judge_profile` / `ProfileInfo` · verdict เป็น `Verdict::{Ok,Expired,Unknown}` (JSON = `"ok"`/`"expired"`/`"unknown"`) |
| `extractProfile`, `dig`, `firstOf`, `str`, `codeIsZero`, `looksLikeAuthFailure` | `profile::extract_profile` + ฟังก์ชันภายใน |
| `profileFromAccountInfo` | `profile_from_account_info` |
| `browserUA`, `profileURL`, `accountInfoURL` | `BROWSER_UA`, `PROFILE_URL`, `ACCOUNT_INFO_URL` (ค่าเดิมทุกตัวอักษร) |
| `replayDropHeaders` | ไม่ port — ใน Go ไม่มีใครใช้ |

JSON ของ `ApiResult`, `ProfileInfo`, `CookieCheck` ใช้ชื่อ field และลำดับเดียวกับ Go

## พฤติกรรมที่ต่างจาก Go (ตั้งใจ)

1. **vault.key ไม่ถูกเขียนทับ** Go สุ่ม key ใหม่แล้วเขียนทับเมื่ออ่านไฟล์ไม่ได้หรือขนาดไม่ใช่ 32 (ความลับเดิมหายหมด) · Rust สร้าง key **เฉพาะเมื่อไม่มีไฟล์เลย** (`create_new` ไม่ทับไฟล์ที่เกิดขึ้นพร้อมกัน) ถ้าไฟล์มีแต่ขนาดผิด → `VaultError::KeyWrongSize` · อ่านไม่ได้ → `VaultError::KeyUnreadable` (ข้อความไทย) ไฟล์ไม่ถูกแตะ · ถ้าเขียน key ใหม่ไม่สำเร็จจะลบไฟล์ที่เพิ่งสร้างเองทิ้ง และ `fsync` ก่อนใช้
2. **redirect ต้องอยู่บน `https://*.tiktok.com` ทุกครั้ง** Go ตามไปโดเมนอื่นได้ (แค่ตัด Cookie ออก) · Rust ไม่ตามและคืน `CookieGetError::RedirectNotAllowed` (ข้อความไทย) ผลคือ ถ้า TikTok เคยเด้งไปหน้า login บนโดเมนอื่น Go จะได้ `expired` แต่ Rust จะได้ error
3. **สุ่ม nonce ไม่ได้ → panic** Go เพิกเฉย error แล้วใช้ nonce ศูนย์
4. **การ parse URL ใช้สองชั้น** อ่าน host แบบ `url.Parse` ของ Go จากข้อความดิบ และตรวจ host ที่ parse ด้วย crate `url` (host ที่ต่อจริง) ต้องผ่านทั้งคู่ จึงไม่รับสิ่งที่ Go ปฏิเสธ (เช่น `https:www.tiktok.com`, `\`, `%2e`, tab, จุดเต็มความกว้าง) · host แปลกที่ Go รับแต่ WHATWG ไม่รับ (เช่นมี `<`) Rust ปฏิเสธ (Go ก็จะ DNS ไม่ผ่านอยู่ดี)
5. **`finalUrl`** มาจาก crate `url` (normalize ตาม WHATWG เช่น `https://www.tiktok.com` → `https://www.tiktok.com/`, ตัดพอร์ต 443) ส่วน Go ใช้ `url.URL.String()` · การเทียบ "redirect หรือไม่" ใช้รูปแบบเดียวกันทั้งสองฝั่งจึงได้ผลเหมือนเดิม
6. **ข้อความ error ของเครือข่าย** รูปแบบ `Get "<url>": <เหตุผล>` เหมือน Go และเหตุผลเป็นข้อความแบบ Go: proxy ปฏิเสธ CONNECT → ข้อความสถานะของ proxy (`Bad Gateway`), `dial tcp <addr>: connect: connection refused`, `dial tcp: lookup <host>: no such host`, `proxyconnect tcp: …`, `socks connect tcp <proxy>-><target>: …` · ที่ยังต่าง: ข้อความ TLS (rustls) · ข้อความที่ตรงอยู่แล้ว: host ไม่อนุญาต, `too many redirects`, timeout, `failed to parse Location header`, `invalid header field value`
7. **proxy / transport** (`gohttp`, เขียนเองแทน reqwest): scheme อื่นนอกจาก http/https/socks5/socks5h → `CookieGetError::Proxy` (Go จะพยายามใช้เป็น HTTP proxy แล้วมักต่อไม่ได้) · ข้อความ proxy ที่ Go อ่านไม่ได้หรือไม่มี host → ใช้ proxy ของ env **เหมือน Go** · ไม่มี proxy ของบัญชี → อ่าน `HTTPS_PROXY`/`HTTP_PROXY`/`NO_PROXY` เหมือน Go (ไม่อ่าน `ALL_PROXY` และไม่อ่านค่า proxy ของ macOS) · SOCKS5 ส่งชื่อ host ให้ proxy resolve (ไม่ใช้ DNS ในเครื่อง) ทั้ง `socks5` และ `socks5h` และใช้ user/password เมื่อมีใน URL · HTTP/1.1 เท่านั้น เปิด connection ใหม่ทุกคำขอ (Go มี keep-alive และอาจใช้ h2)
8. **body ที่บอกว่า gzip แต่ header gzip ไม่ถูก** Go เสียไบต์ที่ bufio อ่านไปแล้ว (ผลไม่แน่นอน มักได้ body ว่าง) · Rust คืน body ดิบทั้งก้อน
9. **ข้อจำกัด JSON ของ serde_json** (ขอบมาก): ซ้อนลึกเกิน 128 ชั้น หรือ `\ud800` เดี่ยว → Rust parse ไม่ผ่าน (ได้ `unknown`) ขณะที่ Go รับได้ · plaintext ที่ถอดแล้วไม่ใช่ UTF-8 → `open` คืน `""` (Go ไม่เคยเขียนแบบนั้น)

สิ่งที่ทำให้ตรงกับ Go เป็นพิเศษ: `\s` ของ RE2 เป็น ASCII (Rust ต้องสะกดเอง), `strings.ToLower`/`EqualFold` แบบ rune (`İ`→`i`, `K`(Kelvin)~`k`, `ſ`~`s`), ตัด body ที่ `max_body` แล้วแสดง U+FFFD **ต่อไบต์** แบบ JSON ของ Go, ตัวเลข JSON เป็น float64 แล้ว `%.0f` (เปิด `serde_json/float_roundtrip`), การจับ key แบบไม่สนตัวพิมพ์และ merge `data` ซ้ำของ `json.Unmarshal` ใน `profileFromAccountInfo`, redirect สูงสุด 4 ครั้ง (ครั้งที่ 5 error เหมือน `len(via) >= 5`), ตัด Cookie เมื่อ redirect ไป host ที่ไม่ใช่โดเมนเดียวกัน/subdomain ของ host แรก, timeout 15 วิครอบทั้งการเรียกรวม body, อ่าน body ไม่เกิน 4 MiB หลังถอด gzip และถอด gzip เองแบบ multi-member

## เทสต์

```sh
. "$HOME/.cargo/env"
cargo fmt -p phang-vault --check
cargo clippy -p phang-vault --all-targets -- -D warnings
cargo test -p phang-vault
```

- `tests/go-vectors/` โปรแกรม Go (go.mod ของตัวเอง) ที่ **คัดลอก** `openVault/seal/open` (cookie.go 54–102) และฟังก์ชัน cookie (`cookiefns.go`, คัดด้วย `sed -n` ห้ามแก้มือ) · เทสต์ Rust เรียก `go run` (ไม่มี `go` → พิมพ์ `SKIP …` แล้วผ่าน)
- `tests/go_vectors.rs` Go เข้ารหัส → Rust ถอด, Rust เข้ารหัส → Go ถอด, Go อ่าน vault.key ที่ Rust สร้าง, base64 แบบผ่อนปรน (CRLF, trailing bits) และ fixture ที่ Go สร้างไว้ (`tests/fixtures/go_vectors_key00-1f.json`, key ทดสอบ 00..1f)
- `tests/cookie_tables.rs` 80 แถวใน `tests/fixtures/cookie_cases.json` (ค่าปลอมทั้งหมด) Rust ต้องได้ `want` และ Go ต้องได้ `want` เช่นกัน
- `tests/vault_keyfile.rs` key หาย → สร้าง 32 ไบต์ 0600 · ขนาดผิด/อ่านไม่ได้ → error ไฟล์ไม่เปลี่ยน
- `src/gohttp/tests.rs` (127.0.0.1 เท่านั้น): CONNECT ที่ถูกปฏิเสธ → `Bad Gateway` + หัว CONNECT ตรงตัวอักษรกับ Go, Proxy-Authorization, `proxyconnect`, dial error, absolute form ผ่าน HTTP proxy, SOCKS5 server จำลอง (ไม่มี auth / user+password / ปฏิเสธ / รหัสผิด)
- `src/http/tests.rs` `cookie_get` กับ mock (wiremock) บน 127.0.0.1 เท่านั้น: allow-list, redirect 4/5 ครั้ง, redirect ออกนอกโดเมน, login bounce, gzip, จำกัด 4 MiB/`max_body`, timeout, proxy HTTP จริงผ่าน mock และการอ่านข้อความ proxy · นโยบาย host แบบ loopback มีเฉพาะใน `#[cfg(test)]` ไม่มีใน API สาธารณะ
- ทุกเทสต์ใช้ temp dir ไม่แตะ data dir จริง และไม่ต่อเครือข่ายภายนอก
