package main

import (
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"time"

	_ "modernc.org/sqlite"
)

const schema = `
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
`

func openDB(path string) (*sql.DB, error) {
	db, err := sql.Open("sqlite", path+"?_pragma=foreign_keys(1)&_pragma=journal_mode(WAL)&_pragma=busy_timeout(5000)")
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	if _, err := db.Exec(schema); err != nil {
		return nil, err
	}
	// Columns added after the first release.
	for _, stmt := range []string{
		`ALTER TABLE accounts ADD COLUMN user_agent TEXT NOT NULL DEFAULT ''`,
		`ALTER TABLE pin_cues ADD COLUMN product_id TEXT NOT NULL DEFAULT ''`,
		`ALTER TABLE videos ADD COLUMN prepare_state TEXT NOT NULL DEFAULT ''`,
		`ALTER TABLE videos ADD COLUMN prepare_error TEXT NOT NULL DEFAULT ''`,
		`ALTER TABLE sessions ADD COLUMN chat_count INTEGER NOT NULL DEFAULT 0`,
		`ALTER TABLE sessions ADD COLUMN replies_sent INTEGER NOT NULL DEFAULT 0`,
		`ALTER TABLE sessions ADD COLUMN viewers_peak INTEGER NOT NULL DEFAULT 0`,
		`ALTER TABLE sessions ADD COLUMN gmv TEXT NOT NULL DEFAULT ''`,
		`CREATE TABLE IF NOT EXISTS account_options (account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, json TEXT NOT NULL)`,
		`CREATE TABLE IF NOT EXISTS playlist_keyword_rules (id TEXT PRIMARY KEY, playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE, keyword TEXT NOT NULL, response TEXT NOT NULL, match_type TEXT NOT NULL DEFAULT 'contains', enabled INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL)`,
		`CREATE TABLE IF NOT EXISTS products (account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, product_id TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', price TEXT NOT NULL DEFAULT '', image TEXT NOT NULL DEFAULT '', imported_at TEXT NOT NULL, PRIMARY KEY(account_id, product_id))`,
		`CREATE TABLE IF NOT EXISTS session_chat (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL, user TEXT NOT NULL, text TEXT NOT NULL, source TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT '')`,
		`CREATE TABLE IF NOT EXISTS audit (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL DEFAULT '')`,
	} {
		_, _ = db.Exec(stmt) // "duplicate column" on databases that already have it
	}
	return db, nil
}

func newID() string {
	b := make([]byte, 12)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func nowISO() string { return time.Now().UTC().Format(time.RFC3339) }

func nullInt(v sql.NullInt64) *int64 {
	if !v.Valid {
		return nil
	}
	x := v.Int64
	return &x
}
