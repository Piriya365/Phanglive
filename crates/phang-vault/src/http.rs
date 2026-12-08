//! `cookieGET`: a GET that carries the seller's cookie to TikTok's own web hosts only (port of
//! `backend/cookie.go` lines 220–318 and 446–472: `httpClient`, `clientFor`, `allowedHost`,
//! `cookieGET`, `fetchProfile`).
//!
//! Redirects are followed by hand (not by reqwest) so the Go rules can be kept exactly: at most 4
//! redirects (Go's `len(via) >= 5` refuses the 5th), the Cookie header is dropped once a hop
//! leaves the first host's domain, and the 15 s limit covers the whole call. One rule is new:
//! every redirect target must itself pass the host allow-list, otherwise the call fails.

use std::collections::HashMap;
use std::fmt;
use std::io::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use serde::Serialize;
use tokio::time::Instant as TokioInstant;
use url::Url;

use crate::gocompat;
use crate::profile::{self, ProfileInfo, Verdict};

/// The User-Agent Go sends when the account has none of its own (`browserUA`).
pub const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/// The endpoint a cookie is verified with (Go `profileURL`).
pub const PROFILE_URL: &str = "https://www.tiktok.com/node-webapp/api/common-app-context";

/// TikTok web's own "who am I" call, used when the first answer is unclear (Go `accountInfoURL`).
pub const ACCOUNT_INFO_URL: &str =
    "https://www.tiktok.com/passport/web/account/info/?aid=1459&app_language=th-TH";

/// A response or redirect landing on one of these means the cookie expired (Go `loginMarkers`).
const LOGIN_MARKERS: [&str; 5] = ["login", "passport", "signup", "/sso", "account/login"];

/// Go `profileTimeout`: the whole call, redirects and body included.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Go `io.LimitReader(r, 4<<20)`: at most 4 MiB of (decoded) body is read.
const READ_LIMIT: usize = 4 << 20;
/// Go `CheckRedirect`: `len(via) >= 5` → error, i.e. the 5th redirect is refused.
const MAX_VIA: usize = 5;
/// Go `fetchProfile` keeps 2000 bytes of body text in the result.
const PROFILE_MAX_BODY: usize = 2000;

/// The Thai error Go returns for an address outside `https://*.tiktok.com` (verbatim).
const HOST_NOT_ALLOWED: &str = "ใช้ได้เฉพาะที่อยู่ https://*.tiktok.com";

/// Go `apiResult`, JSON field names and order kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiResult {
    pub status: u16,
    #[serde(rename = "finalUrl")]
    pub final_url: String,
    #[serde(rename = "contentType")]
    pub content_type: String,
    #[serde(rename = "loggedOut")]
    pub logged_out: bool,
    /// The body as text, cut to `max_body` bytes. Bytes that are not UTF-8 are shown as U+FFFD,
    /// one per byte, which is what Go's JSON encoder prints for the same Go string.
    pub body: String,
    pub truncated: bool,
    #[serde(rename = "elapsedMs")]
    pub elapsed_ms: u64,
}

/// What [`CookieClient::fetch_profile`] found (Go `fetchProfile`'s first three results).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileCheck {
    pub profile: Option<ProfileInfo>,
    pub http: ApiResult,
    pub verdict: Verdict,
}

/// Why [`CookieClient::cookie_get`] did not produce a response. `Display` gives the same text as
/// Go's error where Go has one (the HTTP server shows it to the person).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieGetError {
    /// The address is not `https://tiktok.com` or `https://*.tiktok.com` (Go's Thai message).
    HostNotAllowed,
    /// New in Rust: a redirect pointed outside the allow-list; it was not followed.
    RedirectNotAllowed { location: String },
    /// Go: `Get "<location>": too many redirects`.
    TooManyRedirects { location: String },
    /// Go: `Get "<url>": failed to parse Location header "<loc>": <reason>`.
    BadLocation {
        url: String,
        location: String,
        reason: String,
    },
    /// Go: `Get "<url>": net/http: invalid header field value for "<name>"`.
    InvalidHeader { url: String, name: &'static str },
    /// Go: `Get "<url>": context deadline exceeded (Client.Timeout exceeded while awaiting headers)`.
    Timeout { url: String },
    /// Connection, TLS, proxy or protocol failure: `Get "<url>": <reason>` (reason text differs
    /// from Go's).
    Network { url: String, reason: String },
    /// The account's proxy uses a scheme other than http / https / socks5 / socks5h, or could
    /// not be set up.
    Proxy { reason: String },
}

impl fmt::Display for CookieGetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use gocompat::quote;
        match self {
            CookieGetError::HostNotAllowed => f.write_str(HOST_NOT_ALLOWED),
            CookieGetError::RedirectNotAllowed { location } => write!(
                f,
                "TikTok ส่งต่อไปที่อยู่นอก https://*.tiktok.com ({}) — ไม่ได้ตามไปเพื่อไม่ให้ cookie ออกนอก TikTok",
                quote(location)
            ),
            CookieGetError::TooManyRedirects { location } => {
                write!(f, "Get {}: too many redirects", quote(location))
            }
            CookieGetError::BadLocation {
                url,
                location,
                reason,
            } => write!(
                f,
                "Get {}: failed to parse Location header {}: {reason}",
                quote(url),
                quote(location)
            ),
            CookieGetError::InvalidHeader { url, name } => write!(
                f,
                "Get {}: net/http: invalid header field value for {}",
                quote(url),
                quote(name)
            ),
            CookieGetError::Timeout { url } => write!(
                f,
                "Get {}: context deadline exceeded (Client.Timeout exceeded while awaiting headers)",
                quote(url)
            ),
            CookieGetError::Network { url, reason } => write!(f, "Get {}: {reason}", quote(url)),
            CookieGetError::Proxy { reason } => write!(f, "ตั้งค่า proxy ไม่ได้: {reason}"),
        }
    }
}

impl std::error::Error for CookieGetError {}

/// Which hosts may receive the cookie. Production is always [`HostPolicy::TikTok`]; the loopback
/// policy exists only in this crate's unit tests (a local mock server, never the network).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostPolicy {
    TikTok,
    #[cfg(test)]
    Loopback,
}

impl HostPolicy {
    fn scheme(self) -> &'static str {
        match self {
            HostPolicy::TikTok => "https",
            #[cfg(test)]
            HostPolicy::Loopback => "http",
        }
    }

    fn host_ok(self, host: &str) -> bool {
        match self {
            HostPolicy::TikTok => host == "tiktok.com" || host.ends_with(".tiktok.com"),
            #[cfg(test)]
            HostPolicy::Loopback => host == "127.0.0.1",
        }
    }

    /// Check on the parsed URL (the host that would really be contacted).
    fn url_ok(self, u: &Url) -> bool {
        u.scheme() == self.scheme() && u.host_str().is_some_and(|h| self.host_ok(h))
    }

    /// Check on the raw text, reading the host the way Go's `url.Parse` + `Hostname()` would.
    /// Both checks must pass, so Rust accepts nothing Go rejects (WHATWG parsing is more
    /// forgiving: `https:www.tiktok.com`, `\`, `%2e` in hosts, tabs, full-width dots, …).
    fn raw_ok(self, raw: &str) -> bool {
        go_hostname(raw, self.scheme()).is_some_and(|h| self.host_ok(&h))
    }
}

/// Go `allowedHost`: `https` and a host that is `tiktok.com` or ends in `.tiktok.com`.
pub fn allowed_host(u: &Url) -> bool {
    HostPolicy::TikTok.url_ok(u)
}

/// The lowercased `Hostname()` Go would get from `raw`, or `None` when Go's `url.Parse` would fail
/// or the scheme is not `scheme`. Only the checks that matter for the allow-list are done.
fn go_hostname(raw: &str, scheme: &str) -> Option<String> {
    // net/url: invalid control character in URL
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let (sch, rest) = raw.split_once(':')?;
    if !sch.eq_ignore_ascii_case(scheme) {
        return None;
    }
    // Go needs "//" for an authority; "///" means an empty host.
    let rest = rest.strip_prefix("//")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // Go rejects bad %-escapes in the path and fragment (the query is kept raw).
    let (before_frag, frag) = tail.split_once('#').unwrap_or((tail, ""));
    let path = before_frag.split('?').next().unwrap_or("");
    if !valid_escapes(path) || !valid_escapes(frag) {
        return None;
    }
    let host_port = match authority.rfind('@') {
        Some(i) => &authority[i + 1..],
        None => authority,
    };
    // Go: a host with %-escapes other than %25 (IPv6 zones) is invalid.
    if host_port.contains('%') {
        return None;
    }
    let host = match host_port.rfind(':') {
        Some(i) if !host_port.ends_with(']') => {
            let port = &host_port[i + 1..];
            if !port.bytes().all(|b| b.is_ascii_digit()) {
                return None; // Go: invalid port
            }
            &host_port[..i]
        }
        _ => host_port,
    };
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() {
        return None;
    }
    Some(gocompat::to_lower(host))
}

fn valid_escapes(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if !(b.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
            {
                return false;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    true
}

/// Go `isDomainOrSubdomain(sub, parent)` (hosts already lowercase).
fn is_domain_or_subdomain(sub: &str, parent: &str) -> bool {
    if sub == parent {
        return true;
    }
    if sub.contains([':', '%']) {
        return false;
    }
    sub.strip_suffix(parent)
        .is_some_and(|head| head.ends_with('.'))
}

/// Go `stripPassword`: `user:xxxxx@host` in error messages.
fn strip_password(u: &Url) -> String {
    if u.password().is_some() {
        let mut c = u.clone();
        let _ = c.set_password(Some("xxxxx"));
        c.to_string()
    } else {
        u.to_string()
    }
}

/// How the account's proxy text is read (Go `clientFor`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProxyChoice {
    /// Empty, or text Go's `url.Parse` rejects or that has no host: Go silently goes direct.
    Direct,
    /// A proxy URL (scheme lowercased like Go).
    Via(String),
}

fn parse_proxy(proxy: &str) -> ProxyChoice {
    let p = proxy.trim();
    if p.is_empty() {
        return ProxyChoice::Direct;
    }
    // Go getScheme: [A-Za-z][A-Za-z0-9+.-]* followed by ':'; then "//" for a host.
    let Some((scheme, rest)) = p.split_once(':') else {
        return ProxyChoice::Direct;
    };
    let mut sc = scheme.chars();
    let scheme_ok = sc.next().is_some_and(|c| c.is_ascii_alphabetic())
        && sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok || p.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return ProxyChoice::Direct;
    }
    let Some(after) = rest.strip_prefix("//") else {
        return ProxyChoice::Direct;
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let authority = &after[..end];
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port.is_empty() {
        return ProxyChoice::Direct;
    }
    ProxyChoice::Via(format!("{}:{}", scheme.to_ascii_lowercase(), rest))
}

fn build_client(proxy: Option<&str>, policy: HostPolicy) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // Go sets Accept-Encoding itself and therefore decodes gzip by hand; reqwest must not.
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd();
    #[cfg(test)]
    if policy == HostPolicy::Loopback && proxy.is_none() {
        // Go never sends loopback requests to an environment proxy; keep tests hermetic too.
        b = b.no_proxy();
    }
    let _ = policy;
    if let Some(p) = proxy {
        let scheme = p.split(':').next().unwrap_or("");
        if !matches!(scheme, "http" | "https" | "socks5" | "socks5h") {
            return Err(format!(
                "ไม่รองรับ proxy แบบ {scheme}:// (ใช้ได้ http, https, socks5)"
            ));
        }
        let px = reqwest::Proxy::all(p).map_err(|e| e.to_string())?;
        b = b.proxy(px);
    }
    b.build().map_err(|e| error_chain(&e))
}

fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let t = c.to_string();
        if !s.contains(&t) {
            s.push_str(": ");
            s.push_str(&t);
        }
        cur = c.source();
    }
    s
}

/// The HTTP side of the vault crate: one shared client plus one per account proxy (cached).
pub struct CookieClient {
    policy: HostPolicy,
    direct: reqwest::Client,
    proxied: Mutex<HashMap<String, reqwest::Client>>,
    profile_url: String,
    account_info_url: String,
    timeout: Duration,
}

impl fmt::Debug for CookieClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieClient")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl CookieClient {
    /// The production client: cookie only to `https://tiktok.com` / `https://*.tiktok.com`.
    pub fn new() -> Result<CookieClient, CookieGetError> {
        Self::with_policy(HostPolicy::TikTok, PROFILE_URL, ACCOUNT_INFO_URL)
    }

    fn with_policy(
        policy: HostPolicy,
        profile_url: &str,
        account_info_url: &str,
    ) -> Result<CookieClient, CookieGetError> {
        let direct =
            build_client(None, policy).map_err(|reason| CookieGetError::Proxy { reason })?;
        Ok(CookieClient {
            policy,
            direct,
            proxied: Mutex::new(HashMap::new()),
            profile_url: profile_url.to_owned(),
            account_info_url: account_info_url.to_owned(),
            timeout: TIMEOUT,
        })
    }

    /// Test-only: allow `http://127.0.0.1` (a local mock) instead of TikTok.
    #[cfg(test)]
    fn for_loopback_tests(base: &str) -> CookieClient {
        Self::with_policy(
            HostPolicy::Loopback,
            &format!("{base}/node-webapp/api/common-app-context"),
            &format!("{base}/passport/web/account/info/?aid=1459&app_language=th-TH"),
        )
        .expect("test client")
    }

    fn client_for(&self, proxy: &str) -> Result<reqwest::Client, CookieGetError> {
        let ProxyChoice::Via(p) = parse_proxy(proxy) else {
            return Ok(self.direct.clone());
        };
        let mut cache = self
            .proxied
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(c) = cache.get(&p) {
            return Ok(c.clone());
        }
        let c = build_client(Some(&p), self.policy)
            .map_err(|reason| CookieGetError::Proxy { reason })?;
        cache.insert(p, c.clone());
        Ok(c)
    }

    /// Go `cookieGET`: GET `raw_url` with the cookie (omitted when empty), `user_agent` (or
    /// [`BROWSER_UA`] when empty) and the account's `proxy` (`""` = none; http, https or socks5
    /// URL). Returns the summary and the decoded body (at most 4 MiB). `max_body` > 0 cuts the
    /// summary's `body` text to that many bytes. A non-2xx status is not an error.
    pub async fn cookie_get(
        &self,
        raw_url: &str,
        cookie: &str,
        user_agent: &str,
        max_body: usize,
        proxy: &str,
    ) -> Result<(ApiResult, Vec<u8>), CookieGetError> {
        if !self.policy.raw_ok(raw_url) {
            return Err(CookieGetError::HostNotAllowed);
        }
        let first = Url::parse(raw_url).map_err(|_| CookieGetError::HostNotAllowed)?;
        if !self.policy.url_ok(&first) {
            return Err(CookieGetError::HostNotAllowed);
        }
        let client = self.client_for(proxy)?;
        let ua = if user_agent.is_empty() {
            BROWSER_UA
        } else {
            user_agent
        };

        let start = Instant::now();
        let deadline = TokioInstant::now() + self.timeout;
        let first_host = first.host_str().unwrap_or("").to_owned();
        let first_host_port = host_port(&first);
        let mut url = first.clone();
        let mut via = 0usize; // requests already sent (Go: len(via) / len(reqs))
        let mut strip_cookie = false;
        let mut last_resp_url: Option<Url> = None;

        let mut resp = loop {
            let err_url = || strip_password(last_resp_url.as_ref().unwrap_or(&url));
            let headers =
                request_headers(ua, if strip_cookie { "" } else { cookie }).map_err(|name| {
                    CookieGetError::InvalidHeader {
                        url: err_url(),
                        name,
                    }
                })?;
            let send = client.get(url.clone()).headers(headers).send();
            let resp = match tokio::time::timeout_at(deadline, send).await {
                Err(_) => return Err(CookieGetError::Timeout { url: err_url() }),
                Ok(Err(e)) => {
                    return Err(CookieGetError::Network {
                        url: err_url(),
                        reason: error_chain(&e.without_url()),
                    });
                }
                Ok(Ok(r)) => r,
            };
            via += 1;
            if !matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                break resp;
            }
            // Go: a 3xx without Location is returned as the answer.
            let Some(loc) = resp.headers().get(header::LOCATION) else {
                break resp;
            };
            let loc = gocompat::lossy_per_byte(loc.as_bytes());
            let next = if loc.bytes().any(|b| b < 0x20 || b == 0x7f) {
                Err("net/url: invalid control character in URL".to_owned())
            } else {
                url.join(&loc).map_err(|e| e.to_string())
            };
            let next = next.map_err(|reason| CookieGetError::BadLocation {
                url: err_url(),
                location: loc.clone(),
                reason,
            })?;
            if via >= MAX_VIA {
                return Err(CookieGetError::TooManyRedirects { location: loc });
            }
            if !self.policy.url_ok(&next) {
                return Err(CookieGetError::RedirectNotAllowed { location: loc });
            }
            // Go: the Cookie header goes on to the same domain or its subdomains only, and once
            // dropped it stays dropped.
            if !strip_cookie
                && host_port(&next) != first_host_port
                && !is_domain_or_subdomain(next.host_str().unwrap_or(""), &first_host)
            {
                strip_cookie = true;
            }
            last_resp_url = Some(url.clone());
            url = next;
        };

        let gzip = resp
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
        let body = read_body(&mut resp, gzip, deadline).await;
        let final_url = resp.url().clone();
        let mut res = ApiResult {
            status: resp.status().as_u16(),
            final_url: final_url.to_string(),
            content_type: resp
                .headers()
                .get(header::CONTENT_TYPE)
                .map(|v| gocompat::lossy_per_byte(v.as_bytes()))
                .unwrap_or_default(),
            logged_out: false,
            body: String::new(),
            truncated: false,
            elapsed_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
        };
        // Only a REDIRECT onto a login page means the cookie expired; asking for a
        // passport/account address directly is not a bounce.
        if final_url.as_str() != first.as_str() {
            let path = percent_encoding::percent_decode_str(final_url.path()).decode_utf8_lossy();
            let target = gocompat::to_lower(&format!("{}{}", host_port(&final_url), path));
            if LOGIN_MARKERS.iter().any(|m| target.contains(m)) {
                res.logged_out = true;
            }
        }
        let shown = if max_body > 0 && body.len() > max_body {
            res.truncated = true;
            &body[..max_body]
        } else {
            &body[..]
        };
        res.body = gocompat::lossy_per_byte(shown);
        Ok((res, body))
    }

    /// Go `fetchProfile`: judge the common-app-context answer; when that is unclear, look once at
    /// passport/web/account/info. An error is returned only when the first request fails.
    pub async fn fetch_profile(
        &self,
        cookie: &str,
        user_agent: &str,
        proxy: &str,
    ) -> Result<ProfileCheck, CookieGetError> {
        let (res, body) = self
            .cookie_get(
                &self.profile_url,
                cookie,
                user_agent,
                PROFILE_MAX_BODY,
                proxy,
            )
            .await?;
        let (p, verdict) = profile::judge_profile(&res, &body);
        if verdict != Verdict::Unknown {
            return Ok(ProfileCheck {
                profile: p,
                http: res,
                verdict,
            });
        }
        let unknown = |http| ProfileCheck {
            profile: None,
            http,
            verdict: Verdict::Unknown,
        };
        let Ok((res2, body2)) = self
            .cookie_get(
                &self.account_info_url,
                cookie,
                user_agent,
                PROFILE_MAX_BODY,
                proxy,
            )
            .await
        else {
            return Ok(unknown(res));
        };
        if let Some(p2) = profile::profile_from_account_info(&body2) {
            return Ok(ProfileCheck {
                profile: Some(p2),
                http: res2,
                verdict: Verdict::Ok,
            });
        }
        if res2.logged_out || contains_bytes(&body2, b"session_expired") {
            return Ok(ProfileCheck {
                profile: None,
                http: res2,
                verdict: Verdict::Expired,
            });
        }
        Ok(unknown(res))
    }
}

/// Go `u.Host`: host plus the port when the URL text had a non-default one.
fn host_port(u: &Url) -> String {
    match (u.host_str(), u.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        _ => String::new(),
    }
}

fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The headers Go sets in `cookieGET`. Err = the name of a header whose value Go's transport
/// would refuse (control characters).
fn request_headers(ua: &str, cookie: &str) -> Result<HeaderMap, &'static str> {
    let mut h = HeaderMap::new();
    let mut set = |name: HeaderName, label: &'static str, v: &str| {
        let v = HeaderValue::from_bytes(v.as_bytes()).map_err(|_| label)?;
        h.insert(name, v);
        Ok::<(), &'static str>(())
    };
    set(header::USER_AGENT, "User-Agent", ua)?;
    set(
        header::ACCEPT,
        "Accept",
        "application/json, text/plain, */*",
    )?;
    set(
        header::ACCEPT_LANGUAGE,
        "Accept-Language",
        "th-TH,th;q=0.9,en;q=0.8",
    )?;
    set(header::ACCEPT_ENCODING, "Accept-Encoding", "gzip")?;
    set(header::REFERER, "Referer", "https://www.tiktok.com/")?;
    if !cookie.is_empty() {
        set(header::COOKIE, "Cookie", cookie)?;
    }
    Ok(h)
}

/// Reads at most [`READ_LIMIT`] bytes of body, gunzipping when `gzip` and the data starts with a
/// valid gzip header. Like Go's `io.ReadAll` with the error ignored, a read error or the deadline
/// ends the body early without failing the call.
async fn read_body(resp: &mut reqwest::Response, gzip: bool, deadline: TokioInstant) -> Vec<u8> {
    let mut raw: Vec<u8> = Vec::new();
    let mut ended = false;

    // Go's gzip.NewReader reads the 10-byte header first; when it is not gzip Go falls back to the
    // plain body. Buffer that much to decide.
    if gzip {
        while raw.len() < 10 && !ended {
            match next_chunk(resp, deadline).await {
                Some(c) => raw.extend_from_slice(&c),
                None => ended = true,
            }
        }
        if gzip_header_ok(&raw) {
            return gunzip_stream(resp, raw, ended, deadline).await;
        }
    }
    while raw.len() < READ_LIMIT && !ended {
        match next_chunk(resp, deadline).await {
            Some(c) => raw.extend_from_slice(&c),
            None => ended = true,
        }
    }
    raw.truncate(READ_LIMIT);
    raw
}

async fn next_chunk(resp: &mut reqwest::Response, deadline: TokioInstant) -> Option<Vec<u8>> {
    match tokio::time::timeout_at(deadline, resp.chunk()).await {
        Ok(Ok(Some(b))) => Some(b.to_vec()),
        _ => None,
    }
}

/// The fixed part Go's `gzip.Reader` checks: magic 1f 8b, method 8 (deflate), no reserved flags.
fn gzip_header_ok(b: &[u8]) -> bool {
    b.len() >= 10 && b[0] == 0x1f && b[1] == 0x8b && b[2] == 8 && b[3] & 0xe0 == 0
}

async fn gunzip_stream(
    resp: &mut reqwest::Response,
    first: Vec<u8>,
    mut ended: bool,
    deadline: TokioInstant,
) -> Vec<u8> {
    // Multi-member like Go's gzip.Reader. Fed in small slices so a tiny compressed chunk cannot
    // expand far past the 4 MiB limit in one write.
    let mut dec = flate2::write::MultiGzDecoder::new(Vec::new());
    let mut pending = first;
    loop {
        for piece in pending.chunks(4096) {
            if dec.write_all(piece).is_err() || dec.get_ref().len() >= READ_LIMIT {
                return finish(dec);
            }
        }
        if ended {
            return finish(dec);
        }
        match next_chunk(resp, deadline).await {
            Some(c) => pending = c,
            None => {
                ended = true;
                pending = Vec::new();
            }
        }
    }
}

fn finish(mut dec: flate2::write::MultiGzDecoder<Vec<u8>>) -> Vec<u8> {
    let _ = dec.flush();
    let _ = dec.try_finish();
    let mut out = std::mem::take(dec.get_mut());
    out.truncate(READ_LIMIT);
    out
}

#[cfg(test)]
mod tests;
