//! Random, truncated and corrupted input must give a result or an error, never a panic.

use base64::Engine as _;
use phang_webcast::proto::{
    BaseProtoMessage, Common, ProtoMessageFetchResult, User, WebcastChatMessage, WebcastPushFrame,
};
use phang_webcast::{FrameKind, MAX_FRAME_BYTES, decode};
use proptest::prelude::*;
use prost::Message as _;

const KINDS: [FrameKind; 2] = [FrameKind::Ws, FrameKind::ImFetch];

fn fixtures() -> Vec<Vec<u8>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cases.json");
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            base64::engine::general_purpose::STANDARD
                .decode(c["bytesB64"].as_str().unwrap())
                .unwrap()
        })
        .collect()
}

fn decode_both(bytes: &[u8]) {
    for kind in KINDS {
        let _ = decode(bytes, kind);
    }
}

#[test]
fn every_prefix_of_every_fixture() {
    for bytes in fixtures() {
        for end in 0..=bytes.len() {
            decode_both(&bytes[..end]);
        }
    }
}

#[test]
fn every_byte_flipped_in_every_fixture() {
    for bytes in fixtures() {
        let mut b = bytes.clone();
        for i in 0..b.len() {
            for mask in [0xff, 0x80, 0x01] {
                b[i] ^= mask;
                decode_both(&b);
                b[i] ^= mask;
            }
        }
    }
}

fn chat_frame(comment: &str, pad: usize) -> Vec<u8> {
    let result = ProtoMessageFetchResult {
        messages: vec![
            BaseProtoMessage {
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
            },
            BaseProtoMessage {
                r#type: b"PaddingOfUnknownType".to_vec(),
                payload: vec![0x5a; pad],
            },
        ],
    };
    WebcastPushFrame {
        payload_encoding: b"pb".to_vec(),
        payload: result.encode_to_vec(),
    }
    .encode_to_vec()
}

#[test]
fn frame_of_exactly_the_limit_decodes() {
    let mut pad = MAX_FRAME_BYTES - 200;
    let mut frame = chat_frame("ครบ 8 MiB", pad);
    while frame.len() != MAX_FRAME_BYTES {
        pad = pad + MAX_FRAME_BYTES - frame.len();
        frame = chat_frame("ครบ 8 MiB", pad);
    }
    let d = decode(&frame, FrameKind::Ws).expect("8 MiB frame");
    assert_eq!(d.messages.len(), 1);
    assert_eq!(d.messages[0].text, "ครบ 8 MiB");
    frame.push(0);
    assert!(decode(&frame, FrameKind::Ws).is_err());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn random_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        decode_both(&bytes);
    }

    #[test]
    fn random_bytes_behind_gzip_magic(tail in proptest::collection::vec(any::<u8>(), 0..512)) {
        let mut b = vec![0x1f, 0x8b, 0x08];
        b.extend_from_slice(&tail);
        decode_both(&b);
        let frame = WebcastPushFrame { payload_encoding: b"pb".to_vec(), payload: b }.encode_to_vec();
        decode_both(&frame);
    }

    #[test]
    fn random_payloads_of_known_types(
        payloads in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..256), 0..8),
        type_idx in proptest::collection::vec(0usize..4, 8),
    ) {
        const TYPES: [&str; 4] = ["WebcastChatMessage", "WebcastRoomUserSeqMessage", "WebcastLikeMessage", "X"];
        let result = ProtoMessageFetchResult {
            messages: payloads
                .into_iter()
                .zip(type_idx)
                .map(|(payload, t)| BaseProtoMessage { r#type: TYPES[t].as_bytes().to_vec(), payload })
                .collect(),
        };
        let body = result.encode_to_vec();
        let decoded = decode(&body, FrameKind::ImFetch);
        // A well-formed fetch result always decodes; broken inner messages are skipped.
        prop_assert!(decoded.is_ok() || body.is_empty());
    }

    #[test]
    fn any_comment_round_trips_or_is_blank(comment in "\\PC{0,400}") {
        let d = decode(&chat_frame(&comment, 0), FrameKind::Ws).unwrap();
        prop_assert!(d.messages.len() <= 1);
        for m in d.messages {
            prop_assert!(m.text.encode_utf16().count() <= 300);
            prop_assert!(!m.text.is_empty());
        }
    }
}
