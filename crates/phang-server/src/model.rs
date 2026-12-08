//! Rows the handlers read, with Go's JSON shapes (field names and order of the Go structs).

use rusqlite::{Connection, OptionalExtension, Row};

use crate::gojson::J;

/// Go `accountCols`.
pub const ACCOUNT_COLS: &str = "id,name,nickname,handle,uid,cookie_enc,cookie_status,verified_at,rtmp_url,stream_key_enc,title,playlist_id,encode_mode,target_mode,auto_stop_seconds,auto_restart_seconds,created_at,user_agent";

/// Go `account`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub nickname: String,
    pub handle: String,
    pub uid: String,
    pub cookie_enc: String,
    pub cookie_status: String,
    pub verified_at: String,
    pub rtmp_url: String,
    pub stream_key_enc: String,
    pub title: String,
    pub playlist_id: String,
    pub encode_mode: String,
    pub target_mode: String,
    pub auto_stop_seconds: Option<i64>,
    pub auto_restart_seconds: Option<i64>,
    pub created_at: String,
    pub user_agent: String,
}

impl Account {
    /// Go `scanAccount`.
    pub fn from_row(r: &Row<'_>) -> rusqlite::Result<Account> {
        Ok(Account {
            id: r.get(0)?,
            name: r.get(1)?,
            nickname: r.get(2)?,
            handle: r.get(3)?,
            uid: r.get(4)?,
            cookie_enc: r.get(5)?,
            cookie_status: r.get(6)?,
            verified_at: r.get(7)?,
            rtmp_url: r.get(8)?,
            stream_key_enc: r.get(9)?,
            title: r.get(10)?,
            playlist_id: r.get(11)?,
            encode_mode: r.get(12)?,
            target_mode: r.get(13)?,
            auto_stop_seconds: r.get(14)?,
            auto_restart_seconds: r.get(15)?,
            created_at: r.get(16)?,
            user_agent: r.get(17)?,
        })
    }

    pub fn has_cookie(&self) -> bool {
        !self.cookie_enc.is_empty()
    }

    pub fn has_stream_key(&self) -> bool {
        !self.stream_key_enc.is_empty()
    }

    /// Go `displayName`.
    pub fn display_name(&self) -> String {
        for s in [&self.name, &self.nickname, &self.handle] {
            if !s.is_empty() {
                return s.clone();
            }
        }
        "บัญชีไม่มีชื่อ".to_string()
    }

    /// The embedded `*account` fields of the JSON (Go struct order).
    pub fn json_fields(&self) -> Vec<(String, J)> {
        vec![
            ("id".into(), J::str(&self.id)),
            ("name".into(), J::str(&self.name)),
            ("nickname".into(), J::str(&self.nickname)),
            ("handle".into(), J::str(&self.handle)),
            ("uid".into(), J::str(&self.uid)),
            ("hasCookie".into(), J::Bool(self.has_cookie())),
            ("cookieStatus".into(), J::str(&self.cookie_status)),
            ("verifiedAt".into(), J::str(&self.verified_at)),
            ("rtmpUrl".into(), J::str(&self.rtmp_url)),
            ("hasStreamKey".into(), J::Bool(self.has_stream_key())),
            ("title".into(), J::str(&self.title)),
            ("playlistId".into(), J::str(&self.playlist_id)),
            ("encodeMode".into(), J::str(&self.encode_mode)),
            ("targetMode".into(), J::str(&self.target_mode)),
            ("autoStopSeconds".into(), J::opt_int(self.auto_stop_seconds)),
            (
                "autoRestartSeconds".into(),
                J::opt_int(self.auto_restart_seconds),
            ),
            ("createdAt".into(), J::str(&self.created_at)),
        ]
    }
}

/// Go `loadAccount`.
pub fn load_account(c: &Connection, id: &str) -> Option<Account> {
    c.query_row(
        &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE id=?"),
        [id],
        Account::from_row,
    )
    .optional()
    .ok()
    .flatten()
}

/// Go `pinCue`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PinCue {
    pub id: String,
    pub product: String,
    pub offset_seconds: i64,
    pub duration_seconds: i64,
    pub product_id: String,
}

impl PinCue {
    pub fn to_json(&self) -> J {
        J::obj([
            ("id", J::str(&self.id)),
            ("product", J::str(&self.product)),
            ("offsetSeconds", J::int(self.offset_seconds)),
            ("durationSeconds", J::int(self.duration_seconds)),
            ("productId", J::str(&self.product_id)),
        ])
    }
}

/// Go `loadCues` (an error gives an empty list there too, since callers drop it).
pub fn load_cues(c: &Connection, item_id: &str) -> Vec<PinCue> {
    let Ok(mut st) = c.prepare(
        "SELECT id,product,offset_seconds,duration_seconds,product_id FROM pin_cues WHERE item_id=? ORDER BY offset_seconds",
    ) else {
        return Vec::new();
    };
    let rows = st.query_map([item_id], |r| {
        Ok(PinCue {
            id: r.get(0)?,
            product: r.get(1)?,
            offset_seconds: r.get(2)?,
            duration_seconds: r.get(3)?,
            product_id: r.get(4)?,
        })
    });
    match rows {
        Ok(rows) => {
            let mut out = Vec::new();
            for r in rows {
                match r {
                    Ok(x) => out.push(x),
                    Err(_) => return Vec::new(),
                }
            }
            out
        }
        Err(_) => Vec::new(),
    }
}

/// Go `clip`: one playlist entry for the stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clip {
    pub item_id: String,
    pub video_id: String,
    pub name: String,
    pub path: String,
    pub duration: f64,
    pub cues: Vec<PinCue>,
}

/// Go `rule` (keyword rules of an account or a playlist).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rule {
    pub id: String,
    pub keyword: String,
    pub response: String,
    pub match_type: String,
    pub enabled: bool,
}

impl Rule {
    pub fn to_json(&self) -> J {
        J::obj([
            ("id", J::str(&self.id)),
            ("keyword", J::str(&self.keyword)),
            ("response", J::str(&self.response)),
            ("matchType", J::str(&self.match_type)),
            ("enabled", J::Bool(self.enabled)),
        ])
    }
}

/// Rules of an account (`rules`) or a playlist (`playlistRules`), `ORDER BY created_at`.
pub fn load_rules(c: &Connection, table: &str, owner_col: &str, owner: &str) -> Vec<Rule> {
    let sql = format!(
        "SELECT id,keyword,response,match_type,enabled FROM {table} WHERE {owner_col}=? ORDER BY created_at"
    );
    let Ok(mut st) = c.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = st.query_map([owner], |r| {
        let en: i64 = r.get(4)?;
        Ok(Rule {
            id: r.get(0)?,
            keyword: r.get(1)?,
            response: r.get(2)?,
            match_type: r.get(3)?,
            enabled: en == 1,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Go `product`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Product {
    pub account_id: String,
    pub product_id: String,
    pub title: String,
    pub price: String,
    pub image: String,
}

impl Product {
    pub fn to_json(&self) -> J {
        J::obj([
            ("accountId", J::str(&self.account_id)),
            ("productId", J::str(&self.product_id)),
            ("title", J::str(&self.title)),
            ("price", J::str(&self.price)),
            ("image", J::str(&self.image)),
        ])
    }
}

/// Go `products(accountID)` ("" = every account).
pub fn load_products(c: &Connection, account_id: &str) -> Vec<Product> {
    let mut q = "SELECT account_id,product_id,title,price,image FROM products".to_string();
    if !account_id.is_empty() {
        q.push_str(" WHERE account_id=?");
    }
    q.push_str(" ORDER BY imported_at, title");
    let Ok(mut st) = c.prepare(&q) else {
        return Vec::new();
    };
    let map = |r: &Row<'_>| {
        Ok(Product {
            account_id: r.get(0)?,
            product_id: r.get(1)?,
            title: r.get(2)?,
            price: r.get(3)?,
            image: r.get(4)?,
        })
    };
    let rows = if account_id.is_empty() {
        st.query_map([], map)
    } else {
        st.query_map([account_id], map)
    };
    match rows {
        Ok(rows) => rows.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Go `sessionRow`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub playlist_name: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: String,
    pub end_reason: String,
    pub clips_played: i64,
    pub pins_fired: i64,
    pub seconds: f64,
    pub chat_count: i64,
    pub replies_sent: i64,
    pub viewers_peak: i64,
    pub gmv: String,
}

impl SessionRow {
    pub fn to_json(&self) -> J {
        J::obj([
            ("id", J::str(&self.id)),
            ("accountId", J::str(&self.account_id)),
            ("accountName", J::str(&self.account_name)),
            ("playlistName", J::str(&self.playlist_name)),
            ("state", J::str(&self.state)),
            ("startedAt", J::str(&self.started_at)),
            ("endedAt", J::str(&self.ended_at)),
            ("endReason", J::str(&self.end_reason)),
            ("clipsPlayed", J::int(self.clips_played)),
            ("pinsFired", J::int(self.pins_fired)),
            ("seconds", J::float(self.seconds)),
            ("chatCount", J::int(self.chat_count)),
            ("repliesSent", J::int(self.replies_sent)),
            ("viewersPeak", J::int(self.viewers_peak)),
            ("gmv", J::str(&self.gmv)),
        ])
    }
}

/// Go `sessionSeconds`: ended − started, or now − started while live.
pub fn session_seconds(start: &str, end: &str) -> f64 {
    let Some(t0) = parse_rfc3339(start) else {
        return 0.0;
    };
    let t1 = if end.is_empty() {
        chrono::Utc::now()
    } else {
        parse_rfc3339(end).unwrap_or_else(chrono::Utc::now)
    };
    let d = t1.signed_duration_since(t0);
    d.num_nanoseconds()
        .map_or(d.num_seconds() as f64, |n| n as f64 / 1e9)
}

/// Go `time.Parse(time.RFC3339, s)` for the values this engine writes.
pub fn parse_rfc3339(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Go `listSessions(where, args...)`.
pub fn list_sessions(
    c: &Connection,
    where_: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Vec<SessionRow> {
    let sql = format!(
        "SELECT id,account_id,account_name,playlist_name,state,started_at,ended_at,end_reason,clips_played,pins_fired,chat_count,replies_sent,viewers_peak,gmv FROM sessions {where_} ORDER BY started_at DESC LIMIT 500"
    );
    let Ok(mut st) = c.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = st.query_map(args, |r| {
        Ok(SessionRow {
            id: r.get(0)?,
            account_id: r.get(1)?,
            account_name: r.get(2)?,
            playlist_name: r.get(3)?,
            state: r.get(4)?,
            started_at: r.get(5)?,
            ended_at: r.get(6)?,
            end_reason: r.get(7)?,
            clips_played: r.get(8)?,
            pins_fired: r.get(9)?,
            seconds: 0.0,
            chat_count: r.get(10)?,
            replies_sent: r.get(11)?,
            viewers_peak: r.get(12)?,
            gmv: r.get(13)?,
        })
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok)
        .map(|mut x| {
            x.seconds = session_seconds(&x.started_at, &x.ended_at);
            x
        })
        .collect()
}

/// The text Go's SQLite driver (modernc.org/sqlite) gives for an error:
/// `"<sqlite3_errstr(code)>: <sqlite3_errmsg> (<extended code>)"`.
pub fn sql_err(e: &rusqlite::Error) -> String {
    match e {
        rusqlite::Error::SqliteFailure(f, msg) => {
            let primary = f.extended_code & 0xff;
            let base = errstr(primary);
            match msg {
                Some(m) => format!("{base}: {m} ({})", f.extended_code),
                None => format!("{base} ({})", f.extended_code),
            }
        }
        other => other.to_string(),
    }
}

/// `sqlite3_errstr` for the primary result codes.
fn errstr(code: i32) -> &'static str {
    match code {
        0 => "not an error",
        1 => "SQL logic error",
        2 => "internal logic error",
        3 => "access permission denied",
        4 => "query aborted",
        5 => "database is locked",
        6 => "database table is locked",
        7 => "out of memory",
        8 => "attempt to write a readonly database",
        9 => "interrupted",
        10 => "disk I/O error",
        11 => "database disk image is malformed",
        12 => "unknown operation",
        13 => "database or disk is full",
        14 => "unable to open database file",
        15 => "locking protocol",
        17 => "database schema has changed",
        18 => "string or blob too big",
        19 => "constraint failed",
        20 => "datatype mismatch",
        21 => "bad parameter or other API misuse",
        22 => "large file support is disabled",
        23 => "authorization denied",
        25 => "column index out of range",
        26 => "file is not a database",
        27 => "notification message",
        28 => "warning message",
        100 => "another row available",
        101 => "no more rows available",
        _ => "unknown error",
    }
}
