//! Whether a channel added by @handle (session id `x-…`) is live right now, and which TikTok
//! room (one per broadcast) it is in.
//!
//! The hub window of such a channel stays open on `tiktok.com/@<handle>/live` whether or not the
//! channel is live. TikTok's live data (chat, viewer counts) reaches the page only while a live
//! is on, so a decoded frame in the last [`QUIET`] means "on air". The room id those frames carry
//! changes with every broadcast, so it tells one broadcast from the next.
//!
//! Lives started from this app have their own session per broadcast and a hub window only while
//! live: they are always "on air" and keep their session id as the live key.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};

/// No live data for this long: the channel is not (or no longer) live. TikTok sends viewer
/// counts every few seconds during a live, even when nobody comments.
pub const QUIET: Duration = Duration::from_secs(120);

/// Longest live key the cloud function takes.
const MAX_KEY: usize = 80;

/// A channel added by @handle (its hub window is open even when it is not live).
pub fn watches_channel(session_id: &str) -> bool {
    session_id.starts_with("x-")
}

/// Which broadcast snapshots and comments belong to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRef {
    /// `<session>:<room>` for a channel added by @handle once its room is known, else the
    /// session id.
    pub key: String,
    /// When this app first saw the broadcast (UTC, RFC 3339), if it knows the room.
    pub started_at: Option<String>,
}

#[derive(Clone, Debug)]
struct Seen {
    last: Instant,
    room: Option<String>,
    room_since: DateTime<Utc>,
}

/// Live data seen per session id.
#[derive(Debug, Default)]
pub struct OnAir {
    by_session: HashMap<String, Seen>,
}

impl OnAir {
    /// A frame with live data for `session_id`; `room` when the frame named its room.
    pub fn frame(
        &mut self,
        session_id: &str,
        room: Option<&str>,
        now: Instant,
        wall: DateTime<Utc>,
    ) {
        let room = room.filter(|r| is_room_id(r));
        let e = self
            .by_session
            .entry(session_id.to_string())
            .or_insert_with(|| Seen {
                last: now,
                room: None,
                room_since: wall,
            });
        e.last = now;
        if let Some(r) = room
            && e.room.as_deref() != Some(r)
        {
            e.room = Some(r.to_string());
            e.room_since = wall;
        }
    }

    /// Whether snapshots should be taken now.
    pub fn on_air(&self, session_id: &str, now: Instant) -> bool {
        if !watches_channel(session_id) {
            return true;
        }
        self.by_session
            .get(session_id)
            .is_some_and(|s| now.saturating_duration_since(s.last) <= QUIET)
    }

    /// The broadcast to file things under.
    pub fn live(&self, session_id: &str) -> LiveRef {
        let plain = LiveRef {
            key: session_id.to_string(),
            started_at: None,
        };
        if !watches_channel(session_id) {
            return plain;
        }
        match self.by_session.get(session_id) {
            Some(Seen {
                room: Some(room),
                room_since,
                ..
            }) => {
                let key = format!("{session_id}:{room}");
                if key.len() > MAX_KEY {
                    return plain;
                }
                LiveRef {
                    key,
                    started_at: Some(room_since.to_rfc3339_opts(SecondsFormat::Secs, true)),
                }
            }
            _ => plain,
        }
    }
}

fn is_room_id(s: &str) -> bool {
    (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) && s != "0"
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn wall(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, h, m, 0).unwrap()
    }

    #[test]
    fn own_lives_are_always_on_air_and_keep_their_key() {
        let a = OnAir::default();
        let t = Instant::now();
        assert!(a.on_air("s-123", t));
        assert_eq!(
            a.live("s-123"),
            LiveRef {
                key: "s-123".into(),
                started_at: None
            }
        );
    }

    #[test]
    fn channel_is_on_air_only_while_live_data_comes() {
        let mut a = OnAir::default();
        let t0 = Instant::now();
        assert!(!a.on_air("x-abc", t0), "nothing seen yet");
        a.frame("x-abc", None, t0, wall(10, 0));
        assert!(a.on_air("x-abc", t0 + QUIET));
        assert!(!a.on_air("x-abc", t0 + QUIET + Duration::from_secs(1)));
        a.frame("x-abc", None, t0 + Duration::from_secs(200), wall(10, 3));
        assert!(a.on_air("x-abc", t0 + Duration::from_secs(250)));
        assert!(!a.on_air("x-other", t0), "per channel");
    }

    #[test]
    fn each_broadcast_gets_its_own_key() {
        let mut a = OnAir::default();
        let t = Instant::now();
        // Before the room is known: the channel's session id.
        a.frame("x-abc", None, t, wall(10, 0));
        assert_eq!(a.live("x-abc").key, "x-abc");
        a.frame("x-abc", Some("7450000000000000001"), t, wall(10, 1));
        let first = a.live("x-abc");
        assert_eq!(first.key, "x-abc:7450000000000000001");
        assert_eq!(first.started_at.as_deref(), Some("2026-12-14T10:01:00Z"));
        // Same room again, or a frame without one: unchanged.
        a.frame("x-abc", Some("7450000000000000001"), t, wall(11, 0));
        a.frame("x-abc", None, t, wall(11, 5));
        assert_eq!(a.live("x-abc"), first);
        // Next broadcast.
        a.frame("x-abc", Some("7450000000000000999"), t, wall(20, 0));
        let second = a.live("x-abc");
        assert_eq!(second.key, "x-abc:7450000000000000999");
        assert_eq!(second.started_at.as_deref(), Some("2026-12-14T20:00:00Z"));
    }

    #[test]
    fn odd_room_ids_are_ignored() {
        let mut a = OnAir::default();
        let t = Instant::now();
        for bad in ["", "0", "12a", "123456789012345678901"] {
            a.frame("x-abc", Some(bad), t, wall(10, 0));
        }
        assert_eq!(a.live("x-abc").key, "x-abc");
        assert!(a.on_air("x-abc", t), "still live data");
    }

    #[test]
    fn too_long_keys_fall_back_to_the_session() {
        let mut a = OnAir::default();
        let sid = format!("x-{}", "a".repeat(70));
        a.frame(
            &sid,
            Some("7450000000000000001"),
            Instant::now(),
            wall(10, 0),
        );
        assert_eq!(a.live(&sid).key, sid);
    }
}
