# phang-core (M1)

แกนกลางของเครื่องยนต์ ผังไลฟ์ ที่ย้ายจาก Go (`backend/db.go` และส่วนที่ไม่ใช่ handler ใน `backend/main.go`)
ไม่เปลี่ยน schema ไม่แตะ `PRAGMA user_version` เพื่อให้สลับกลับไปใช้ไบนารี Go ได้ (rollback)

## ตารางเทียบกับ Go

| Rust | Go | หมายเหตุ |
|---|---|---|
| `db::Db::open` | `openDB` (`db.go`) | pragma ตาม DSN เดิม (`foreign_keys(1)`, `journal_mode(WAL)`, `busy_timeout(5000)`) แล้วรัน `SCHEMA` ตามด้วย `MIGRATIONS` ตามลำดับเดิม ข้าม error ของ migration เหมือน Go |
| `db::SCHEMA`, `db::MIGRATIONS`, `db::PRAGMAS` | `schema`, รายการ ALTER/CREATE ใน `openDB`, DSN | คัดลอกตรงตัว มีเทสต์เทียบกับซอร์ส Go |
| `Db::conn()` (Mutex ครอบ connection เดียว) | `db.SetMaxOpenConns(1)` | ทุก query ต่อคิวกันเหมือน Go |
| `Db::migration_errors()` | – | Go ทิ้ง error เงียบๆ ตัวนี้เก็บ error ที่ไม่ใช่ `duplicate column name` ไว้ให้ log |
| `Db::get_setting` / `try_get_setting` / `set_setting` | `getSetting` / `setSetting` (`api.go`) | `get_setting` คืน `""` เมื่อไม่มีหรือ error เหมือน Go |
| `Db::audit` / `audit_at` | ส่วนเขียนของ `(*server).audit` (`features.go`) | ตัด detail ที่ 300 ตัวอักษร + `…` |
| `db::audit_detail` | ส่วนเติมชื่อบัญชีใน `audit` | `strings.TrimSpace(name + " " + detail)` (การหา account อยู่ที่ crate feature) |
| `Db::recent_audit` | query ใน `hAudit` / zip วินิจฉัย | `AUDIT_LIST_LIMIT` = 300, `AUDIT_DIAGNOSTICS_LIMIT` = 500 |
| `Db::close_stale_sessions` | `UPDATE sessions ... WHERE ended_at=''` ใน `main()` | |
| `Db::checkpoint_truncate` | – | ใหม่ ไม่เรียกเอง ให้ server เรียกตอนปิด (ตามแผนวิจัย 4.2) |
| `ids::new_id` | `newID` | 12 ไบต์สุ่มจาก OS → hex ตัวเล็ก 24 ตัว |
| `ids::now_iso`, `ids::format_iso` | `nowISO` | `2026-12-08T09:05:03Z` (UTC, วินาทีเต็ม ตัดเศษไม่ปัด) |
| `text::truncate_runes` | `truncate` (`stream.go`) | นับเป็นตัวอักษร (rune) |
| `guard::check_host`, `guard::split_host_port`, `guard::effective_host` | `guard`, `net.SplitHostPort`, `r.Host` | อนุญาตเฉพาะ `127.0.0.1` / `localhost` ตรงตัว · Go ไม่มี token/Origin check |
| `guard::FORBIDDEN_*` | `http.Error(w, "forbidden", 403)` | body `forbidden\n`, `text/plain; charset=utf-8`, `nosniff` |
| `cli::parse_flags`, `cli::usage`, `cli::FlagError` | แพ็กเกจ `flag` ใน `main()` | `-data`, `-web`, `-port` ตามกติกา Go (`-x v`, `-x=v`, `--x`, `0x..` ฯลฯ) |
| `cli::resolve_data_dir`, `cli::ensure_data_dir`, `cli::db_path` | `-data` ว่าง → `~/.phanglive`, `MkdirAll(0755)`, `phanglive.db` | |
| `cli::listen_addr`, `cli::listen_line` | `127.0.0.1:%d`, `LISTEN %d\n` | Electron รอ `/LISTEN (\d+)/` ทาง stdout |
| `cli::APP_VERSION` ฯลฯ | `appVersion`, `ReadHeaderTimeout`, shutdown 3 วินาที | |
| (ใช้ `Option<i64>` ตรงๆ) | `nullInt` | |

## ทดสอบ

```sh
. "$HOME/.cargo/env"
cargo fmt -p phang-core --check
cargo clippy -p phang-core --all-targets -- -D warnings
cargo test -p phang-core
```

`tests/go_compat.rs` build Go backend ลง `target/tmp` (ออฟไลน์ `GOPROXY=off`) แล้วรันใน temp dir เท่านั้น
ข้ามพร้อมพิมพ์เหตุผลถ้าไม่มี `go` หรือ `sqlite3` ในเครื่อง ไม่แตะ `~/Library/Application Support/ผังไลฟ์`
