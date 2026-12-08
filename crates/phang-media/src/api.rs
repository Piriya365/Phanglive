//! Types the server sees: hooks into other features, events, status, errors.

use std::fmt;

use serde::Serialize;

use crate::store::Account;

/// What the live manager needs from the rest of the engine (rooms/chat, Telegram, reply hub).
/// Every method is called on a blocking thread (never on the async runtime), so it may use the
/// database directly. All have no-op defaults.
pub trait LiveHooks: Send + Sync + 'static {
    /// Go `hubFor(accountID)`: `Some(hub account display name)` when the shared reply account
    /// answers this account's lives (only used for the start warning).
    fn hub_account_name(&self, _account_id: &str) -> Option<String> {
        None
    }
    /// Go `openRoom(sid, a)`: called after ffmpeg started.
    fn open_room(&self, _session_id: &str, _account: &Account) {}
    /// Go `closeRoom(sid)`: called while the session finishes (writes chat totals).
    fn close_room(&self, _session_id: &str) {}
    /// Go `notify(event, accountName, text)` (Telegram). Events: `started`, `stopped`,
    /// `auto_stopped`, `silence_stopped`, `errored`, `restart_failed`.
    fn notify(&self, _event: &str, _account_name: &str, _text: &str) {}
    /// Go `enqueuePin(sid, op, productID)`: op is `pin` or `unpin`. Only called when the cue has
    /// a product id and the account's auto-pin option is on.
    fn enqueue_pin(&self, _session_id: &str, _op: &str, _product_id: &str) {}
}

/// Hooks that do nothing (tests, or a server that has no rooms yet).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoHooks;
impl LiveHooks for NoHooks {}

/// Things that happened, for the UI / server (`Media::subscribe`). Serialised with a `type` tag.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LiveEvent {
    /// A session row was created and ffmpeg is running.
    Started {
        session_id: String,
        account_id: String,
    },
    /// First progress from ffmpeg (state `starting` → `live`).
    Live {
        session_id: String,
        account_id: String,
    },
    /// A clip began (also after a loop). `loop_number` counts from 1.
    ClipChanged {
        session_id: String,
        account_id: String,
        clip_index: usize,
        clip_count: usize,
        clip_name: String,
        loop_number: i64,
        clips_played: i64,
    },
    /// A pin cue fired.
    Pin {
        session_id: String,
        account_id: String,
        product: String,
        product_id: String,
    },
    /// A timed pin ended.
    Unpin {
        session_id: String,
        account_id: String,
        product: String,
        product_id: String,
    },
    /// ffmpeg stopped by itself; a restart is scheduled.
    Restarting {
        session_id: String,
        account_id: String,
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        message: String,
    },
    /// ffmpeg is running again after a crash.
    Recovered {
        session_id: String,
        account_id: String,
        attempt: u32,
    },
    /// The session is over. `reason`: manual, auto_stop, silence, shutdown, error.
    /// `state`: stopped or error.
    Ended {
        session_id: String,
        account_id: String,
        reason: String,
        state: String,
        label: String,
    },
    /// After an auto-stop, a new live will start at `at` (RFC 3339 UTC).
    AutoRestartScheduled { account_id: String, at: String },
    /// The scheduled restart could not start; auto-restart is off for this account now.
    AutoRestartFailed { account_id: String, error: String },
    /// A clip preparation finished (`ok=false`: `error` holds prepare_error).
    PrepareFinished {
        video_id: String,
        ok: bool,
        error: String,
    },
}

/// Go `liveStatus` (same JSON names and order).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStatus {
    pub session_id: String,
    pub account_id: String,
    pub state: String,
    pub started_at: String,
    pub clip_index: usize,
    pub clip_count: usize,
    pub clip_name: String,
    pub clip_offset: f64,
    pub clip_duration: f64,
    pub loops: i64,
    pub pinned: String,
    pub next_pin: String,
    pub next_pin_in: f64,
    /// Never set by Go either (kept for the JSON shape: omitted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_stop_at: Option<String>,
}

/// Result of [`crate::Media::start`]. Go answers `201 {"sessionId","warnings"}`; `warnings`
/// is `None` (JSON `null`) when there are none, exactly like Go's nil slice.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub session_id: String,
    pub warnings: Option<Vec<String>>,
}

/// A refused start. `status` 400 = Go `startError` (code+message), 500 = Go `START_FAILED`
/// (message is the error text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl StartError {
    pub(crate) fn bad(code: &'static str, message: &str) -> Self {
        StartError {
            status: 400,
            code,
            message: message.to_owned(),
        }
    }
    pub(crate) fn internal(message: impl fmt::Display) -> Self {
        StartError {
            status: 500,
            code: "START_FAILED",
            message: message.to_string(),
        }
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for StartError {}

/// Go `hStopLive` 409 `NOT_LIVE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotLive;
impl NotLive {
    pub const CODE: &'static str = "NOT_LIVE";
    pub const MESSAGE: &'static str = "บัญชีนี้ไม่ได้ไลฟ์อยู่";
}
impl fmt::Display for NotLive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not live")
    }
}
impl std::error::Error for NotLive {}

/// Error answer of an API-shaped call (`status`, `code`, `message`), Go `apiErr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ApiError {}

/// Error of probe / thumbnail / prepare runs, with Go-like text.
#[derive(Debug)]
pub enum MediaError {
    /// `ไม่พบ ffprobe` / `ไม่พบ ffmpeg`.
    ToolMissing(&'static str),
    /// Non-zero exit / killed: `exit status 1`, `signal: killed`.
    Exit(String),
    /// Could not start or talk to the process.
    Io(std::io::Error),
    /// ffprobe printed something that is not the expected JSON.
    Json(serde_json::Error),
    /// Stopped because the app is closing.
    Interrupted,
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MediaError::ToolMissing(s) => f.write_str(s),
            MediaError::Exit(s) => f.write_str(s),
            MediaError::Io(e) => write!(f, "{e}"),
            MediaError::Json(e) => write!(f, "{e}"),
            MediaError::Interrupted => f.write_str("interrupted"),
        }
    }
}
impl std::error::Error for MediaError {}

impl From<std::io::Error> for MediaError {
    fn from(e: std::io::Error) -> Self {
        MediaError::Io(e)
    }
}
