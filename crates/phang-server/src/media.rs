//! The server's side of `phang-media`: the [`LiveHooks`] the live supervisor calls back into
//! (rooms, Telegram, reply hub, auto-pin queue) and small Go-compatible helpers.
//!
//! Everything ffmpeg/ffprobe — probe, thumbnails, clip preparation, the live push and its
//! supervision (restart/backoff, clip tracking and pin cues, silence stop, auto-stop/restart)
//! and every write to `sessions` — is done by [`phang_media::Media`] (`App::media`).

use std::process::{Command, Stdio};
use std::sync::Weak;

use phang_media::LiveHooks;

use crate::app::App;

pub use phang_media::proc::{errno_text, start_error_text};

/// Go `overlayOpt` (the logo option of an account, as the options API reads and writes it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayOpt {
    pub path: String,
    pub pos: String,
    pub scale: i64,
    pub opacity: i64,
}

/// First line of `ffmpeg -version` ("" on failure), for the diagnostics export.
pub fn ffmpeg_version(ffmpeg: &str) -> String {
    let out = Command::new(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .split('\n')
            .next()
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

/// What `phang-media` calls back into the engine. Called on blocking threads, so the
/// database and the room map are used directly (like the Go functions they stand for).
pub struct ServerHooks {
    pub app: Weak<App>,
}

impl LiveHooks for ServerHooks {
    fn hub_account_name(&self, account_id: &str) -> Option<String> {
        let app = self.app.upgrade()?;
        app.hub_for(account_id).1.map(|a| a.display_name())
    }

    fn open_room(&self, session_id: &str, account: &phang_media::store::Account) {
        if let Some(app) = self.app.upgrade()
            && let Some(a) = app.load_account(&account.id)
        {
            app.open_room(session_id, &a);
        }
    }

    fn close_room(&self, session_id: &str) {
        if let Some(app) = self.app.upgrade() {
            app.close_room(session_id);
        }
    }

    fn notify(&self, event: &str, account_name: &str, text: &str) {
        if let Some(app) = self.app.upgrade() {
            app.notify(event, account_name, text);
        }
    }

    fn enqueue_pin(&self, session_id: &str, op: &str, product_id: &str) {
        if let Some(app) = self.app.upgrade() {
            app.enqueue_pin(session_id, op, product_id);
        }
    }
}
