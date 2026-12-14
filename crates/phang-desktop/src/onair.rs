//! Whether a channel added by @handle (session id `x-…`) is live right now, which TikTok room
//! (one per broadcast) it is in, and whether what the hub page shows is really that channel's
//! live.
//!
//! The hub window of such a channel stays open on `tiktok.com/@<handle>/live` whether or not the
//! channel is live. Three things tell what is going on (sources in the crate README):
//! - the page's own data (`SIGI_STATE`, read once per page load): whose room the page loaded,
//!   its room id and status (4 = ended). It does not change when the page moves on by itself,
//!   so it is only trusted for the load it came with;
//! - the live data frames (chat, viewer counts) and the room id each message carries: they come
//!   only while a live is on, so a frame in the last [`QUIET`] means "on air";
//! - a `WebcastControlMessage` saying the stream ended.
//!
//! Once the page's data names this channel's room, frames from any other room are dropped (the
//! page may play someone else's live while its address stays the same). Replies on such a
//! channel go out only while the page's data confirms it is this channel's live room.
//!
//! Lives started from this app have their own session per broadcast and a hub window only while
//! live: they are always "on air", keep their session id as the live key, and are not filtered.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;

/// No live data for this long: the channel is not (or no longer) live. TikTok sends viewer
/// counts every few seconds during a live, even when nobody comments.
pub const QUIET: Duration = Duration::from_secs(120);

/// Longest live key the cloud function takes.
const MAX_KEY: usize = 80;

/// `LiveRoom.liveRoomUserInfo.liveRoom.status` (or `.user.status`) of a room that has ended.
const STATUS_ENDED: i64 = 4;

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

/// What the page's own data says about the room it loaded (see `PAGE_ROOM_JS`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PageRoom {
    /// The room host's `@handle`, without `@`.
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub room: String,
    /// `2` live, `4` ended; absent when the page doesn't say.
    #[serde(default)]
    pub status: Option<i64>,
}

#[derive(Clone, Debug)]
struct Seen {
    /// Last frame taken from this channel's room.
    last: Option<Instant>,
    room: Option<String>,
    room_since: DateTime<Utc>,
    /// The room came from the page's data: frames from other rooms are dropped.
    pinned: bool,
    /// TikTok said this room's stream ended.
    ended_room: Option<String>,
    /// The page's data of the current load: `Some(true)` this channel's room and not ended,
    /// `Some(false)` someone else's or ended, `None` not readable.
    page_ok: Option<bool>,
}

/// Live data seen per session id.
#[derive(Debug, Default)]
pub struct OnAir {
    by_session: HashMap<String, Seen>,
}

impl OnAir {
    fn seen(&mut self, session_id: &str, wall: DateTime<Utc>) -> &mut Seen {
        self.by_session
            .entry(session_id.to_string())
            .or_insert_with(|| Seen {
                last: None,
                room: None,
                room_since: wall,
                pinned: false,
                ended_room: None,
                page_ok: None,
            })
    }

    /// The page's data after a (re)load; `None` when it has none the app can read.
    pub fn page(
        &mut self,
        session_id: &str,
        handle: &str,
        page: Option<&PageRoom>,
        wall: DateTime<Utc>,
    ) {
        if !watches_channel(session_id) {
            return;
        }
        let s = self.seen(session_id, wall);
        let Some(p) = page.filter(|p| !p.host.is_empty()) else {
            s.page_ok = None;
            s.pinned = false;
            return;
        };
        let ours = p.host.eq_ignore_ascii_case(handle.trim_start_matches('@'));
        let ok = ours && p.status != Some(STATUS_ENDED) && is_room_id(&p.room);
        s.page_ok = Some(ok);
        if ok {
            if s.room.as_deref() != Some(p.room.as_str()) {
                s.room = Some(p.room.clone());
                s.room_since = wall;
            }
            s.pinned = true;
        } else {
            // Not this channel's live: take nothing until the next load says otherwise.
            s.pinned = false;
            if ours && p.status == Some(STATUS_ENDED) {
                s.ended_room = s.room.clone().or_else(|| Some(p.room.clone()));
            }
        }
    }

    /// Whether a frame whose messages carry `rooms` belongs to this channel.
    pub fn accept(&self, session_id: &str, rooms: &[String]) -> bool {
        if !watches_channel(session_id) {
            return true;
        }
        let Some(s) = self.by_session.get(session_id) else {
            return true;
        };
        if s.page_ok == Some(false) {
            return false;
        }
        match (&s.room, s.pinned) {
            (Some(r), true) => rooms.iter().all(|x| x == r),
            _ => true,
        }
    }

    /// An accepted frame for `session_id`: `rooms` its messages' room ids, `ended` when TikTok
    /// said the stream ended.
    pub fn frame(
        &mut self,
        session_id: &str,
        rooms: &[String],
        ended: bool,
        now: Instant,
        wall: DateTime<Utc>,
    ) {
        let s = self.seen(session_id, wall);
        s.last = Some(now);
        if let Some(r) = rooms.iter().find(|r| is_room_id(r))
            && !s.pinned
            && s.room.as_deref() != Some(r.as_str())
        {
            s.room = Some(r.clone());
            s.room_since = wall;
        }
        if ended {
            s.ended_room = s.room.clone();
        }
    }

    /// Whether snapshots should be taken (and the live counted as on) now.
    pub fn on_air(&self, session_id: &str, now: Instant) -> bool {
        if !watches_channel(session_id) {
            return true;
        }
        self.by_session.get(session_id).is_some_and(|s| {
            s.page_ok != Some(false)
                && s.last
                    .is_some_and(|t| now.saturating_duration_since(t) <= QUIET)
                && !(s.ended_room.is_some() && s.ended_room == s.room)
        })
    }

    /// Whether replies may be typed into the page: for a channel added by @handle only while
    /// the page's data confirms its live room (unreadable data = no replies).
    pub fn may_reply(&self, session_id: &str, now: Instant) -> bool {
        if !watches_channel(session_id) {
            return true;
        }
        self.on_air(session_id, now)
            && self
                .by_session
                .get(session_id)
                .is_some_and(|s| s.page_ok == Some(true))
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

    const R1: &str = "7450000000000000001";
    const R2: &str = "7450000000000000999";

    fn wall(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, h, m, 0).unwrap()
    }

    fn rooms(r: &[&str]) -> Vec<String> {
        r.iter().map(|s| s.to_string()).collect()
    }

    fn page(host: &str, room: &str, status: Option<i64>) -> PageRoom {
        PageRoom {
            host: host.into(),
            room: room.into(),
            status,
        }
    }

    #[test]
    fn own_lives_are_always_on_air_and_keep_their_key() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.page(
            "s-123",
            "shop",
            Some(&page("other", R1, Some(2))),
            wall(10, 0),
        );
        assert!(a.on_air("s-123", t));
        assert!(a.may_reply("s-123", t));
        assert!(a.accept("s-123", &rooms(&[R2])));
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
        a.frame("x-abc", &[], false, t0, wall(10, 0));
        assert!(a.on_air("x-abc", t0 + QUIET));
        assert!(!a.on_air("x-abc", t0 + QUIET + Duration::from_secs(1)));
        a.frame(
            "x-abc",
            &[],
            false,
            t0 + Duration::from_secs(200),
            wall(10, 3),
        );
        assert!(a.on_air("x-abc", t0 + Duration::from_secs(250)));
        assert!(!a.on_air("x-other", t0), "per channel");
    }

    #[test]
    fn each_broadcast_gets_its_own_key_from_frames() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.frame("x-abc", &[], false, t, wall(10, 0));
        assert_eq!(a.live("x-abc").key, "x-abc");
        a.frame("x-abc", &rooms(&[R1]), false, t, wall(10, 1));
        let first = a.live("x-abc");
        assert_eq!(first.key, format!("x-abc:{R1}"));
        assert_eq!(first.started_at.as_deref(), Some("2026-12-14T10:01:00Z"));
        a.frame("x-abc", &rooms(&[R1]), false, t, wall(11, 0));
        a.frame("x-abc", &[], false, t, wall(11, 5));
        assert_eq!(a.live("x-abc"), first);
        a.frame("x-abc", &rooms(&[R2]), false, t, wall(20, 0));
        let second = a.live("x-abc");
        assert_eq!(second.key, format!("x-abc:{R2}"));
        assert_eq!(second.started_at.as_deref(), Some("2026-12-14T20:00:00Z"));
    }

    #[test]
    fn page_data_pins_the_room_and_drops_other_rooms() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.page(
            "x-abc",
            "@Shop",
            Some(&page("shop", R1, Some(2))),
            wall(10, 0),
        );
        assert_eq!(
            a.live("x-abc").key,
            format!("x-abc:{R1}"),
            "known before any frame"
        );
        assert!(a.accept("x-abc", &rooms(&[R1])));
        assert!(a.accept("x-abc", &[]), "chat-only frames without a room");
        assert!(!a.accept("x-abc", &rooms(&[R2])), "someone else's room");
        assert!(!a.accept("x-abc", &rooms(&[R1, R2])));
        a.frame("x-abc", &rooms(&[R1]), false, t, wall(10, 1));
        assert!(a.on_air("x-abc", t));
        assert!(a.may_reply("x-abc", t));
    }

    #[test]
    fn page_of_someone_else_or_ended_stops_everything() {
        let t = Instant::now();
        for p in [page("other", R1, Some(2)), page("shop", R1, Some(4))] {
            let mut a = OnAir::default();
            a.page("x-abc", "shop", Some(&p), wall(10, 0));
            assert!(!a.accept("x-abc", &rooms(&[R1])), "{p:?}");
            a.frame("x-abc", &rooms(&[R1]), false, t, wall(10, 0));
            assert!(!a.on_air("x-abc", t), "{p:?}");
            assert!(!a.may_reply("x-abc", t), "{p:?}");
        }
    }

    #[test]
    fn unreadable_page_data_allows_capture_but_not_replies() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.page("x-abc", "shop", None, wall(10, 0));
        a.frame("x-abc", &rooms(&[R1]), false, t, wall(10, 0));
        assert!(a.accept("x-abc", &rooms(&[R2])), "nothing to compare with");
        assert!(a.on_air("x-abc", t));
        assert!(!a.may_reply("x-abc", t));
    }

    #[test]
    fn stream_end_stops_until_a_new_room() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.page(
            "x-abc",
            "shop",
            Some(&page("shop", R1, Some(2))),
            wall(10, 0),
        );
        a.frame("x-abc", &rooms(&[R1]), false, t, wall(10, 0));
        assert!(a.on_air("x-abc", t));
        a.frame("x-abc", &rooms(&[R1]), true, t, wall(11, 0));
        assert!(!a.on_air("x-abc", t));
        assert!(!a.may_reply("x-abc", t));
        // The next load shows the next broadcast.
        a.page(
            "x-abc",
            "shop",
            Some(&page("shop", R2, Some(2))),
            wall(20, 0),
        );
        a.frame("x-abc", &rooms(&[R2]), false, t, wall(20, 0));
        assert!(a.on_air("x-abc", t));
        assert_eq!(a.live("x-abc").key, format!("x-abc:{R2}"));
    }

    #[test]
    fn odd_room_ids_are_ignored() {
        let mut a = OnAir::default();
        let t = Instant::now();
        a.frame(
            "x-abc",
            &rooms(&["", "0", "12a", "123456789012345678901"]),
            false,
            t,
            wall(10, 0),
        );
        assert_eq!(a.live("x-abc").key, "x-abc");
        assert!(a.on_air("x-abc", t), "still live data");
        a.page(
            "x-abc",
            "shop",
            Some(&page("shop", "0", Some(2))),
            wall(10, 0),
        );
        assert!(!a.may_reply("x-abc", t), "page room id not usable");
    }

    #[test]
    fn too_long_keys_fall_back_to_the_session() {
        let mut a = OnAir::default();
        let sid = format!("x-{}", "a".repeat(70));
        a.frame(&sid, &rooms(&[R1]), false, Instant::now(), wall(10, 0));
        assert_eq!(a.live(&sid).key, sid);
    }
}
