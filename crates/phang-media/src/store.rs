//! Database reads/writes with Go's exact SQL (api.go `loadAccount`/`loadClips`/`loadCues`/
//! `clipFormatWarning`, features.go `options`, stream.go session rows). All functions are
//! synchronous: call them from a blocking thread.

use std::collections::BTreeSet;

use phang_core::{Db, now_iso};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::args::Overlay;
use crate::progress::PinCue;

/// Go `account` (the columns `accountCols` selects).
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
    /// Sealed with the vault; never log or show.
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
    /// Go `displayName`.
    pub fn display_name(&self) -> String {
        [&self.name, &self.nickname, &self.handle]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "บัญชีไม่มีชื่อ".into())
    }

    pub fn has_cookie(&self) -> bool {
        !self.cookie_enc.is_empty()
    }
}

/// Go `accountCols`.
pub const ACCOUNT_COLS: &str = "id,name,nickname,handle,uid,cookie_enc,cookie_status,verified_at,rtmp_url,stream_key_enc,title,playlist_id,encode_mode,target_mode,auto_stop_seconds,auto_restart_seconds,created_at,user_agent";

/// Go `loadAccount`.
pub fn load_account(db: &Db, id: &str) -> rusqlite::Result<Account> {
    db.conn().query_row(
        &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE id=?"),
        [id],
        |r| {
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
        },
    )
}

/// Go `clip`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clip {
    pub item_id: String,
    pub video_id: String,
    pub name: String,
    pub path: String,
    pub duration: f64,
    pub cues: Vec<PinCue>,
}

/// Go `loadClips`: `(clips, playlist name)`.
pub fn load_clips(db: &Db, playlist_id: &str) -> rusqlite::Result<(Vec<Clip>, String)> {
    let conn = db.conn();
    let name: String = conn.query_row(
        "SELECT name FROM playlists WHERE id=?",
        [playlist_id],
        |r| r.get(0),
    )?;
    let mut st = conn.prepare("SELECT i.id, v.id, v.filename, v.path, v.duration_sec FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.playlist_id=? ORDER BY i.position")?;
    let mut out: Vec<Clip> = st
        .query_map([playlist_id], |r| {
            Ok(Clip {
                item_id: r.get(0)?,
                video_id: r.get(1)?,
                name: r.get(2)?,
                path: r.get(3)?,
                duration: r.get(4)?,
                cues: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(st);
    for c in &mut out {
        // Go: `out[i].Cues, _ = s.loadCues(...)` — an error leaves no cues.
        c.cues = load_cues_conn(&conn, &c.item_id).unwrap_or_default();
    }
    Ok((out, name))
}

fn load_cues_conn(conn: &rusqlite::Connection, item_id: &str) -> rusqlite::Result<Vec<PinCue>> {
    let mut st = conn.prepare("SELECT id,product,offset_seconds,duration_seconds,product_id FROM pin_cues WHERE item_id=? ORDER BY offset_seconds")?;
    st.query_map([item_id], |r| {
        Ok(PinCue {
            id: r.get(0)?,
            product: r.get(1)?,
            offset_seconds: r.get(2)?,
            duration_seconds: r.get(3)?,
            product_id: r.get(4)?,
        })
    })?
    .collect()
}

/// Go `clipFormatWarning` (pass-through mode needs one size/codec set).
pub fn clip_format_warning(db: &Db, clips: &[Clip]) -> Option<String> {
    let conn = db.conn();
    let mut formats = BTreeSet::new();
    for c in clips {
        let row = conn
            .query_row(
                "SELECT width,height,vcodec,acodec FROM videos WHERE id=?",
                [&c.video_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .ok();
        if let Some((w, h, vc, ac)) = row {
            formats.insert(format!("{w}x{h} {vc} {ac}"));
        }
    }
    (formats.len() > 1).then(|| "คลิปในเพลย์ลิสต์มีขนาด/รูปแบบต่างกัน — โหมดส่งต่อไฟล์ตรงอาจภาพค้างตอนเปลี่ยนคลิป แนะนำกด “เตรียมคลิป” ในหน้า “คลิป” หรือเปลี่ยนเป็นเข้ารหัสใหม่".to_owned())
}

/// The part of Go `accountOptions` the live manager reads.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountOptions {
    pub proxy_url: String,
    pub keyword_reply: bool,
    pub ai_reply: bool,
    pub ai_notes: String,
    pub ai_banned: String,
    pub auto_pin: bool,
    pub silence_stop: bool,
    pub overlay: Overlay,
}

impl Default for AccountOptions {
    /// Go `defaultOptions()`.
    fn default() -> Self {
        AccountOptions {
            proxy_url: String::new(),
            keyword_reply: true,
            ai_reply: false,
            ai_notes: String::new(),
            ai_banned: String::new(),
            auto_pin: true,
            silence_stop: true,
            overlay: Overlay::default(),
        }
    }
}

/// Go `json.Unmarshal` of the stored options over the defaults: keys match case-insensitively,
/// `null` leaves a field alone, a value of the wrong type is skipped (Go records an error but
/// keeps decoding the rest, and `options` ignores the error).
pub fn parse_options(js: &str) -> AccountOptions {
    let mut o = AccountOptions::default();
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(js) else {
        return o;
    };
    for (k, v) in &m {
        let k = k.to_ascii_lowercase();
        match k.as_str() {
            "proxyurl" => set_str(&mut o.proxy_url, v),
            "keywordreply" => set_bool(&mut o.keyword_reply, v),
            "aireply" => set_bool(&mut o.ai_reply, v),
            "ainotes" => set_str(&mut o.ai_notes, v),
            "aibanned" => set_str(&mut o.ai_banned, v),
            "autopin" => set_bool(&mut o.auto_pin, v),
            "silencestop" => set_bool(&mut o.silence_stop, v),
            "overlay" => {
                if let Value::Object(ov) = v {
                    for (k, v) in ov {
                        match k.to_ascii_lowercase().as_str() {
                            "path" => set_str(&mut o.overlay.path, v),
                            "pos" => set_str(&mut o.overlay.pos, v),
                            "scale" => set_int(&mut o.overlay.scale, v),
                            "opacity" => set_int(&mut o.overlay.opacity, v),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    o
}

fn set_str(f: &mut String, v: &Value) {
    if let Value::String(s) = v {
        *f = s.clone();
    }
}
fn set_bool(f: &mut bool, v: &Value) {
    if let Value::Bool(b) = v {
        *f = *b;
    }
}
fn set_int(f: &mut i64, v: &Value) {
    if let Some(i) = v.as_i64() {
        *f = i;
    }
}

/// Go `(*server).options(accountID)`.
pub fn load_options(db: &Db, account_id: &str) -> AccountOptions {
    let js: Option<String> = db
        .conn()
        .query_row(
            "SELECT json FROM account_options WHERE account_id=?",
            [account_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    js.map(|j| parse_options(&j)).unwrap_or_default()
}

/// Go `m.logf`: one `session_logs` row. Errors are ignored, as in Go.
pub fn session_log(db: &Db, sid: &str, level: &str, stage: &str, message: &str) {
    let _ = db.conn().execute(
        "INSERT INTO session_logs(session_id,at,level,stage,message) VALUES(?,?,?,?,?)",
        params![sid, now_iso(), level, stage, message],
    );
}

/// Go `(*server).audit(action, accountID, detail)`.
pub fn audit(db: &Db, action: &str, account_id: &str, detail: &str) {
    let mut detail = detail.to_owned();
    if !account_id.is_empty()
        && let Ok(a) = load_account(db, account_id)
    {
        detail = phang_core::db::audit_detail(&a.display_name(), &detail);
    }
    let _ = db.audit(action, &detail);
}

/// One row of a live session, as Go's queries read it back (for tests and the server).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionRow {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub playlist_id: String,
    pub playlist_name: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: String,
    pub end_reason: String,
    pub clips_played: i64,
    pub pins_fired: i64,
}

pub fn load_session(db: &Db, sid: &str) -> rusqlite::Result<SessionRow> {
    db.conn().query_row(
        "SELECT id,account_id,account_name,playlist_id,playlist_name,state,started_at,ended_at,end_reason,clips_played,pins_fired FROM sessions WHERE id=?",
        [sid],
        |r| {
            Ok(SessionRow {
                id: r.get(0)?,
                account_id: r.get(1)?,
                account_name: r.get(2)?,
                playlist_id: r.get(3)?,
                playlist_name: r.get(4)?,
                state: r.get(5)?,
                started_at: r.get(6)?,
                ended_at: r.get(7)?,
                end_reason: r.get(8)?,
                clips_played: r.get(9)?,
                pins_fired: r.get(10)?,
            })
        },
    )
}

/// `(level, stage, message)` of a session's log, oldest first.
pub fn session_logs(db: &Db, sid: &str) -> rusqlite::Result<Vec<(String, String, String)>> {
    let conn = db.conn();
    let mut st = conn
        .prepare("SELECT level,stage,message FROM session_logs WHERE session_id=? ORDER BY id")?;
    st.query_map([sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_merge_like_go() {
        let d = AccountOptions::default();
        assert_eq!(parse_options("not json"), d);
        assert_eq!(parse_options("{}"), d);
        let o = parse_options(
            r#"{"autoPin":false,"SILENCESTOP":false,"aiReply":"yes","overlay":{"path":"/o.png","scale":30.5,"opacity":50},"keywordReply":null}"#,
        );
        assert!(!o.auto_pin);
        assert!(!o.silence_stop);
        assert!(!o.ai_reply); // wrong type skipped
        assert!(o.keyword_reply); // null keeps the default
        assert_eq!(o.overlay.path, "/o.png");
        assert_eq!(o.overlay.scale, 20); // 30.5 is not an int → skipped
        assert_eq!(o.overlay.opacity, 50);
        assert_eq!(o.overlay.pos, "tr");
    }

    #[test]
    fn display_name_order() {
        let mut a = Account::default();
        assert_eq!(a.display_name(), "บัญชีไม่มีชื่อ");
        a.handle = "h".into();
        assert_eq!(a.display_name(), "h");
        a.nickname = "n".into();
        assert_eq!(a.display_name(), "n");
        a.name = "x".into();
        assert_eq!(a.display_name(), "x");
    }
}
