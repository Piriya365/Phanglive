//! The SQLite database, ported from Go `openDB` (`backend/db.go`) plus the generic settings
//! and audit helpers (`getSetting`/`setSetting` in `api.go`, `audit`/`hAudit` in
//! `features.go`).
//!
//! Compatibility rules (rollback to the Go binary must keep working):
//! - [`SCHEMA`] and [`MIGRATIONS`] are Go's SQL byte for byte, run in the same order.
//! - No `PRAGMA user_version` and no other schema change, except
//!   [`LEGACY_TABLE_CHECKS`]: old-layout tables are renamed `legacy_*` so the current ones
//!   get created (Go then works on the same file too).
//! - One connection, like Go's `db.SetMaxOpenConns(1)`: every query is serialised.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::ids::now_iso;
use crate::text::truncate_runes;

/// Pragmas Go puts in the DSN
/// (`?_pragma=foreign_keys(1)&_pragma=journal_mode(WAL)&_pragma=busy_timeout(5000)`), run in
/// that order on the connection when it opens.
pub const PRAGMAS: [&str; 3] = [
    "PRAGMA foreign_keys(1)",
    "PRAGMA journal_mode(WAL)",
    "PRAGMA busy_timeout(5000)",
];

/// Go `schema` constant, verbatim (the stored `CREATE TABLE` text is what `.schema` shows).
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS accounts (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  nickname TEXT NOT NULL DEFAULT '',
  handle TEXT NOT NULL DEFAULT '',
  uid TEXT NOT NULL DEFAULT '',
  cookie_enc TEXT NOT NULL DEFAULT '',
  cookie_status TEXT NOT NULL DEFAULT 'none',
  verified_at TEXT NOT NULL DEFAULT '',
  rtmp_url TEXT NOT NULL DEFAULT '',
  stream_key_enc TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL DEFAULT '',
  playlist_id TEXT NOT NULL DEFAULT '',
  encode_mode TEXT NOT NULL DEFAULT 'copy',
  target_mode TEXT NOT NULL DEFAULT 'rtmp',
  auto_stop_seconds INTEGER,
  auto_restart_seconds INTEGER,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS videos (
  id TEXT PRIMARY KEY,
  filename TEXT NOT NULL,
  path TEXT NOT NULL,
  size_bytes INTEGER NOT NULL DEFAULT 0,
  duration_sec REAL NOT NULL DEFAULT 0,
  width INTEGER NOT NULL DEFAULT 0,
  height INTEGER NOT NULL DEFAULT 0,
  vcodec TEXT NOT NULL DEFAULT '',
  acodec TEXT NOT NULL DEFAULT '',
  thumb_path TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS playlists (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_items (
  id TEXT PRIMARY KEY,
  playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  video_id TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
  position INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS pin_cues (
  id TEXT PRIMARY KEY,
  item_id TEXT NOT NULL REFERENCES playlist_items(id) ON DELETE CASCADE,
  product TEXT NOT NULL,
  offset_seconds INTEGER NOT NULL,
  duration_seconds INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS keyword_rules (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  keyword TEXT NOT NULL,
  response TEXT NOT NULL,
  match_type TEXT NOT NULL DEFAULT 'contains',
  enabled INTEGER NOT NULL DEFAULT 1,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL,
  account_name TEXT NOT NULL DEFAULT '',
  playlist_id TEXT NOT NULL DEFAULT '',
  playlist_name TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL,
  started_at TEXT NOT NULL,
  ended_at TEXT NOT NULL DEFAULT '',
  end_reason TEXT NOT NULL DEFAULT '',
  clips_played INTEGER NOT NULL DEFAULT 0,
  pins_fired INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS session_logs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL,
  at TEXT NOT NULL,
  level TEXT NOT NULL,
  stage TEXT NOT NULL,
  message TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
";

/// Go's "columns added after the first release" list, verbatim and in order. Each runs on
/// every open; errors (e.g. `duplicate column name`) are ignored, as in Go.
pub const MIGRATIONS: [&str; 13] = [
    "ALTER TABLE accounts ADD COLUMN user_agent TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE pin_cues ADD COLUMN product_id TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE videos ADD COLUMN prepare_state TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE videos ADD COLUMN prepare_error TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE sessions ADD COLUMN chat_count INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE sessions ADD COLUMN replies_sent INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE sessions ADD COLUMN viewers_peak INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE sessions ADD COLUMN gmv TEXT NOT NULL DEFAULT ''",
    "CREATE TABLE IF NOT EXISTS account_options (account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, json TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS playlist_keyword_rules (id TEXT PRIMARY KEY, playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE, keyword TEXT NOT NULL, response TEXT NOT NULL, match_type TEXT NOT NULL DEFAULT 'contains', enabled INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS products (account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, product_id TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', price TEXT NOT NULL DEFAULT '', image TEXT NOT NULL DEFAULT '', imported_at TEXT NOT NULL, PRIMARY KEY(account_id, product_id))",
    "CREATE TABLE IF NOT EXISTS session_chat (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL, user TEXT NOT NULL, text TEXT NOT NULL, source TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT '')",
    "CREATE TABLE IF NOT EXISTS audit (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL DEFAULT '')",
];

/// Max characters of an audit detail before it is cut with `…` (Go `truncate(detail, 300)`).
pub const AUDIT_DETAIL_MAX: usize = 300;
/// Rows `GET /api/audit` returns (Go `hAudit`).
pub const AUDIT_LIST_LIMIT: u32 = 300;
/// Rows the diagnostics zip includes (Go `audit.json`).
pub const AUDIT_DIAGNOSTICS_LIMIT: u32 = 500;

/// One row of the activity log, as Go's `hAudit` returns it (`at`, `action`, `detail`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub at: String,
    pub action: String,
    pub detail: String,
}

/// The engine's database: one SQLite connection behind a mutex.
#[derive(Debug)]
pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
    migration_errors: Vec<String>,
    legacy_renamed: Vec<(String, String)>,
}

/// Tables the app before 2026-11 created under the same names with a different layout,
/// with a column the current layout has and the old one lacks. `CREATE TABLE IF NOT EXISTS`
/// skips them, so every query on them fails (Go has the same problem).
pub const LEGACY_TABLE_CHECKS: [(&str, &str); 2] = [
    ("playlist_items", "playlist_id"),
    ("sessions", "account_id"),
];

/// Move old-layout tables aside as `legacy_<name>` (keeping their rows) so [`SCHEMA`]
/// creates the current ones. `legacy_alter_table` stops SQLite from rewriting other tables'
/// `REFERENCES <name>` to the renamed table (only when `foreign_keys` is off, so it is
/// switched off for the rename), so they point at the new one. Go runs the same
/// `CREATE TABLE IF NOT EXISTS`, so rolling back to the Go binary sees the fixed layout.
fn repair_legacy_tables(conn: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stale = Vec::new();
    for (table, column) in LEGACY_TABLE_CHECKS {
        let exists: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |r| r.get(0),
        )?;
        if !exists {
            continue;
        }
        let has_column: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info(?1) WHERE name=?2",
            [table, column],
            |r| r.get(0),
        )?;
        if !has_column {
            stale.push(table);
        }
    }
    if stale.is_empty() {
        return Ok(Vec::new());
    }
    const RESTORE: &str = "{end}; PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys(1)";
    let mut renamed = Vec::new();
    conn.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; BEGIN IMMEDIATE")?;
    let result = (|| {
        for table in stale {
            let mut target = format!("legacy_{table}");
            let mut n = 2;
            while conn.query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE name=?1",
                [&target],
                |r| r.get::<_, bool>(0),
            )? {
                target = format!("legacy_{table}_{n}");
                n += 1;
            }
            conn.execute_batch(&format!("ALTER TABLE \"{table}\" RENAME TO \"{target}\""))?;
            renamed.push((table.to_string(), target));
        }
        Ok(())
    })();
    match result {
        Ok(()) => conn.execute_batch(RESTORE.replace("{end}", "COMMIT").as_str())?,
        Err(e) => {
            let _ = conn.execute_batch(RESTORE.replace("{end}", "ROLLBACK").as_str());
            return Err(e);
        }
    }
    Ok(renamed)
}

impl Db {
    /// Go `openDB(path)`: open (or create) the file, apply [`PRAGMAS`], run [`SCHEMA`]
    /// (an error here fails the open), then every [`MIGRATIONS`] statement, ignoring errors.
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let conn = Connection::open(&path)?;
        for p in PRAGMAS {
            run_pragma(&conn, p)?;
        }
        let legacy_renamed = repair_legacy_tables(&conn)?;
        conn.execute_batch(SCHEMA)?;
        let mut migration_errors = Vec::new();
        for stmt in MIGRATIONS {
            if let Err(e) = conn.execute_batch(stmt) {
                // "duplicate column name" is the expected case on an existing database; Go
                // drops every error here, so do we, but keep the unexpected ones for logging.
                let msg = e.to_string();
                if !msg.contains("duplicate column name") {
                    migration_errors.push(format!("{stmt}: {msg}"));
                }
            }
        }
        Ok(Db {
            conn: Mutex::new(conn),
            path,
            migration_errors,
            legacy_renamed,
        })
    }

    /// Tables [`Db::open`] moved aside because they had a pre-2026-11 layout, as
    /// `(old name, new name)`. Empty on a healthy database.
    pub fn legacy_renamed(&self) -> &[(String, String)] {
        &self.legacy_renamed
    }

    /// The file this database was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Migration errors other than `duplicate column name` from [`Db::open`]. Go discards
    /// these silently; the server may want to log them. Empty on a healthy database.
    pub fn migration_errors(&self) -> &[String] {
        &self.migration_errors
    }

    /// Exclusive access to the single connection (Go `SetMaxOpenConns(1)`). Keep the guard
    /// short: every other caller waits for it. A panic while holding it does not poison the
    /// database for later callers.
    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Go `getSetting`: the stored value, or `""` when missing or on any error.
    pub fn get_setting(&self, key: &str) -> String {
        self.try_get_setting(key).ok().flatten().unwrap_or_default()
    }

    /// Like [`Db::get_setting`] but tells "missing" (`None`) and errors apart.
    pub fn try_get_setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn()
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                text_lossy(r, 0)
            })
            .optional()
    }

    /// Go `setSetting`: insert or replace the value.
    pub fn set_setting(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Storage half of Go `(*server).audit`: append `(nowISO(), action, truncate(detail, 300))`.
    /// The account-name prefix is feature logic; build it with [`audit_detail`] first.
    /// Go ignores the error; callers may too.
    pub fn audit(&self, action: &str, detail: &str) -> rusqlite::Result<()> {
        self.audit_at(&now_iso(), action, detail)
    }

    /// [`Db::audit`] with an explicit timestamp (for tests and replays).
    pub fn audit_at(&self, at: &str, action: &str, detail: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO audit(at,action,detail) VALUES(?,?,?)",
            params![at, action, truncate_runes(detail, AUDIT_DETAIL_MAX)],
        )?;
        Ok(())
    }

    /// Newest audit rows first (`ORDER BY id DESC LIMIT n`). Go's handlers turn a query error
    /// into an empty list.
    pub fn recent_audit(&self, limit: u32) -> rusqlite::Result<Vec<AuditEntry>> {
        let conn = self.conn();
        let mut st = conn.prepare("SELECT at,action,detail FROM audit ORDER BY id DESC LIMIT ?")?;
        let rows = st.query_map([limit], |r| {
            Ok(AuditEntry {
                at: text_lossy(r, 0)?,
                action: text_lossy(r, 1)?,
                detail: text_lossy(r, 2)?,
            })
        })?;
        rows.collect()
    }

    /// Go startup step in `main()`: sessions a crash left live are closed.
    /// Returns the number of sessions changed.
    pub fn close_stale_sessions(&self) -> rusqlite::Result<usize> {
        self.conn().execute(
            "UPDATE sessions SET state='stopped', end_reason='shutdown', ended_at=? WHERE ended_at=''",
            [now_iso()],
        )
    }

    /// `PRAGMA wal_checkpoint(TRUNCATE)`: fold the WAL into the main file. Go never does this;
    /// the research plan suggests it at shutdown before handing the file back to Go.
    pub fn checkpoint_truncate(&self) -> rusqlite::Result<()> {
        run_pragma(&self.conn(), "PRAGMA wal_checkpoint(TRUNCATE)")
    }
}

/// Go's account prefix for an audit detail: `strings.TrimSpace(name + " " + detail)`.
pub fn audit_detail(display_name: &str, detail: &str) -> String {
    format!("{display_name} {detail}").trim().to_owned()
}

/// Run a statement that may return rows (most pragmas do) and discard them.
fn run_pragma(conn: &Connection, sql: &str) -> rusqlite::Result<()> {
    let mut st = conn.prepare(sql)?;
    let mut rows = st.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

/// Read a TEXT column into a `String` without failing: invalid UTF-8 is replaced with U+FFFD
/// (Go would keep the raw bytes), numbers become text (REAL formatting may differ from Go's
/// `strconv.FormatFloat(.., 'g', -1, 64)`), NULL becomes "" (Go's Scan would fail). The
/// columns read here are TEXT NOT NULL written as valid UTF-8, so none of this happens in
/// practice.
fn text_lossy(r: &Row<'_>, idx: usize) -> rusqlite::Result<String> {
    Ok(match r.get_ref(idx)? {
        ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("phanglive.db")).unwrap();
        (dir, db)
    }

    #[test]
    fn open_sets_pragmas() {
        let (_d, db) = temp_db();
        let c = db.conn();
        let fk: i64 = c
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        let jm: String = c
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        let bt: i64 = c
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        let uv: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!((fk, jm.as_str(), bt, uv), (1, "wal", 5000, 0));
        drop(c);
        assert!(
            db.migration_errors().is_empty(),
            "{:?}",
            db.migration_errors()
        );
    }

    #[test]
    fn reopen_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("phanglive.db");
        let schema = |db: &Db| -> Vec<String> {
            let c = db.conn();
            let mut st = c
                .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
                .unwrap();
            st.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let first = schema(&Db::open(&p).unwrap());
        let db2 = Db::open(&p).unwrap();
        assert!(
            db2.migration_errors().is_empty(),
            "{:?}",
            db2.migration_errors()
        );
        assert_eq!(schema(&db2), first);
        assert!(
            first
                .iter()
                .any(|s| s.contains("user_agent TEXT NOT NULL DEFAULT ''"))
        );
    }

    #[test]
    fn foreign_keys_cascade() {
        let (_d, db) = temp_db();
        let c = db.conn();
        c.execute_batch(
            "INSERT INTO accounts(id,created_at) VALUES('a','t');
             INSERT INTO account_options(account_id,json) VALUES('a','{}');
             DELETE FROM accounts WHERE id='a';",
        )
        .unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM account_options", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        assert!(
            c.execute(
                "INSERT INTO account_options(account_id,json) VALUES('zz','{}')",
                []
            )
            .is_err()
        );
    }

    #[test]
    fn settings_round_trip() {
        let (_d, db) = temp_db();
        assert_eq!(db.get_setting("ffmpeg_path"), "");
        assert_eq!(db.try_get_setting("ffmpeg_path").unwrap(), None);
        db.set_setting("ffmpeg_path", "/opt/homebrew/bin/ffmpeg")
            .unwrap();
        assert_eq!(db.get_setting("ffmpeg_path"), "/opt/homebrew/bin/ffmpeg");
        db.set_setting("ffmpeg_path", "").unwrap();
        assert_eq!(
            db.try_get_setting("ffmpeg_path").unwrap(),
            Some(String::new())
        );
        db.set_setting("reply_hub", "{\"channels\":[\"ไลฟ์ร้าน\"]}")
            .unwrap();
        assert_eq!(db.get_setting("reply_hub"), "{\"channels\":[\"ไลฟ์ร้าน\"]}");
        let n: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM settings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn audit_round_trip() {
        let (_d, db) = temp_db();
        db.audit_at("2026-12-08T01:00:00Z", "account.create", "ร้านเอ")
            .unwrap();
        db.audit_at("2026-12-08T01:00:01Z", "live.start", "")
            .unwrap();
        let long = "ก".repeat(301);
        db.audit("products.import", &long).unwrap();
        let all = db.recent_audit(AUDIT_LIST_LIMIT).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].action, "products.import");
        assert_eq!(all[0].detail, format!("{}…", "ก".repeat(300)));
        assert_eq!(all[0].at.len(), 20);
        assert_eq!(
            all[2],
            AuditEntry {
                at: "2026-12-08T01:00:00Z".into(),
                action: "account.create".into(),
                detail: "ร้านเอ".into()
            }
        );
        assert_eq!(db.recent_audit(1).unwrap().len(), 1);
    }

    #[test]
    fn audit_detail_prefix() {
        assert_eq!(audit_detail("ร้านเอ", ""), "ร้านเอ");
        assert_eq!(audit_detail("ร้านเอ", "12 รายการ"), "ร้านเอ 12 รายการ");
        assert_eq!(audit_detail("", "x"), "x");
        assert_eq!(audit_detail(" a ", " b\n"), "a   b");
    }

    #[test]
    fn stale_sessions_closed() {
        let (_d, db) = temp_db();
        db.conn()
            .execute_batch(
                "INSERT INTO sessions(id,account_id,state,started_at) VALUES('s1','a','live','t');
                 INSERT INTO sessions(id,account_id,state,started_at,ended_at,end_reason) VALUES('s2','a','stopped','t','t2','user');",
            )
            .unwrap();
        assert_eq!(db.close_stale_sessions().unwrap(), 1);
        let (state, reason, ended): (String, String, String) = db
            .conn()
            .query_row(
                "SELECT state,end_reason,ended_at FROM sessions WHERE id='s1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (state.as_str(), reason.as_str(), ended.len()),
            ("stopped", "shutdown", 20)
        );
        assert_eq!(db.close_stale_sessions().unwrap(), 0);
    }

    #[test]
    fn checkpoint_works() {
        let (_d, db) = temp_db();
        db.set_setting("k", "v").unwrap();
        db.checkpoint_truncate().unwrap();
        assert_eq!(db.get_setting("k"), "v");
    }

    fn columns(c: &Connection, table: &str) -> Vec<String> {
        let mut st = c.prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
        st.query_map([table], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn legacy_tables_renamed_and_rows_kept() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("phanglive.db");
        {
            // The pre-2026-11 app's layout for these two names, plus a current pin_cues
            // that references playlist_items.
            let c = Connection::open(&p).unwrap();
            c.execute_batch(
                "CREATE TABLE clips (id TEXT PRIMARY KEY);
                 INSERT INTO clips VALUES ('c1');
                 CREATE TABLE playlist_items (position INTEGER PRIMARY KEY, clip_id TEXT NOT NULL REFERENCES clips(id) ON DELETE CASCADE);
                 INSERT INTO playlist_items VALUES (1,'c1');
                 CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at TEXT, ended_at TEXT, end_reason TEXT);
                 INSERT INTO sessions VALUES ('s1','a','b','c'),('s2','a','b','c');
                 CREATE TABLE legacy_sessions (x);
                 CREATE TABLE pin_cues (id TEXT PRIMARY KEY, item_id TEXT NOT NULL REFERENCES playlist_items(id) ON DELETE CASCADE, product TEXT NOT NULL, offset_seconds INTEGER NOT NULL, duration_seconds INTEGER NOT NULL DEFAULT 0);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(
            db.legacy_renamed(),
            &[
                (
                    "playlist_items".to_string(),
                    "legacy_playlist_items".to_string()
                ),
                ("sessions".to_string(), "legacy_sessions_2".to_string()),
            ]
        );
        let c = db.conn();
        assert_eq!(
            columns(&c, "playlist_items"),
            ["id", "playlist_id", "video_id", "position"]
        );
        assert!(columns(&c, "sessions").contains(&"account_id".to_string()));
        assert!(columns(&c, "sessions").contains(&"gmv".to_string()));
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM legacy_playlist_items", [], |r| {
                r.get(0)
            })
            .unwrap();
        let m: i64 = c
            .query_row("SELECT COUNT(*) FROM legacy_sessions_2", [], |r| r.get(0))
            .unwrap();
        assert_eq!((n, m), (1, 2));
        let pin_sql: String = c
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name='pin_cues'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            pin_sql.contains("REFERENCES playlist_items(id)"),
            "{pin_sql}"
        );
        let legacy_alter: i64 = c
            .query_row("PRAGMA legacy_alter_table", [], |r| r.get(0))
            .unwrap();
        assert_eq!(legacy_alter, 0);
        let fk: i64 = c
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
        // The new tables work: the query behind GET /api/videos runs.
        c.execute_batch(
            "SELECT (SELECT COUNT(DISTINCT playlist_id) FROM playlist_items i WHERE i.video_id=v.id) FROM videos v",
        )
        .unwrap();
        drop(c);
        drop(db);
        // Second open: nothing left to rename.
        assert!(Db::open(&p).unwrap().legacy_renamed().is_empty());
    }
}
