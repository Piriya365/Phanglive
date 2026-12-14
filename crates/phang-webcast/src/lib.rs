//! Decoder for the TikTok live chat frames that the seller's own live page receives.
//!
//! Port of the `tiktok-live-connector` part of `electron/keeper.js` (`onFrame`, `extractChats`,
//! `extractViewers`, `extractRoomId`): raw bytes from the page's chat WebSocket or from a
//! `/webcast/im/fetch/` response go in, and out comes the same simplified data keeper.js posts to
//! the engine at `POST /api/keeper/chat` (chat messages, viewer count, room id). No Node, no
//! protoc: the protobuf structs are hand-written `prost` derives (see [`proto`]).
//!
//! ```
//! use phang_webcast::{decode, ChatPost, FrameKind};
//!
//! # let bytes: Vec<u8> = Vec::new();
//! if let Ok(decoded) = decode(&bytes, FrameKind::Ws) {
//!     if !decoded.is_empty() {
//!         let body = ChatPost::new("session-1", false, decoded);
//!         let _json = serde_json::to_string(&body).unwrap();
//!     }
//! }
//! ```

pub mod proto;
mod text;

use std::io::Read;

use prost::Message as _;
use serde::{Deserialize, Serialize};

use crate::proto::{
    BaseProtoMessage, Common, CommonOnly, ProtoMessageFetchResult, WebcastChatMessage,
    WebcastControlMessage, WebcastPushFrame, WebcastRoomUserSeqMessage, lossy,
};

/// Largest frame the page script forwards (`MAX` in `electron/preload-webcast.js`, `MAX_FRAME` in
/// keeper.js). Bigger input is refused before decoding.
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Cap on gzip output. keeper.js has none; this guards against decompression bombs. A real chat
/// batch is a few KiB to a few hundred KiB.
pub const MAX_INFLATED_BYTES: usize = 64 * 1024 * 1024;

/// Most UTF-16 code units of a user name keeper.js keeps (`.slice(0, 40)`).
pub const USER_MAX_UNITS: usize = 40;
/// Most UTF-16 code units of a comment keeper.js keeps (`.slice(0, 300)`).
pub const TEXT_MAX_UNITS: usize = 300;

/// Message types whose `common.roomId` keeper.js uses for the room id: every type in the
/// tiktok-live-connector 2.1.1-beta1 schema (MIT) that has `common` (CommonMessageData) as field
/// 1, minus `WebcastChatMessage`. keeper.js decodes a message only when the package knows its type,
/// and `simplifyObject` removes `common` from chat messages before `extractRoomId` runs, so a chat
/// message never supplies the room id.
pub const ROOM_ID_TYPES: &[&str] = &[
    "WebcastRoomUserSeqMessage",
    "WebcastEmoteChatMessage",
    "WebcastMemberMessage",
    "WebcastGiftMessage",
    "WebcastLinkMicBattle",
    "WebcastLinkMicArmies",
    "WebcastSocialMessage",
    "WebcastLikeMessage",
    "WebcastQuestionNewMessage",
    "WebcastLiveIntroMessage",
    "WebcastHourlyRankMessage",
    "WebcastEnvelopeMessage",
    "WebcastBarrageMessage",
    "WebcastRoomMessage",
    "WebcastCaptionMessage",
    "WebcastControlMessage",
    "WebcastGoalUpdateMessage",
    "WebcastImDeleteMessage",
    "WebcastInRoomBannerMessage",
    "WebcastRankUpdateMessage",
    "WebcastPollMessage",
    "WebcastRankTextMessage",
    "WebcastLinkMicBattlePunishFinish",
    "WebcastLinkmicBattleTaskMessage",
    "WebcastLinkMicFanTicketMethod",
    "WebcastLinkMicMethod",
    "WebcastUnauthorizedMemberMessage",
    "WebcastMsgDetectMessage",
    "WebcastOecLiveShoppingMessage",
    "WebcastRoomPinMessage",
    "WebcastLinkMessage",
    "WebcastLinkLayerMessage",
    "RoomVerifyMessage",
];

const CHAT_TYPE: &[u8] = b"WebcastChatMessage";
const CONTROL_TYPE: &[u8] = b"WebcastControlMessage";
const VIEWERS_TYPE: &[u8] = b"WebcastRoomUserSeqMessage";

/// Where the bytes came from (the IPC channel in keeper.js).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameKind {
    /// A binary message of the page's chat WebSocket (`phang:ws-frame`): a `WebcastPushFrame`.
    #[serde(rename = "ws")]
    Ws,
    /// The body of a `/webcast/im/fetch/` response (`phang:im-fetch`): a
    /// `ProtoMessageFetchResult`, possibly gzipped.
    #[serde(rename = "fetch")]
    ImFetch,
}

/// What one frame yields: the part of keeper.js's `/api/keeper/chat` body that comes from the
/// frame. JSON: `{"roomId"?: string, "messages": [...], "viewers"?: {...}}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decoded {
    /// First non-zero `common.roomId` (decimal int64) among the non-chat messages in
    /// [`ROOM_ID_TYPES`], in frame order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<String>,
    /// Chat messages with a non-blank comment, in frame order.
    pub messages: Vec<ChatMessage>,
    /// From the last `WebcastRoomUserSeqMessage` in the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewers: Option<Viewers>,
    /// Every distinct non-zero `common.roomId` in the frame, chat messages included, in frame
    /// order. Not part of the keeper body: the app uses it to drop another room's frames.
    #[serde(skip)]
    pub rooms: Vec<String>,
    /// A `WebcastControlMessage` with action 3 (stream ended) or 4 (suspended). Not part of the
    /// keeper body.
    #[serde(skip)]
    pub ended: bool,
}

impl Decoded {
    /// True when there is nothing to send. keeper.js posts only when this is false
    /// (`chats.length || viewers || roomId`).
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.viewers.is_none() && self.room_id.is_none()
    }
}

/// One viewer comment. JSON: `{"id","user","text","uniqueId"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    /// `"m"` + `common.msgId` (`"m0"` when `common` is present without an id); when the message
    /// has no `common`: `"m" + user + "|" + text` with the full trimmed text.
    pub id: String,
    /// Nickname, else unique id, else `"?"`; first 40 UTF-16 code units.
    pub user: String,
    /// Comment trimmed like JavaScript `String.prototype.trim`; first 300 UTF-16 code units.
    pub text: String,
    /// The user's unique id (handle), or `""`.
    pub unique_id: String,
}

/// JSON: `{"viewerCount","totalUser"}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewers {
    pub viewer_count: i64,
    pub total_user: i64,
}

/// The whole body keeper.js posts to `POST /api/keeper/chat`:
/// `{"sessionId", "via"?: "hub", "roomId"?, "messages", "viewers"?}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPost {
    pub session_id: String,
    /// `"hub"` when the shared reply account's page read the frame, else absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(flatten)]
    pub decoded: Decoded,
}

impl ChatPost {
    pub fn new(session_id: impl Into<String>, via_hub: bool, decoded: Decoded) -> Self {
        Self {
            session_id: session_id.into(),
            via: via_hub.then(|| "hub".to_owned()),
            decoded,
        }
    }
}

/// Why a frame could not be decoded. keeper.js drops such frames silently.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("empty frame")]
    Empty,
    #[error("frame is {len} bytes, over the {MAX_FRAME_BYTES}-byte limit")]
    TooLarge { len: usize },
    #[error("gzip: {0}")]
    Gzip(#[from] std::io::Error),
    #[error("gzip output over the {MAX_INFLATED_BYTES}-byte limit")]
    InflatedTooLarge,
    #[error("protobuf: {0}")]
    Protobuf(#[from] prost::DecodeError),
}

/// Decodes one frame the way keeper.js `onFrame` does.
///
/// - [`FrameKind::Ws`]: `WebcastPushFrame`; when `payload_encoding` is `"pb"` the payload (gunzipped
///   if it starts `1f 8b 08`) is a `ProtoMessageFetchResult`, otherwise the frame yields nothing.
/// - [`FrameKind::ImFetch`]: `ProtoMessageFetchResult`, gunzipped first if it starts `1f 8b` (a
///   failed gunzip falls back to the raw bytes, as in keeper.js).
///
/// Messages of other types, and messages whose own payload does not decode, are skipped. Errors
/// are returned for empty or oversized input, bad gzip (WebSocket) and an undecodable frame or
/// fetch result. Never panics.
pub fn decode(bytes: &[u8], kind: FrameKind) -> Result<Decoded, DecodeError> {
    if bytes.is_empty() {
        return Err(DecodeError::Empty);
    }
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(DecodeError::TooLarge { len: bytes.len() });
    }
    let result = match kind {
        FrameKind::Ws => {
            let frame = WebcastPushFrame::decode(bytes)?;
            if frame.payload_encoding != b"pb" {
                return Ok(Decoded::default());
            }
            let payload = frame.payload;
            if payload.len() > 2 && payload.starts_with(&[0x1f, 0x8b, 0x08]) {
                ProtoMessageFetchResult::decode(gunzip(&payload)?.as_slice())?
            } else {
                ProtoMessageFetchResult::decode(payload.as_slice())?
            }
        }
        FrameKind::ImFetch => {
            let inflated = if bytes.starts_with(&[0x1f, 0x8b]) {
                gunzip(bytes).ok()
            } else {
                None
            };
            ProtoMessageFetchResult::decode(inflated.as_deref().unwrap_or(bytes))?
        }
    };
    Ok(extract(&result.messages))
}

/// Gunzip with Node zlib's member rules: after a member, more input that starts with a non-zero
/// byte must be another gzip member (else an error); zero bytes after a member are padding.
fn gunzip(mut input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    loop {
        let mut member = flate2::bufread::GzDecoder::new(input);
        let room = (MAX_INFLATED_BYTES - out.len()) as u64 + 1;
        (&mut member).take(room).read_to_end(&mut out)?;
        if out.len() > MAX_INFLATED_BYTES {
            return Err(DecodeError::InflatedTooLarge);
        }
        input = member.into_inner();
        match input.first() {
            None | Some(0) => return Ok(out),
            Some(_) => {}
        }
    }
}

fn extract(messages: &[BaseProtoMessage]) -> Decoded {
    let mut out = Decoded::default();
    for m in messages {
        let payload = m.payload.as_slice();
        let common = if m.r#type == CHAT_TYPE {
            if let Ok(chat) = WebcastChatMessage::decode(payload) {
                if let Some(Common { room_id, .. }) = chat.common
                    && room_id != 0
                {
                    note_room(&mut out.rooms, room_id);
                }
                if let Some(c) = simplify_chat(&chat) {
                    out.messages.push(c);
                }
            }
            None
        } else if m.r#type == CONTROL_TYPE {
            match WebcastControlMessage::decode(payload) {
                Ok(c) => {
                    if matches!(c.action, 3 | 4) {
                        out.ended = true;
                    }
                    c.common
                }
                Err(_) => None,
            }
        } else if m.r#type == VIEWERS_TYPE {
            match WebcastRoomUserSeqMessage::decode(payload) {
                Ok(seq) => {
                    out.viewers = Some(Viewers {
                        viewer_count: i64::from(seq.viewer_count),
                        total_user: i64::from(seq.total_user),
                    });
                    seq.common
                }
                Err(_) => None,
            }
        } else if is_room_id_type(&m.r#type) {
            CommonOnly::decode(payload).ok().and_then(|c| c.common)
        } else {
            None
        };
        if let Some(Common { room_id, .. }) = common
            && room_id != 0
        {
            note_room(&mut out.rooms, room_id);
            if out.room_id.is_none() {
                out.room_id = Some(room_id.to_string());
            }
        }
    }
    out
}

fn note_room(rooms: &mut Vec<String>, room_id: i64) {
    let r = room_id.to_string();
    if !rooms.contains(&r) {
        rooms.push(r);
    }
}

fn is_room_id_type(name: &[u8]) -> bool {
    ROOM_ID_TYPES.iter().any(|t| t.as_bytes() == name)
}

/// keeper.js `extractChats` for one message, after tiktok-live-connector's `simplifyObject`.
fn simplify_chat(chat: &WebcastChatMessage) -> Option<ChatMessage> {
    let comment = lossy(&chat.comment);
    let text = text::js_trim(&comment);
    if text.is_empty() {
        return None;
    }
    // simplifyObject maps an empty nickname / uniqueId to undefined.
    let non_empty = |b: &[u8]| (!b.is_empty()).then(|| lossy(b).into_owned());
    let (nickname, unique_id) = match &chat.user {
        Some(u) => (non_empty(&u.nickname), non_empty(&u.unique_id)),
        None => (None, None),
    };
    let full_user = nickname.as_deref().or(unique_id.as_deref()).unwrap_or("?");
    let user = text::js_slice_units(full_user, USER_MAX_UNITS);
    let id = match &chat.common {
        Some(c) => format!("m{}", c.msg_id),
        None => format!("m{user}|{text}"),
    };
    Some(ChatMessage {
        id,
        text: text::js_slice_units(text, TEXT_MAX_UNITS),
        user,
        unique_id: unique_id.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc<M: prost::Message>(m: &M) -> Vec<u8> {
        m.encode_to_vec()
    }

    fn chat_msg(comment: &[u8]) -> BaseProtoMessage {
        BaseProtoMessage {
            r#type: CHAT_TYPE.to_vec(),
            payload: enc(&WebcastChatMessage {
                common: Some(Common {
                    msg_id: 5,
                    room_id: 0,
                }),
                user: None,
                comment: comment.to_vec(),
            }),
        }
    }

    fn chat_in(room: i64, msg_id: i64) -> BaseProtoMessage {
        BaseProtoMessage {
            r#type: CHAT_TYPE.to_vec(),
            payload: enc(&WebcastChatMessage {
                common: Some(Common {
                    msg_id,
                    room_id: room,
                }),
                user: None,
                comment: b"hi".to_vec(),
            }),
        }
    }

    fn control(room: i64, action: i32) -> BaseProtoMessage {
        BaseProtoMessage {
            r#type: CONTROL_TYPE.to_vec(),
            payload: enc(&WebcastControlMessage {
                common: Some(Common {
                    msg_id: 9,
                    room_id: room,
                }),
                action,
            }),
        }
    }

    #[test]
    fn rooms_of_every_message_and_live_end() {
        let d = extract(&[
            chat_in(11, 1),
            chat_in(22, 2),
            chat_in(11, 3),
            chat_in(0, 4),
        ]);
        assert_eq!(d.rooms, ["11", "22"]);
        assert_eq!(
            d.room_id, None,
            "keeper's roomId still comes from non-chat messages only"
        );
        assert!(!d.ended);
        for (action, ended) in [(1, false), (2, false), (3, true), (4, true)] {
            let d = extract(&[control(33, action)]);
            assert_eq!(d.ended, ended, "action {action}");
            assert_eq!(d.room_id.as_deref(), Some("33"));
            assert_eq!(d.rooms, ["33"]);
        }
        // Neither goes into the keeper body.
        let v = serde_json::to_value(extract(&[control(33, 3)])).unwrap();
        assert_eq!(v, serde_json::json!({"roomId": "33", "messages": []}));
    }

    #[test]
    fn invalid_utf8_becomes_replacement_char() {
        let d = extract(&[chat_msg(b"ok \xff\xfe end")]);
        assert_eq!(d.messages[0].text, "ok \u{FFFD}\u{FFFD} end");
        assert_eq!(d.messages[0].user, "?");
        assert_eq!(d.messages[0].id, "m5");
    }

    #[test]
    fn empty_and_oversized_input_are_refused() {
        assert!(matches!(
            decode(&[], FrameKind::Ws),
            Err(DecodeError::Empty)
        ));
        let big = vec![0u8; MAX_FRAME_BYTES + 1];
        assert!(matches!(
            decode(&big, FrameKind::ImFetch),
            Err(DecodeError::TooLarge { .. })
        ));
        // Exactly at the limit is decoded (and here fails as protobuf, not on size).
        let at = vec![0u8; MAX_FRAME_BYTES];
        assert!(matches!(
            decode(&at, FrameKind::ImFetch),
            Err(DecodeError::Protobuf(_))
        ));
    }

    #[test]
    fn gzip_bomb_is_capped() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![0u8; 1024 * 1024];
        for _ in 0..(MAX_INFLATED_BYTES / zeros.len() + 1) {
            gz.write_all(&zeros).unwrap();
        }
        let gz = gz.finish().unwrap();
        assert!(gz.len() < MAX_FRAME_BYTES);
        let frame = enc(&WebcastPushFrame {
            payload_encoding: b"pb".to_vec(),
            payload: gz,
        });
        assert!(matches!(
            decode(&frame, FrameKind::Ws),
            Err(DecodeError::InflatedTooLarge)
        ));
    }
}
