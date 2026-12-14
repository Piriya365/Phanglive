//! Golden cross-check against the JavaScript decoder.
//!
//! tests/fixtures/cases.json is written by tests/js/gen-fixtures.js: frames encoded with the
//! installed tiktok-live-connector and decoded by electron/keeper.js's own `onFrame`. This test
//! needs only the file, not Node.

use base64::Engine as _;
use phang_webcast::{ChatPost, Decoded, FrameKind, MAX_FRAME_BYTES, decode};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Doc {
    max_frame: usize,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    name: String,
    kind: FrameKind,
    via_hub: bool,
    bytes_b64: String,
    outcome: String,
    session_id: Option<String>,
    posted_json: Option<String>,
    decoded_json: Option<String>,
}

fn load() -> Doc {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cases.json");
    let text = std::fs::read_to_string(path).expect("read fixtures (run tests/js/gen-fixtures.js)");
    serde_json::from_str(&text).expect("parse fixtures")
}

fn check(case: &Case) -> Result<(), String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&case.bytes_b64)
        .map_err(|e| format!("base64: {e}"))?;
    let got = decode(&bytes, case.kind);
    match (case.outcome.as_str(), got) {
        ("error", Err(_)) => Ok(()),
        ("nothing", Ok(d)) if d.is_empty() => Ok(()),
        ("posted", Ok(d)) => {
            if d.is_empty() {
                return Err("decoded nothing, keeper.js posted".into());
            }
            let want = case
                .decoded_json
                .as_deref()
                .ok_or("fixture lacks decodedJson")?;
            let json = serde_json::to_string(&d).map_err(|e| e.to_string())?;
            if json != want {
                return Err(format!(
                    "decoded JSON differs\n  rust: {json}\n  js:   {want}"
                ));
            }
            let back: Decoded = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            // `rooms` and `ended` are for the app only and never serialized.
            let sent = Decoded {
                rooms: Vec::new(),
                ended: false,
                ..d.clone()
            };
            if back != sent {
                return Err("Decoded does not round-trip through JSON".into());
            }
            let session = case.session_id.clone().ok_or("fixture lacks sessionId")?;
            let post = ChatPost::new(session, case.via_hub, d);
            let post_json = serde_json::to_string(&post).map_err(|e| e.to_string())?;
            let want_post = case
                .posted_json
                .as_deref()
                .ok_or("fixture lacks postedJson")?;
            if post_json != want_post {
                return Err(format!(
                    "posted JSON differs\n  rust: {post_json}\n  js:   {want_post}"
                ));
            }
            Ok(())
        }
        (want, got) => Err(format!("keeper.js outcome {want:?}, rust gave {got:?}")),
    }
}

#[test]
fn matches_keeper_js() {
    let doc = load();
    assert_eq!(
        doc.max_frame, MAX_FRAME_BYTES,
        "keeper.js MAX_FRAME changed"
    );
    assert!(doc.cases.len() >= 20, "too few fixture cases");
    for outcome in ["posted", "nothing", "error"] {
        assert!(
            doc.cases.iter().any(|c| c.outcome == outcome),
            "no {outcome} case"
        );
    }
    let failures: Vec<String> = doc
        .cases
        .iter()
        .filter_map(|c| check(c).err().map(|e| format!("{}: {e}", c.name)))
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        doc.cases.len(),
        failures.join("\n")
    );
}
