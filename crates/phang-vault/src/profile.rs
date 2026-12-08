//! Deciding what a TikTok answer says about the cookie (port of `backend/cookie.go` lines
//! 320–444 and 474–491: `dig`, `firstOf`, `str`, `extractProfile`, `codeIsZero`,
//! `looksLikeAuthFailure`, `judgeProfile`, `profileFromAccountInfo`).

use std::fmt;

use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::gocompat;
use crate::http::ApiResult;

/// Words that mark a JSON answer as "not logged in" (Go `authFailureMarkers`).
const AUTH_FAILURE_MARKERS: [&str; 8] = [
    "login",
    "log in",
    "logged in",
    "session",
    "expired",
    "not authorized",
    "unauthorized",
    "token",
];

/// Go `profileInfo`, JSON field names and order kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProfileInfo {
    pub uid: String,
    pub handle: String,
    pub nickname: String,
    pub avatar: String,
    #[serde(rename = "secUid")]
    pub sec_uid: String,
}

/// The verdict strings Go stores in `accounts.cookie_status` and returns as `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Ok,
    Expired,
    Unknown,
}

impl Verdict {
    /// `"ok"`, `"expired"` or `"unknown"`, as in Go.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Expired => "expired",
            Verdict::Unknown => "unknown",
        }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Parses a body the way Go's `json.Unmarshal` sees it: invalid UTF-8 bytes inside strings become
/// U+FFFD (one per byte) instead of failing.
fn parse_json(body: &[u8]) -> Option<Value> {
    match std::str::from_utf8(body) {
        Ok(s) => serde_json::from_str(s).ok(),
        Err(_) => serde_json::from_str(&gocompat::lossy_per_byte(body)).ok(),
    }
}

/// Go `%.0f` of a JSON number (Go decodes every number as float64).
fn number_text(n: &serde_json::Number) -> String {
    n.as_f64().map(|f| format!("{f:.0}")).unwrap_or_default()
}

/// Go `dig`: follows object keys and returns the string (or number as `%.0f`) found there.
fn dig(v: &Value, path: &[&str]) -> String {
    let mut v = v;
    for k in path {
        match v {
            Value::Object(m) => match m.get(*k) {
                Some(x) => v = x,
                None => return String::new(),
            },
            _ => return String::new(),
        }
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => number_text(n),
        _ => String::new(),
    }
}

/// Go `firstOf`.
fn first_of(doc: &Value, paths: &[&[&str]]) -> String {
    for p in paths {
        let v = dig(doc, p);
        if !v.is_empty() {
            return v;
        }
    }
    String::new()
}

/// Go `extractProfile`: each field at `user.X`, `data.user.X`, then the snake_case spelling.
pub fn extract_profile(doc: &Value) -> ProfileInfo {
    let mut p = ProfileInfo {
        handle: first_of(
            doc,
            &[
                &["user", "uniqueId"],
                &["data", "user", "uniqueId"],
                &["user", "unique_id"],
                &["data", "user", "unique_id"],
            ],
        ),
        nickname: first_of(
            doc,
            &[
                &["user", "nickName"],
                &["data", "user", "nickName"],
                &["user", "nickname"],
                &["data", "user", "nickname"],
            ],
        ),
        sec_uid: first_of(
            doc,
            &[
                &["user", "secUid"],
                &["data", "user", "secUid"],
                &["user", "sec_uid"],
                &["data", "user", "sec_uid"],
            ],
        ),
        uid: first_of(
            doc,
            &[
                &["user", "uid"],
                &["data", "user", "uid"],
                &["user", "user_id"],
                &["data", "user", "user_id"],
            ],
        ),
        avatar: String::new(),
    };
    for path in [
        &["user", "avatarUri"][..],
        &["data", "user", "avatarUri"][..],
    ] {
        let mut v = Some(doc);
        for k in path {
            v = match v {
                Some(Value::Object(m)) => m.get(*k),
                _ => None,
            };
        }
        if let Some(Value::Array(arr)) = v
            && let Some(first) = arr.first()
        {
            // Go: `p.Avatar, _ = arr[0].(string)` then break, even when it is not a string.
            p.avatar = first.as_str().unwrap_or("").to_owned();
            break;
        }
    }
    p
}

/// Go `codeIsZero`: the first of statusCode / status_code / status that is present decides.
fn code_is_zero(m: &Map<String, Value>) -> bool {
    for k in ["statusCode", "status_code", "status"] {
        let Some(v) = m.get(k) else { continue };
        return match v {
            Value::Number(n) => n.as_f64() == Some(0.0),
            Value::String(s) => s == "0",
            _ => false,
        };
    }
    false
}

/// Go `looksLikeAuthFailure`.
fn looks_like_auth_failure(m: &Map<String, Value>) -> bool {
    let parts: Vec<&str> = ["message", "prompts", "status_msg"]
        .iter()
        .filter_map(|k| m.get(*k).and_then(Value::as_str))
        .collect();
    let text = gocompat::to_lower(&parts.join(" "));
    if text.is_empty() {
        return false;
    }
    AUTH_FAILURE_MARKERS.iter().any(|w| text.contains(w))
}

/// Go `judgeProfile`: 401/403 → expired · redirected onto a login page → expired · 200 with code
/// 0 and a uniqueId → ok · otherwise an auth-failure message → expired · anything else → unknown.
pub fn judge_profile(res: &ApiResult, body: &[u8]) -> (Option<ProfileInfo>, Verdict) {
    if res.status == 401 || res.status == 403 || res.logged_out {
        return (None, Verdict::Expired);
    }
    if res.status != 200 {
        return (None, Verdict::Unknown);
    }
    // Go unmarshals into map[string]any: `null` gives a nil map (no error), anything that is not
    // an object is an error. Both end as "unknown" below.
    let Some(doc) = parse_json(body) else {
        return (None, Verdict::Unknown);
    };
    let Some(m) = doc.as_object() else {
        return (None, Verdict::Unknown);
    };
    if code_is_zero(m) {
        let p = extract_profile(&doc);
        if !p.handle.is_empty() {
            return (Some(p), Verdict::Ok);
        }
    }
    if looks_like_auth_failure(m) {
        return (None, Verdict::Expired);
    }
    (None, Verdict::Unknown)
}

/// What Go's `json.Unmarshal` into `struct{ Message string; Data map[string]any }` produces:
/// keys are matched case-insensitively (Unicode simple folding), later keys overwrite earlier
/// ones, a repeated `data` object is merged into the first, `null` leaves `message` alone and
/// resets `data`, and a wrong type makes the whole call fail (after decoding the rest).
struct AccountInfoDoc {
    message: String,
    data: Option<Map<String, Value>>,
    type_error: bool,
}

impl<'de> Deserialize<'de> for AccountInfoDoc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = AccountInfoDoc;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object or null")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(AccountInfoDoc {
                    message: String::new(),
                    data: None,
                    type_error: false,
                })
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
                let mut doc = AccountInfoDoc {
                    message: String::new(),
                    data: None,
                    type_error: false,
                };
                while let Some(k) = a.next_key::<String>()? {
                    if gocompat::equal_fold_ascii(&k, "message") {
                        match a.next_value::<Value>()? {
                            Value::String(s) => doc.message = s,
                            Value::Null => {}
                            _ => doc.type_error = true,
                        }
                    } else if gocompat::equal_fold_ascii(&k, "data") {
                        match a.next_value::<Value>()? {
                            Value::Object(m) => doc.data.get_or_insert_with(Map::new).extend(m),
                            Value::Null => doc.data = None,
                            _ => doc.type_error = true,
                        }
                    } else {
                        a.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(doc)
            }
        }
        d.deserialize_any(V)
    }
}

/// Go `profileFromAccountInfo`: reads
/// `{"message":"success","data":{"user_id_str","username","screen_name"}}`.
pub fn profile_from_account_info(body: &[u8]) -> Option<ProfileInfo> {
    let text = match std::str::from_utf8(body) {
        Ok(s) => std::borrow::Cow::Borrowed(s),
        Err(_) => std::borrow::Cow::Owned(gocompat::lossy_per_byte(body)),
    };
    // Any type other than object/null at the top level is a Go type error.
    let doc: AccountInfoDoc = serde_json::from_str(&text).ok()?;
    if doc.type_error || doc.message != "success" {
        return None;
    }
    let data = Value::Object(doc.data?);
    let mut p = ProfileInfo {
        uid: dig(&data, &["user_id_str"]),
        handle: dig(&data, &["username"]),
        nickname: dig(&data, &["screen_name"]),
        ..ProfileInfo::default()
    };
    if p.uid.is_empty() {
        p.uid = dig(&data, &["user_id"]);
    }
    if p.uid.is_empty() && p.handle.is_empty() {
        return None;
    }
    Some(p)
}
