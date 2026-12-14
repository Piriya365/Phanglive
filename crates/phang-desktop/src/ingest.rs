//! The one command TikTok pages may call: hand over a chat frame from a hub window.
//!
//! TikTok's own scripts can reach `window.__TAURI_INTERNALS__.invoke` too, so this command can do
//! nothing but feed frames to the decoder: it accepts only hub windows, at most
//! [`MAX_FRAME_BYTES`] per frame and [`MAX_FRAMES_PER_SEC`] / [`MAX_BYTES_PER_SEC`] per window.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use phang_webcast::{ChatPost, FrameKind};
use serde_json::Value;
use tauri::ipc::InvokeBody;

/// keeper.js `MAX_FRAME` / preload-webcast.js `MAX`.
pub const MAX_FRAME_BYTES: usize = phang_webcast::MAX_FRAME_BYTES;
/// A live chat sends a few frames a second (WebSocket pushes + an im/fetch poll).
pub const MAX_FRAMES_PER_SEC: u32 = 40;
pub const MAX_BYTES_PER_SEC: usize = 16 * 1024 * 1024;

/// Header the page script puts the frame kind in.
pub const KIND_HEADER: &str = "phang-kind";

/// Per-window budget over one-second windows.
#[derive(Default)]
pub struct FrameGate {
    windows: HashMap<String, (Instant, u32, usize)>,
}

impl FrameGate {
    /// Count a frame of `len` bytes from `label` at `now`; false if it must be dropped.
    pub fn admit(&mut self, label: &str, len: usize, now: Instant) -> bool {
        if len == 0 || len > MAX_FRAME_BYTES {
            return false;
        }
        let w = self.windows.entry(label.to_string()).or_insert((now, 0, 0));
        if now.duration_since(w.0) >= Duration::from_secs(1) {
            *w = (now, 0, 0);
        }
        if w.1 >= MAX_FRAMES_PER_SEC || w.2 + len > MAX_BYTES_PER_SEC {
            return false;
        }
        w.1 += 1;
        w.2 += len;
        true
    }

    /// Forget a window (closed hub).
    pub fn forget(&mut self, label: &str) {
        self.windows.remove(label);
    }
}

/// `ws` → WebSocket push frame, `fetch` → im/fetch body (the two IPC channels of keeper.js).
pub fn frame_kind(header: Option<&str>) -> Option<FrameKind> {
    match header?.trim() {
        "ws" => Some(FrameKind::Ws),
        "fetch" => Some(FrameKind::ImFetch),
        _ => None,
    }
}

/// The frame bytes: a raw IPC body, or (when the page fell back to the JSON channel) an array of
/// byte values. Anything else, or more than [`MAX_FRAME_BYTES`], is refused.
pub fn frame_bytes(body: &InvokeBody) -> Option<Vec<u8>> {
    match body {
        InvokeBody::Raw(b) => (b.len() <= MAX_FRAME_BYTES).then(|| b.clone()),
        InvokeBody::Json(Value::Array(items)) => {
            if items.len() > MAX_FRAME_BYTES {
                return None;
            }
            items
                .iter()
                .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect()
        }
        InvokeBody::Json(Value::Object(map)) => {
            // Uint8Array serialised as {"0":..,"1":..} by some JSON paths.
            if map.len() > MAX_FRAME_BYTES {
                return None;
            }
            let mut out = vec![0u8; map.len()];
            for (k, v) in map {
                let i: usize = k.parse().ok()?;
                *out.get_mut(i)? = v.as_u64().and_then(|n| u8::try_from(n).ok())?;
            }
            Some(out)
        }
        InvokeBody::Json(_) => None,
    }
}

/// keeper.js `onFrame` for a hub page: decode, and when there is anything, the body for
/// `POST /api/keeper/chat` (`via: "hub"`). Undecodable frames are dropped silently, like keeper.js.
pub fn chat_body(session_id: &str, bytes: &[u8], kind: FrameKind) -> Option<Value> {
    chat_frame(session_id, bytes, kind).map(|f| f.body)
}

/// A decoded frame: the keeper body, plus what `onair.rs` needs.
#[derive(Debug, PartialEq)]
pub struct Frame {
    pub body: Value,
    /// Room ids of its messages.
    pub rooms: Vec<String>,
    /// TikTok said the stream ended.
    pub ended: bool,
}

/// [`chat_body`] with the frame's room ids and live-ended flag.
pub fn chat_frame(session_id: &str, bytes: &[u8], kind: FrameKind) -> Option<Frame> {
    let decoded = phang_webcast::decode(bytes, kind).ok()?;
    if decoded.is_empty() {
        return None;
    }
    let rooms = decoded.rooms.clone();
    let ended = decoded.ended;
    let body = serde_json::to_value(ChatPost::new(session_id, true, decoded)).ok()?;
    Some(Frame { body, rooms, ended })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gate_limits_size_count_and_bytes() {
        let mut g = FrameGate::default();
        let t0 = Instant::now();
        assert!(!g.admit("hub-a", 0, t0));
        assert!(!g.admit("hub-a", MAX_FRAME_BYTES + 1, t0));
        assert!(g.admit("hub-a", MAX_FRAME_BYTES, t0));
        assert!(g.admit("hub-a", MAX_FRAME_BYTES, t0));
        // 16 MiB used up this second.
        assert!(!g.admit("hub-a", 1, t0));
        // Another window has its own budget.
        assert!(g.admit("hub-b", 10, t0));
        // Next second: fresh budget.
        let t1 = t0 + Duration::from_millis(1000);
        assert!(g.admit("hub-a", 10, t1));
        let mut n = 1;
        while g.admit("hub-a", 10, t1) {
            n += 1;
        }
        assert_eq!(n, MAX_FRAMES_PER_SEC);
        g.forget("hub-a");
        assert!(g.admit("hub-a", 10, t1));
    }

    #[test]
    fn kinds() {
        assert_eq!(frame_kind(Some("ws")), Some(FrameKind::Ws));
        assert_eq!(frame_kind(Some("fetch")), Some(FrameKind::ImFetch));
        assert_eq!(frame_kind(Some("x")), None);
        assert_eq!(frame_kind(None), None);
    }

    #[test]
    fn bytes_from_bodies() {
        assert_eq!(
            frame_bytes(&InvokeBody::Raw(vec![1, 2, 3])),
            Some(vec![1, 2, 3])
        );
        assert_eq!(
            frame_bytes(&InvokeBody::Json(json!([1, 255, 0]))),
            Some(vec![1, 255, 0])
        );
        assert_eq!(frame_bytes(&InvokeBody::Json(json!([1, 256]))), None);
        assert_eq!(
            frame_bytes(&InvokeBody::Json(json!({"0": 7, "1": 8}))),
            Some(vec![7, 8])
        );
        assert_eq!(
            frame_bytes(&InvokeBody::Json(json!({"0": 7, "5": 8}))),
            None
        );
        assert_eq!(frame_bytes(&InvokeBody::Json(json!("AAAA"))), None);
        assert_eq!(
            frame_bytes(&InvokeBody::Raw(vec![0; MAX_FRAME_BYTES + 1])),
            None
        );
    }

    fn chat_frame(comment: &str) -> Vec<u8> {
        use phang_webcast::proto::*;
        use prost::Message as _;
        let result = ProtoMessageFetchResult {
            messages: vec![BaseProtoMessage {
                r#type: b"WebcastChatMessage".to_vec(),
                payload: WebcastChatMessage {
                    common: Some(Common {
                        msg_id: 77,
                        room_id: 1,
                    }),
                    user: Some(User {
                        nickname: "ทดสอบ".as_bytes().to_vec(),
                        unique_id: b"t".to_vec(),
                    }),
                    comment: comment.as_bytes().to_vec(),
                }
                .encode_to_vec(),
            }],
        };
        WebcastPushFrame {
            payload_encoding: b"pb".to_vec(),
            payload: result.encode_to_vec(),
        }
        .encode_to_vec()
    }

    #[test]
    fn chat_frame_becomes_keeper_chat_body() {
        let body = chat_body("sess-1", &chat_frame("  ราคาเท่าไหร่ 🔥 "), FrameKind::Ws).unwrap();
        // Same shape keeper.js onFrame posts: {sessionId, via:'hub', messages:[{id,user,text,uniqueId}]}.
        assert_eq!(
            body,
            json!({
                "sessionId": "sess-1",
                "via": "hub",
                "messages": [{"id": "m77", "user": "ทดสอบ", "text": "ราคาเท่าไหร่ 🔥", "uniqueId": "t"}]
            })
        );
    }

    #[test]
    fn garbage_frames_post_nothing() {
        assert_eq!(chat_body("s1", b"", FrameKind::Ws), None);
        assert_eq!(chat_body("s1", b"\xff\xff\xff", FrameKind::ImFetch), None);
    }
}
