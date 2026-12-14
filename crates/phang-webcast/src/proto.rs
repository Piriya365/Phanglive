//! Wire structs for the subset of the TikTok webcast schema that keeper.js uses.
//!
//! Hand-written `prost` derives that mirror `proto/webcast.proto` field for field (that file has
//! the source, version and MIT license of the field numbers). No protoc or build script is
//! needed. Text fields are `Vec<u8>` so that invalid UTF-8 becomes U+FFFD (see [`lossy`]) the way
//! the JavaScript decoder does it, instead of failing the message.
//!
//! The structs can also encode, which the tests use to build frames.

use std::borrow::Cow;

/// The page's chat WebSocket frame (`WebcastPushFrame`).
#[derive(Clone, PartialEq, prost::Message)]
pub struct WebcastPushFrame {
    /// `"pb"` when `payload` is protobuf.
    #[prost(bytes = "vec", tag = "6")]
    pub payload_encoding: Vec<u8>,
    /// A [`ProtoMessageFetchResult`], gzip-compressed when it starts `1f 8b 08`.
    #[prost(bytes = "vec", tag = "8")]
    pub payload: Vec<u8>,
}

/// WebSocket payload, and the body of `/webcast/im/fetch/`.
#[derive(Clone, PartialEq, prost::Message)]
pub struct ProtoMessageFetchResult {
    #[prost(message, repeated, tag = "1")]
    pub messages: Vec<BaseProtoMessage>,
}

/// One message inside a [`ProtoMessageFetchResult`].
#[derive(Clone, PartialEq, prost::Message)]
pub struct BaseProtoMessage {
    /// Message type name, e.g. `WebcastChatMessage`.
    #[prost(bytes = "vec", tag = "1")]
    pub r#type: Vec<u8>,
    /// The encoded message named by `type`.
    #[prost(bytes = "vec", tag = "2")]
    pub payload: Vec<u8>,
}

/// `CommonMessageData` in the package.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Common {
    #[prost(int64, tag = "2")]
    pub msg_id: i64,
    #[prost(int64, tag = "3")]
    pub room_id: i64,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct User {
    #[prost(bytes = "vec", tag = "3")]
    pub nickname: Vec<u8>,
    #[prost(bytes = "vec", tag = "38")]
    pub unique_id: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct WebcastChatMessage {
    #[prost(message, optional, tag = "1")]
    pub common: Option<Common>,
    #[prost(message, optional, tag = "2")]
    pub user: Option<User>,
    #[prost(bytes = "vec", tag = "3")]
    pub comment: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct WebcastRoomUserSeqMessage {
    #[prost(message, optional, tag = "1")]
    pub common: Option<Common>,
    #[prost(int32, tag = "3")]
    pub viewer_count: i32,
    #[prost(int32, tag = "7")]
    pub total_user: i32,
}

/// `WebcastControlMessage`: `action` (`ControlAction`) 3 = stream ended, 4 = stream suspended
/// (1 paused, 2 unpaused). Same package version as the rest (see `proto/webcast.proto`).
#[derive(Clone, PartialEq, prost::Message)]
pub struct WebcastControlMessage {
    #[prost(message, optional, tag = "1")]
    pub common: Option<Common>,
    #[prost(int32, tag = "2")]
    pub action: i32,
}

/// Field 1 (`common`) of any message type in [`crate::ROOM_ID_TYPES`].
#[derive(Clone, PartialEq, prost::Message)]
pub struct CommonOnly {
    #[prost(message, optional, tag = "1")]
    pub common: Option<Common>,
}

/// UTF-8 with invalid sequences replaced by U+FFFD, like a non-fatal `TextDecoder`.
pub fn lossy(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}
