# phang-replyhub (M6)

ตรรกะล้วนของ "ตอบคอมเมนต์รวม" (บัญชีกลางตอบคอมเมนต์ตามสคริป) และ "คอมเมนต์ประกาศโปร" (ประกาศของร้านตามเวลา)
port จาก `backend/replyhub.go` + `backend/promo.go` และตัวช่วยที่ใช้จาก `api.go` / `features.go` / `stream.go`

ไม่มี HTTP, DB, ตัวจับเวลา หรือการเปิด TikTok ใน crate นี้ — เวลา (`now`), สุ่ม (`fastrand::Rng`) และ "บัญชีนี้มีจริงไหม" ถูกส่งเข้ามาจากผู้เรียก

## ขอบเขตที่คงไว้

- บัญชีกลางตอบ/ประกาศเฉพาะไลฟ์ของร้านเอง: ช่องที่เลือกได้มีแค่บัญชีในแอป หรือช่องจากที่อื่นที่ผู้ขายติ๊กยืนยันว่าเป็นของตัวเอง/เป็นผู้ดูแล (`NOT_OWNED`)
- ข้อความประกาศที่แกล้งเป็นลูกค้าถูกปฏิเสธ (`FAKE_BUYER_PHRASES` ครบตามเดิม, ข้อความไทยเดิมทุกตัวอักษร)

## Go → Rust

| Go | Rust |
|---|---|
| `hubGapDefault/Min/Max`, `hubGapJitterMs` | `HUB_GAP_DEFAULT/MIN/MAX`, `HUB_GAP_JITTER_MS` |
| `hubScriptMaxLen`, `hubScriptBytes` | `HUB_SCRIPT_MAX_LEN`, `HUB_SCRIPT_BYTES` |
| `hubCfg`, `hubExtra` (JSON tag เดิม) | `HubCfg`, `HubExtra` (`serde` ชื่อเดียวกัน ลำดับเดียวกัน, `handles` เป็น `BTreeMap` เรียง key แบบ Go) |
| `hubConfig()` (อ่าน setting `reply_hub` + ค่าเริ่มต้น) | `HubCfg::from_stored(Option<&str>)` + `HubCfg::normalize` |
| `saveHub` (`json.Marshal`) | `HubCfg::to_stored()` |
| `hubCfg.extra(id)`, `isExtID`, `extPrefix` | `HubCfg::extra`, `is_ext_id`, `EXT_PREFIX` |
| ส่วน config ของ `hubFor` | `HubCfg::covers(account_id)` (เช็กคุกกี้บัญชีกลางเป็นงานของ server) |
| `hPutHub` (body + ตรวจค่า) | `HubPatch::from_json` + `apply_patch(&current, &patch, account_exists)` → `Result<HubCfg, ApiError>` |
| `hAddHubChannel` | `AddChannelInput::from_json` + `plan_add_channel` → `AddChannelPlan::{App, External}` แล้ว `HubCfg::add_app_channel` / `add_external_channel` |
| `hRemoveHubChannel` | `HubCfg::remove_external_channel` (404 `NOT_FOUND`) |
| `hTestHub` | `test_script(...)` → `TestResult` (serde ชื่อ key เดิม) |
| `apiErr(w, status, code, msg)` | `ApiError { status, code, message }` + `ApiError::body()` |
| `hubLine`, `hubProblem` | `HubLine`, `HubProblem` |
| `SampleReplyScript` | `SAMPLE_REPLY_SCRIPT` (ตรงตัว) |
| `parseReplyScript`, `matchScript`, `isScriptReply`, `fillReply`, `pickReply` | `parse_reply_script`, `match_script`, `is_script_reply`, `fill_reply`, `pick_reply` |
| `hubTakeTurn` + `hubNextAt` (ตัวแปร global) | `HubPacer::take_turn(gap, now, rng)` |
| `promoCfg`, `normalize`, `promoDelay` | `PromoCfg`, `PromoCfg::normalize`, `promo_delay` |
| `promoMaxLines`, `promoEveryMinFloor`, `promoEveryMaxCeil`, `promoDefaultMin/Max`, `promoActiveWindow` | `PROMO_MAX_LINES`, `PROMO_EVERY_MIN_FLOOR`, `PROMO_EVERY_MAX_CEIL`, `PROMO_DEFAULT_MIN/MAX`, `PROMO_ACTIVE_WINDOW` |
| `SamplePromoLines`, `fakeBuyerPhrases`, `looksLikeFakeBuyer`, `parsePromoLines` | `SAMPLE_PROMO_LINES`, `FAKE_BUYER_PHRASES`, `looks_like_fake_buyer` (+ `fake_buyer_message`), `parse_promo_lines` |
| `liveRoom` ส่วนที่ hub ใช้ (`outbox`, `sentTexts`, `KeeperSeen`, `HubSeen`, `hubPick`, `promoNext/Last/Count`) | `RoomState` |
| `outItem` | `OutItem` |
| `enqueueReply` (ส่วน outbox) | `RoomState::enqueue_reply` |
| `hasPendingPromo`, `postNextPromo` | `RoomState::has_pending_promo`, `RoomState::post_next_promo` |
| ส่วนต่อห้องของ `promoRooms` (หน้าเพจรายงานภายใน 30 วินาที) | `RoomState::promo_on_air(own, now)` |
| `promoTick`, `promoNow`, `hPromoNow` | `promo_tick`, `promo_now`, `promo_now_response` |
| `promoNextIn` | `promo_next_in(promo_next, now)` |
| `hasVisibleRune`, `isEcho`, `truncate`, `replyMaxRunes`, `maxKeywordLen`, `echoMinWeight`, `handleRe` | `text::{has_visible_rune, is_echo, truncate, REPLY_MAX_RUNES, MAX_KEYWORD_LEN, ECHO_MIN_WEIGHT, is_valid_handle}` |

## ต่างจาก Go

- เวลาใช้ `Instant` ที่ส่งเข้ามา (`None` แทน time.Time ศูนย์) — server ต้องเก็บเวลาจริงแยกไว้ถ้าจะแสดง `hubSeen` แบบ RFC 3339
- สุ่มคำตอบ / jitter ใช้ `fastrand::Rng` ที่ส่งเข้ามา; `HubPacer` เป็น struct แทนตัวแปร global
- `post_next_promo` ตอนไม่มีบรรทัดคืน `None` (Go หารด้วยศูนย์แล้ว panic — ผู้เรียกใน Go กันไว้แล้ว)
- `enqueue_reply` ไม่เพิ่มบรรทัดแชท "ร้าน" (server ต้องเพิ่มเอง); คืน `OutItem` ที่เพิ่ง queue
- `promo_tick` / `promo_now` รับเฉพาะห้องที่ server กรองด้วย hubFor แล้ว และคืนตำแหน่งห้องที่ได้บรรทัดใหม่ เพื่อให้ server เขียนแชท
- `has_visible_rune`: std ของ Rust ไม่มีตาราง general category — ตัด Cc, ช่องว่าง (Z*), Cf (ตาราง Unicode 15) และ Co ได้ตรง แต่ code point ที่ยังไม่กำหนด (Cn) นับว่า "มองเห็นได้" ขณะที่ Go ไม่นับ
- JSON: ไม่จับ key แบบไม่สนตัวพิมพ์เล็ก/ใหญ่อย่าง Go; ค่าผิดชนิดใน setting ที่บันทึกไว้ข้ามทั้ง field (Go ข้ามรายตัวใน array/map); `to_stored` ไม่ escape `< > &` และ U+2028/2029 แบบ Go (อ่านกลับได้เหมือนกันทั้งสองฝั่ง)
- ขนาด body 1 MiB (`readBody`) เป็นงานของ server

พฤติกรรมเดิมที่ตั้งใจคงไว้: patch ที่ส่งแค่ `everyMin` จะเทียบกับ `everyMax` เดิม (= `everyMin` เดิม) จึงตั้งค่าที่มากกว่าเดิมไม่ได้ถ้าไม่ส่ง `everyMax` มาด้วย (`INVALID_EVERY`)

เพิ่มจาก Go: แต่ละช่องมีข้อความ คำตอบ และเวลาของตัวเอง (`HubCfg::own`, อ่านด้วย `HubCfg::say(id)`); patch ที่มี `"for": [id…]` แก้เฉพาะช่องเหล่านั้น ช่องที่ยังไม่มีของตัวเองใช้ชุดเดิมที่เคยใช้ร่วมกัน

## สิ่งที่ server ต้องต่อ

- เส้นทาง: `GET/PUT /api/reply-hub`, `POST /api/reply-hub/test`, `POST /api/reply-hub/channels`, `DELETE /api/reply-hub/channels/{cid}`, `POST /api/reply-hub/promo/now` — อ่าน/บันทึก setting `reply_hub`, audit (`replyhub.update`, `account.create`, `replyhub.channel.add`), สร้าง id/เวลา, สร้างบัญชีใหม่, ประกอบ `hubView` (monitor, live, ค่าคงที่ gapMin/gapMax/promoMinFloor/promoMaxCeil/sample/promoSample)
- ทะเบียนห้อง: ห้องละ `RoomState` หลัง mutex, hubFor = `cfg.covers(id)` + บัญชีกลางมีจริงและมีคุกกี้ TikTok, `syncExtRooms` หลังบันทึกทุกครั้ง, อัปเดต `hub_seen` / `keeper_seen` เมื่อเพจรายงาน
- ตัวจับเวลา: วน `promo_tick` ทุก 5 วินาที (เริ่มครั้งเดียว), `HubPacer` ตัวเดียวทั้งแอปก่อนส่งคอมเมนต์ทุกครั้ง, cache สคริปที่ parse แล้วตามข้อความสคริป

## ทดสอบ

`tests/go_ported.rs` = 9 เทสต์จาก `backend/replyhub_test.go` (ชื่อเดิมแบบ snake_case) · `tests/extra.rs` = ตรวจ patch, promoNow/promoTick, การวนบรรทัด, ช่องจากที่อื่น, อ่าน config ที่ Go บันทึก
