//! The live routes of Go's stream `manager` (`hStartLive`, `hStopLive`, `hLiveAll`, the live
//! part of an account view). The manager itself — start checks and warnings, the ffmpeg
//! supervisor, `sessions`/`session_logs` rows, auto-stop and auto-restart — is
//! [`phang_media::Media`]; this file only turns its answers into Go's JSON.

use std::sync::Arc;

use phang_media::LiveStatus;

use crate::app::App;
use crate::gojson::J;
use crate::resp::{self, Resp};

/// Go `liveStatus` as Go's `encoding/json` writes it (same names and order; floats Go-style).
pub fn status_json(s: &LiveStatus) -> J {
    J::obj([
        ("sessionId", J::str(&s.session_id)),
        ("accountId", J::str(&s.account_id)),
        ("state", J::str(&s.state)),
        ("startedAt", J::str(&s.started_at)),
        ("clipIndex", J::uint(s.clip_index)),
        ("clipCount", J::uint(s.clip_count)),
        ("clipName", J::str(&s.clip_name)),
        ("clipOffset", J::float(s.clip_offset)),
        ("clipDuration", J::float(s.clip_duration)),
        ("loops", J::int(s.loops)),
        ("pinned", J::str(&s.pinned)),
        ("nextPin", J::str(&s.next_pin)),
        ("nextPinIn", J::float(s.next_pin_in)),
    ])
}

impl App {
    /// Go `m.logf` (also used by the room features): one `session_logs` row.
    pub fn logf(&self, sid: &str, level: &str, stage: &str, message: &str) {
        phang_media::store::session_log(&self.db, sid, level, stage, message);
    }

    /// Go `manager.Status`: the live status JSON (or none) and the next auto restart time.
    pub fn live_status(&self, account_id: &str) -> (Option<J>, String) {
        let (st, next) = self.media.status(account_id);
        (st.as_ref().map(status_json), next)
    }

    /// Go `hStartLive`.
    pub async fn h_start_live(self: &Arc<Self>, id: String) -> Resp {
        match self.media.start(&id, true).await {
            Ok(s) => resp::json(
                201,
                &J::map([
                    ("sessionId", J::str(s.session_id)),
                    ("warnings", s.warnings.map_or(J::Null, J::strs)),
                ]),
            ),
            Err(e) => resp::api_err(e.status, e.code, &e.message),
        }
    }

    /// Go `hStopLive`.
    pub fn h_stop_live(&self, id: &str) -> Resp {
        match self.media.stop(id) {
            Ok(()) => resp::empty(204),
            Err(_) => resp::api_err(
                409,
                phang_media::NotLive::CODE,
                phang_media::NotLive::MESSAGE,
            ),
        }
    }

    /// Go `hLiveAll`.
    pub fn h_live_all(&self) -> Resp {
        let items: Vec<J> = self.media.list().iter().map(status_json).collect();
        resp::json(200, &J::map([("items", J::Arr(items))]))
    }
}
