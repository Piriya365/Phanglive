//! Table tests for extractCookieHeader / normalizeCookie / uidFromCookie / inspectCookie /
//! judgeProfile / profileFromAccountInfo. `want` in the fixture is what Go returns; when Go is
//! installed the same rows are run through the Go functions (copied verbatim from cookie.go)
//! and must agree too.

mod common;

use base64::Engine;
use phang_vault::{
    ApiResult, extract_cookie_header, inspect_cookie, judge_profile, normalize_cookie,
    parse_cookie_header, profile_from_account_info, uid_from_cookie,
};
use serde_json::{Value, json};

fn rust_result(c: &Value) -> Value {
    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let body: Vec<u8> = match c.get("bodyB64").and_then(Value::as_str) {
        Some(b) => base64::engine::general_purpose::STANDARD.decode(b).unwrap(),
        None => s("body").into_bytes(),
    };
    match s("fn").as_str() {
        "extract" => json!(extract_cookie_header(&s("in"))),
        "normalize" => json!(normalize_cookie(&parse_cookie_header(
            &extract_cookie_header(&s("in"))
        ))),
        "uid" => json!(uid_from_cookie(&parse_cookie_header(&s("in")))),
        "inspect" => serde_json::to_value(inspect_cookie(&s("in"))).unwrap(),
        "judge" => {
            let res = ApiResult {
                status: c["status"].as_u64().unwrap() as u16,
                final_url: String::new(),
                content_type: String::new(),
                logged_out: c["loggedOut"].as_bool().unwrap(),
                body: String::new(),
                truncated: false,
                elapsed_ms: 0,
            };
            let (p, v) = judge_profile(&res, &body);
            json!({"profile": p, "verdict": v})
        }
        "accountInfo" => serde_json::to_value(profile_from_account_info(&body)).unwrap(),
        other => panic!("unknown fn {other}"),
    }
}

fn load() -> (Vec<u8>, Vec<Value>) {
    let raw = std::fs::read(common::fixture("cookie_cases.json")).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    (raw, doc["cases"].as_array().unwrap().clone())
}

#[test]
fn rust_matches_go_expectations() {
    let (_, cases) = load();
    assert!(cases.len() >= 80);
    let mut failures = Vec::new();
    for row in &cases {
        let got = rust_result(&row["case"]);
        if got != row["want"] {
            failures.push(format!("{}: want {} got {}", row["name"], row["want"], got));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn fixture_expectations_are_what_go_returns() {
    let (raw, cases) = load();
    let Some(out) = common::go_run(&["cookie"], &raw) else {
        return;
    };
    let got: Vec<Value> = serde_json::from_str(&out).unwrap();
    assert_eq!(got.len(), cases.len());
    for (row, g) in cases.iter().zip(got) {
        assert_eq!(
            g, row["want"],
            "Go disagrees with fixture row {}",
            row["name"]
        );
    }
}
