//! Route table and Go 1.22 `http.ServeMux` matching.
//!
//! Go's mux is reproduced rather than axum's router because the answers differ at the edges:
//! segments are percent-decoded one by one, a literal segment beats a `{wildcard}` with
//! backtracking, `{wildcard}` never matches a trailing slash, `GET` also serves `HEAD`, a path
//! that is not clean gets a 301 to the cleaned path, and a path that some pattern matches with
//! another method answers 405 with `Allow` — unless the UI catch-all `/` is registered (then
//! every unmatched request reaches it and gets 404).

use crate::gopath::clean_url_path;

/// Every handler (Go function name in the comment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H {
    Health,
    System,
    PutSettings,
    ListAccounts,
    CreateAccount,
    GetAccount,
    UpdateAccount,
    DeleteAccount,
    SetCookie,
    ClearCookie,
    Verify,
    ApiCall,
    ListRules,
    CreateRule,
    UpdateRule,
    DeleteRule,
    TestRules,
    StartLive,
    StopLive,
    LiveAll,
    Sessions,
    SessionSummary,
    Session,
    ListVideos,
    ImportVideos,
    DeleteVideo,
    Thumb,
    VideoFile,
    ListPlaylists,
    CreatePlaylist,
    RenamePlaylist,
    DeletePlaylist,
    AddItems,
    Reorder,
    RemoveItem,
    PutCues,
    GetOptions,
    PutOptions,
    SetOverlay,
    ClearOverlay,
    OverlayImage,
    ListProducts,
    ImportProducts,
    ClearProducts,
    AllProducts,
    ListPlaylistRules,
    CreatePlaylistRule,
    Audit,
    GetTelegram,
    PutTelegram,
    DiscoverTelegram,
    TestTelegram,
    GetAi,
    PutAi,
    TryAi,
    Diagnostics,
    PrepareVideo,
    RoomState,
    RoomComments,
    RoomReply,
    RoomPin,
    KeeperState,
    KeeperChat,
    KeeperOutbox,
    KeeperResult,
    KeeperGmv,
    KeeperRoom,
    GetHub,
    PutHub,
    TestHub,
    AddHubChannel,
    EditHubChannel,
    RemoveHubChannel,
    PromoNow,
    /// `mux.HandleFunc("/", …)` in main.go: the built UI with index.html fallback.
    Web,
}

/// The patterns in Go's registration order (`routes`, `featureRoutes`, `replyHubRoutes`).
pub const ROUTES: &[(&str, &str, H)] = &[
    ("GET", "/api/health", H::Health),
    ("GET", "/api/system", H::System),
    ("PUT", "/api/settings", H::PutSettings),
    ("GET", "/api/accounts", H::ListAccounts),
    ("POST", "/api/accounts", H::CreateAccount),
    ("GET", "/api/accounts/{id}", H::GetAccount),
    ("PUT", "/api/accounts/{id}", H::UpdateAccount),
    ("DELETE", "/api/accounts/{id}", H::DeleteAccount),
    ("POST", "/api/accounts/{id}/cookie", H::SetCookie),
    ("DELETE", "/api/accounts/{id}/cookie", H::ClearCookie),
    ("POST", "/api/accounts/{id}/verify", H::Verify),
    ("POST", "/api/accounts/{id}/api-call", H::ApiCall),
    ("GET", "/api/accounts/{id}/keyword-rules", H::ListRules),
    ("POST", "/api/accounts/{id}/keyword-rules", H::CreateRule),
    ("PUT", "/api/keyword-rules/{rid}", H::UpdateRule),
    ("DELETE", "/api/keyword-rules/{rid}", H::DeleteRule),
    ("POST", "/api/accounts/{id}/keyword-test", H::TestRules),
    ("POST", "/api/accounts/{id}/live", H::StartLive),
    ("DELETE", "/api/accounts/{id}/live", H::StopLive),
    ("GET", "/api/live", H::LiveAll),
    ("GET", "/api/sessions", H::Sessions),
    ("GET", "/api/sessions/summary", H::SessionSummary),
    ("GET", "/api/sessions/{sid}", H::Session),
    ("GET", "/api/videos", H::ListVideos),
    ("POST", "/api/videos/import", H::ImportVideos),
    ("DELETE", "/api/videos/{vid}", H::DeleteVideo),
    ("GET", "/api/videos/{vid}/thumb", H::Thumb),
    ("GET", "/api/videos/{vid}/file", H::VideoFile),
    ("GET", "/api/playlists", H::ListPlaylists),
    ("POST", "/api/playlists", H::CreatePlaylist),
    ("PUT", "/api/playlists/{pid}", H::RenamePlaylist),
    ("DELETE", "/api/playlists/{pid}", H::DeletePlaylist),
    ("POST", "/api/playlists/{pid}/items", H::AddItems),
    ("PUT", "/api/playlists/{pid}/order", H::Reorder),
    ("DELETE", "/api/playlist-items/{iid}", H::RemoveItem),
    ("PUT", "/api/playlist-items/{iid}/pin-cues", H::PutCues),
    ("GET", "/api/accounts/{id}/options", H::GetOptions),
    ("PUT", "/api/accounts/{id}/options", H::PutOptions),
    ("POST", "/api/accounts/{id}/overlay", H::SetOverlay),
    ("DELETE", "/api/accounts/{id}/overlay", H::ClearOverlay),
    ("GET", "/api/accounts/{id}/overlay/image", H::OverlayImage),
    ("GET", "/api/accounts/{id}/products", H::ListProducts),
    (
        "POST",
        "/api/accounts/{id}/products/import",
        H::ImportProducts,
    ),
    ("DELETE", "/api/accounts/{id}/products", H::ClearProducts),
    ("GET", "/api/products", H::AllProducts),
    (
        "GET",
        "/api/playlists/{pid}/keyword-rules",
        H::ListPlaylistRules,
    ),
    (
        "POST",
        "/api/playlists/{pid}/keyword-rules",
        H::CreatePlaylistRule,
    ),
    ("GET", "/api/audit", H::Audit),
    ("GET", "/api/telegram", H::GetTelegram),
    ("PUT", "/api/telegram", H::PutTelegram),
    ("POST", "/api/telegram/discover", H::DiscoverTelegram),
    ("POST", "/api/telegram/test", H::TestTelegram),
    ("GET", "/api/ai", H::GetAi),
    ("PUT", "/api/ai", H::PutAi),
    ("POST", "/api/ai/try", H::TryAi),
    ("GET", "/api/diagnostics.zip", H::Diagnostics),
    ("POST", "/api/videos/{vid}/prepare", H::PrepareVideo),
    ("GET", "/api/live/{sid}/room", H::RoomState),
    ("GET", "/api/live/{sid}/comments", H::RoomComments),
    ("POST", "/api/live/{sid}/reply", H::RoomReply),
    ("POST", "/api/live/{sid}/pin", H::RoomPin),
    ("GET", "/api/keeper/state", H::KeeperState),
    ("POST", "/api/keeper/chat", H::KeeperChat),
    ("GET", "/api/keeper/outbox", H::KeeperOutbox),
    ("POST", "/api/keeper/result", H::KeeperResult),
    ("POST", "/api/keeper/gmv", H::KeeperGmv),
    ("POST", "/api/keeper/room", H::KeeperRoom),
    ("GET", "/api/reply-hub", H::GetHub),
    ("PUT", "/api/reply-hub", H::PutHub),
    ("POST", "/api/reply-hub/test", H::TestHub),
    ("POST", "/api/reply-hub/channels", H::AddHubChannel),
    ("PUT", "/api/reply-hub/channels/{cid}", H::EditHubChannel),
    (
        "DELETE",
        "/api/reply-hub/channels/{cid}",
        H::RemoveHubChannel,
    ),
    ("POST", "/api/reply-hub/promo/now", H::PromoNow),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Lit(String),
    Wild,
}

#[derive(Debug, Clone)]
struct Pattern {
    method: &'static str,
    segs: Vec<Seg>,
    /// The `/` pattern: matches any rest of the path.
    catch_all: bool,
    h: H,
}

/// What the mux decided for a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Run this handler with the wildcard values in pattern order.
    Handler(H, Vec<String>),
    /// 301 to this location (path not clean).
    Redirect(String),
    /// 405 with this `Allow` value.
    MethodNotAllowed(String),
    NotFound,
}

pub struct Mux {
    pats: Vec<Pattern>,
}

impl Mux {
    /// The engine's mux; `with_ui` registers the `/` catch-all (Go does when `-web` is not empty).
    pub fn new(with_ui: bool) -> Mux {
        let mut pats: Vec<Pattern> = ROUTES
            .iter()
            .map(|(m, p, h)| Pattern {
                method: m,
                segs: p
                    .trim_start_matches('/')
                    .split('/')
                    .map(|s| {
                        if s.starts_with('{') {
                            Seg::Wild
                        } else {
                            Seg::Lit(s.to_string())
                        }
                    })
                    .collect(),
                catch_all: false,
                h: *h,
            })
            .collect();
        if with_ui {
            pats.push(Pattern {
                method: "",
                segs: Vec::new(),
                catch_all: true,
                h: H::Web,
            });
        }
        Mux { pats }
    }

    /// Go `ServeMux.findHandler` for a non-CONNECT request. `escaped_path` is
    /// `r.URL.EscapedPath()`, `raw_query` is `r.URL.RawQuery`.
    pub fn find(&self, method: &str, escaped_path: &str, raw_query: &str) -> Outcome {
        let path = clean_url_path(escaped_path);
        let found = self.match_method_and_path(method, &path);
        if path != escaped_path {
            let mut loc = escape_path(&path);
            if !raw_query.is_empty() {
                loc.push('?');
                loc.push_str(raw_query);
            }
            return Outcome::Redirect(loc);
        }
        if let Some((h, params)) = found {
            return Outcome::Handler(h, params);
        }
        let allowed = self.matching_methods(&path);
        if allowed.is_empty() {
            Outcome::NotFound
        } else {
            Outcome::MethodNotAllowed(allowed.join(", "))
        }
    }

    fn match_method_and_path(&self, method: &str, path: &str) -> Option<(H, Vec<String>)> {
        let segs = split_segments(path);
        let group =
            |m: &str| -> Vec<&Pattern> { self.pats.iter().filter(|p| p.method == m).collect() };
        if let Some(r) = match_at(&group(method), &segs, 0, &mut Vec::new()) {
            return Some(r);
        }
        if method == "HEAD"
            && let Some(r) = match_at(&group("GET"), &segs, 0, &mut Vec::new())
        {
            return Some(r);
        }
        match_at(&group(""), &segs, 0, &mut Vec::new())
    }

    fn matching_methods(&self, path: &str) -> Vec<String> {
        let segs = split_segments(path);
        let mut methods: Vec<&str> = self
            .pats
            .iter()
            .map(|p| p.method)
            .filter(|m| !m.is_empty())
            .collect();
        methods.sort_unstable();
        methods.dedup();
        let mut out: Vec<String> = Vec::new();
        for m in methods {
            let group: Vec<&Pattern> = self.pats.iter().filter(|p| p.method == m).collect();
            if match_at(&group, &segs, 0, &mut Vec::new()).is_some() {
                out.push(m.to_string());
            }
        }
        if out.iter().any(|m| m == "GET") && !out.iter().any(|m| m == "HEAD") {
            out.push("HEAD".to_string());
        }
        out.sort();
        out
    }
}

/// Go `firstSegment` applied repeatedly: each segment unescaped, a trailing slash is its own
/// `/` segment, `/` alone is one `/` segment.
fn split_segments(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        if rest == "/" {
            out.push("/".to_string());
            break;
        }
        let p = &rest[1..];
        let i = p.find('/').unwrap_or(p.len());
        out.push(path_unescape(&p[..i]).unwrap_or_else(|| p[..i].to_string()));
        rest = &p[i..];
    }
    out
}

fn match_at(
    cands: &[&Pattern],
    segs: &[String],
    i: usize,
    params: &mut Vec<String>,
) -> Option<(H, Vec<String>)> {
    if i == segs.len() {
        return cands
            .iter()
            .find(|p| !p.catch_all && p.segs.len() == i)
            .map(|p| (p.h, params.clone()));
    }
    let seg = &segs[i];
    let lits: Vec<&Pattern> = cands
        .iter()
        .copied()
        .filter(|p| !p.catch_all && matches!(p.segs.get(i), Some(Seg::Lit(l)) if l == seg))
        .collect();
    if !lits.is_empty()
        && let Some(r) = match_at(&lits, segs, i + 1, params)
    {
        return Some(r);
    }
    if seg != "/" {
        let wilds: Vec<&Pattern> = cands
            .iter()
            .copied()
            .filter(|p| !p.catch_all && matches!(p.segs.get(i), Some(Seg::Wild)))
            .collect();
        if !wilds.is_empty() {
            params.push(seg.clone());
            if let Some(r) = match_at(&wilds, segs, i + 1, params) {
                return Some(r);
            }
            params.pop();
        }
    }
    cands
        .iter()
        .find(|p| p.catch_all && p.segs.len() == i)
        .map(|p| (p.h, params.clone()))
}

/// Go `url.PathUnescape`: `None` on a bad `%` escape.
pub fn path_unescape(s: &str) -> Option<String> {
    percent_decode(s, false)
}

/// Go `url.QueryUnescape`: `+` is a space.
pub fn query_unescape(s: &str) -> Option<String> {
    percent_decode(s, true)
}

fn percent_decode(s: &str, plus_space: bool) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = b.get(i + 1..i + 3)?;
                let hex = std::str::from_utf8(h).ok()?;
                if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' if plus_space => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Go `shouldEscape(c, encodePath)`.
fn should_escape_path(c: u8) -> bool {
    if c.is_ascii_alphanumeric() {
        return false;
    }
    !matches!(
        c,
        b'-' | b'_' | b'.' | b'~' | b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'@'
    )
}

/// Go `url.URL{Path: p}.EscapedPath()` (no RawPath).
pub fn escape_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for &c in p.as_bytes() {
        if should_escape_path(c) {
            out.push_str(&format!("%{c:02X}"));
        } else {
            out.push(c as char);
        }
    }
    out
}

/// Go `validEncoded(s, encodePath)`: the raw path may be used as is.
fn valid_encoded(s: &str) -> bool {
    for &c in s.as_bytes() {
        match c {
            b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':'
            | b'@' | b'[' | b']' => {}
            b'%' => {}
            c if should_escape_path(c) => return false,
            _ => {}
        }
    }
    true
}

/// The request path as Go sees it: `(r.URL.Path, r.URL.EscapedPath())`. `None` = the request
/// target has a bad `%` escape (Go's server answers 400 before any handler).
pub fn request_paths(raw: &str) -> Option<(String, String)> {
    let decoded = path_unescape(raw)?;
    let escaped = if valid_encoded(raw) {
        raw.to_string()
    } else {
        escape_path(&decoded)
    };
    Some((decoded, escaped))
}

/// Go `url.ParseQuery` + `Values.Get`: the first value for `key` ("" when absent). Pairs whose
/// key or value does not unescape, and pairs with a `;` in the key, are skipped.
pub fn query_get(raw_query: &str, key: &str) -> String {
    for pair in raw_query.split('&') {
        if pair.is_empty() || pair.contains(';') {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (Some(k), Some(v)) = (query_unescape(k), query_unescape(v)) else {
            continue;
        };
        if k == key {
            return v;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(m: &Mux, method: &str, path: &str) -> Outcome {
        let (_, esc) = request_paths(path).unwrap();
        m.find(method, &esc, "")
    }

    #[test]
    fn literal_beats_wildcard() {
        let m = Mux::new(false);
        assert_eq!(
            h(&m, "GET", "/api/sessions/summary"),
            Outcome::Handler(H::SessionSummary, vec![])
        );
        assert_eq!(
            h(&m, "GET", "/api/sessions/abc"),
            Outcome::Handler(H::Session, vec!["abc".into()])
        );
    }

    #[test]
    fn segments_are_unescaped() {
        let m = Mux::new(true);
        assert_eq!(
            h(&m, "POST", "/api/accounts/h%C3%A9llo%20w%C3%B6rld/api-call"),
            Outcome::Handler(H::ApiCall, vec!["héllo wörld".into()])
        );
        assert_eq!(
            h(&m, "GET", "/api/h%C3%A9llo"),
            Outcome::Handler(H::Web, vec![])
        );
    }

    #[test]
    fn method_not_allowed_without_ui() {
        let m = Mux::new(false);
        assert_eq!(
            h(&m, "PATCH", "/api/accounts"),
            Outcome::MethodNotAllowed("GET, HEAD, POST".into())
        );
        assert_eq!(
            h(&m, "HEAD", "/api/health"),
            Outcome::Handler(H::Health, vec![])
        );
        let m = Mux::new(true);
        assert_eq!(
            h(&m, "PATCH", "/api/accounts"),
            Outcome::Handler(H::Web, vec![])
        );
    }

    #[test]
    fn trailing_slash_and_cleaning() {
        let m = Mux::new(false);
        assert_eq!(h(&m, "GET", "/api/accounts/"), Outcome::NotFound);
        assert_eq!(
            h(&m, "GET", "/api//accounts"),
            Outcome::Redirect("/api/accounts".into())
        );
    }

    #[test]
    fn query_values() {
        assert_eq!(query_get("a=1&account=x%20y&account=z", "account"), "x y");
        assert_eq!(query_get("days=30;x=1", "days"), "");
        assert_eq!(query_get("v=a+b", "v"), "a b");
    }
}
