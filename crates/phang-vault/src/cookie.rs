//! Reading the Cookie header the person pasted (port of `backend/cookie.go` lines 104–218:
//! `unquoteShell`, `extractCookieHeader`, `parseCookieHeader`, `normalizeCookie`,
//! `uidFromCookie`, `inspectCookie`).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::gocompat;

// Go: (?is)(?:-H|--header)\s+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")
// Go's RE2 `\s` is ASCII-only ([\t\n\f\r ]); Rust's `\s` is Unicode, so it is spelled out.
static CURL_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(?:-H|--header)[\t\n\x0C\r ]+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")"#)
        .expect("valid regex")
});
// Go: (?is)(?:-b|--cookie)\s+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")
static CURL_COOKIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(?:-b|--cookie)[\t\n\x0C\r ]+(\$?'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*")"#)
        .expect("valid regex")
});

/// Go `unquoteShell`.
fn unquote_shell(s: &str) -> String {
    let s = s.strip_prefix('$').unwrap_or(s);
    let b = s.as_bytes();
    let inner: String = if b.len() >= 2 && (b[0] == b'\'' || b[0] == b'"') {
        // Go slices bytes: drop the first and the last byte, whatever the last one is.
        String::from_utf8_lossy(&b[1..b.len() - 1]).into_owned()
    } else {
        s.to_owned()
    };
    inner.replace("\\'", "'").replace("\\\"", "\"")
}

/// `"cookie: …"`-style split: `Some(value)` when the text before the first `:` is (after
/// trimming) `cookie` in any case.
fn after_cookie_colon(h: &str) -> Option<&str> {
    let i = h.find(':')?;
    if i > 0 && gocompat::equal_fold_ascii(h[..i].trim(), "cookie") {
        Some(h[i + 1..].trim())
    } else {
        None
    }
}

/// Go `extractCookieHeader`: accepts a raw Cookie header (`a=b; c=d`), a `Cookie: a=b` line, or a
/// "Copy as cURL" command (`-b`/`--cookie` first, then `-H`/`--header 'cookie: …'`, single,
/// double or `$'…'` quoting) and returns the bare header value. A cURL command without a cookie
/// gives `""`.
pub fn extract_cookie_header(input: &str) -> String {
    let inp = input.trim();
    let is_curl = inp
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("curl "));
    if is_curl {
        if let Some(c) = CURL_COOKIE_RE.captures(inp) {
            return unquote_shell(&c[1]).trim().to_owned();
        }
        for c in CURL_HEADER_RE.captures_iter(inp) {
            let h = unquote_shell(&c[1]);
            if let Some(v) = after_cookie_colon(&h) {
                return v.to_owned();
            }
        }
        return String::new();
    }
    after_cookie_colon(inp).unwrap_or(inp).to_owned()
}

/// Go `parseCookieHeader`: `name=value` pairs split on `;`, trimmed; parts without `=` or with an
/// empty name are dropped; a repeated name keeps the last value. Sorted by name (Go sorts later,
/// in `normalizeCookie`).
pub fn parse_cookie_header(h: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for part in h.split(';') {
        let part = part.trim();
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        out.insert(k.to_owned(), v.trim().to_owned());
    }
    out
}

/// Go `normalizeCookie`: `k=v` joined by `"; "` in byte order of the names.
pub fn normalize_cookie(m: &BTreeMap<String, String>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Go `uidFromCookie`: `multi_sids` holds `uid:sessionid` pairs separated by `|` (URL-encoded).
/// The pair whose session id equals the `sessionid` cookie names the logged-in user. Without a
/// `sessionid` the first pair's uid is used; with one that matches no pair the answer is `""`.
pub fn uid_from_cookie(m: &BTreeMap<String, String>) -> String {
    let raw = m.get("multi_sids").map(String::as_str).unwrap_or("");
    if raw.is_empty() {
        return String::new();
    }
    let dec = match gocompat::query_unescape(raw) {
        Some(b) => gocompat::lossy_per_byte(&b),
        None => raw.to_owned(),
    };
    let sid = m.get("sessionid").map(|s| s.trim()).unwrap_or("");
    let mut first: Option<&str> = None;
    for pair in dec.split('|') {
        let Some((uid, s)) = pair.trim().split_once(':') else {
            continue;
        };
        if uid.is_empty() {
            continue;
        }
        if first.is_none() {
            first = Some(uid);
        }
        if !sid.is_empty() && s.trim() == sid {
            return uid.to_owned();
        }
    }
    if sid.is_empty() {
        return first.unwrap_or("").to_owned();
    }
    String::new()
}

/// Go `cookieCheck`, JSON field names and order kept. `missing` is `null` (not `[]`) when nothing
/// is missing, exactly like the Go nil slice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CookieCheck {
    #[serde(rename = "hasSession")]
    pub has_session: bool,
    pub uid: String,
    #[serde(rename = "cookieCount")]
    pub names: usize,
    pub missing: Option<Vec<String>>,
}

/// Go `inspectCookie`: what a stored Cookie header contains.
pub fn inspect_cookie(h: &str) -> CookieCheck {
    let m = parse_cookie_header(h);
    let mut missing = Vec::new();
    for need in ["sessionid", "multi_sids", "tt_csrf_token"] {
        if m.get(need).is_none_or(|v| v.is_empty()) {
            missing.push(need.to_owned());
        }
    }
    CookieCheck {
        has_session: m.get("sessionid").is_some_and(|v| !v.is_empty()),
        uid: uid_from_cookie(&m),
        names: m.len(),
        missing: (!missing.is_empty()).then_some(missing),
    }
}
