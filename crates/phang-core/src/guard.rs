//! DNS-rebinding guard, ported from Go `guard()` in `backend/main.go`.
//!
//! Go's rule, in full:
//!
//! ```go
//! host := r.Host
//! if h, _, err := net.SplitHostPort(host); err == nil { host = h }
//! if host != "127.0.0.1" && host != "localhost" { http.Error(w, "forbidden", 403); return }
//! ```
//!
//! Go checks **only** the host. There is no Origin check and no token in the Go engine, so
//! there is none here either (adding one is a behaviour change for the server crate to decide).
//!
//! `r.Host` in Go is the authority of an absolute-form request target
//! (`GET http://127.0.0.1/ HTTP/1.1`) when there is one, otherwise the `Host` header (the
//! `:authority` pseudo-header for HTTP/2). Use [`effective_host`] to get the same value from
//! an axum/hyper request, then [`check_host`].

/// Hosts that may address the engine (compared exactly: case-sensitive, no trailing dot).
pub const ALLOWED_HOSTS: [&str; 2] = ["127.0.0.1", "localhost"];

/// Status Go answers with when the host is refused.
pub const FORBIDDEN_STATUS: u16 = 403;
/// Body Go writes (`http.Error` uses `fmt.Fprintln`, hence the newline).
pub const FORBIDDEN_BODY: &str = "forbidden\n";
/// `Content-Type` set by Go's `http.Error`.
pub const FORBIDDEN_CONTENT_TYPE: &str = "text/plain; charset=utf-8";
/// `http.Error` also sets `X-Content-Type-Options: nosniff`.
pub const FORBIDDEN_EXTRA_HEADER: (&str, &str) = ("X-Content-Type-Options", "nosniff");

/// Outcome of the guard for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Pass the request on to the routes.
    Allow,
    /// Answer [`FORBIDDEN_STATUS`] with [`FORBIDDEN_BODY`].
    Forbidden,
}

/// Go `guard` decision for a request whose `r.Host` is `host`.
pub fn check_host(host: &str) -> Verdict {
    let h = match split_host_port(host) {
        Ok((h, _port)) => h,
        Err(_) => host,
    };
    if ALLOWED_HOSTS.contains(&h) {
        Verdict::Allow
    } else {
        Verdict::Forbidden
    }
}

/// The value Go puts in `r.Host`: the URI authority of an absolute-form target (with any
/// `user@` part removed, as `url.URL.Host` has it) when present and non-empty, otherwise the
/// `Host` header, otherwise `""` (which the guard refuses).
pub fn effective_host<'a>(uri_authority: Option<&'a str>, host_header: Option<&'a str>) -> &'a str {
    if let Some(a) = uri_authority {
        let a = match a.rfind('@') {
            Some(i) => &a[i + 1..],
            None => a,
        };
        if !a.is_empty() {
            return a;
        }
    }
    host_header.unwrap_or("")
}

/// Why [`split_host_port`] refused an address (same cases as Go's `net.SplitHostPort`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitError {
    MissingPort,
    TooManyColons,
    MissingBracket,
    UnexpectedOpenBracket,
    UnexpectedCloseBracket,
}

/// Exact port of Go `net.SplitHostPort`. The port is not validated (Go doesn't either), and
/// `"[127.0.0.1]:80"` yields host `127.0.0.1`.
pub fn split_host_port(hostport: &str) -> Result<(&str, &str), SplitError> {
    let b = hostport.as_bytes();
    let Some(i) = hostport.rfind(':') else {
        return Err(SplitError::MissingPort);
    };
    let (host, j, k);
    if b[0] == b'[' {
        let Some(end) = hostport.find(']') else {
            return Err(SplitError::MissingBracket);
        };
        if end + 1 == b.len() {
            return Err(SplitError::MissingPort);
        } else if end + 1 != i {
            return Err(if b[end + 1] == b':' {
                SplitError::TooManyColons
            } else {
                SplitError::MissingPort
            });
        }
        host = &hostport[1..end];
        j = 1;
        k = end + 1;
    } else {
        host = &hostport[..i];
        if host.contains(':') {
            return Err(SplitError::TooManyColons);
        }
        j = 0;
        k = 0;
    }
    if hostport[j..].contains('[') {
        return Err(SplitError::UnexpectedOpenBracket);
    }
    if hostport[k..].contains(']') {
        return Err(SplitError::UnexpectedCloseBracket);
    }
    Ok((host, &hostport[i + 1..]))
}

#[cfg(test)]
mod tests {
    use super::Verdict::{Allow, Forbidden};
    use super::*;

    #[test]
    fn guard_table() {
        let cases = [
            ("127.0.0.1", Allow),
            ("127.0.0.1:4321", Allow),
            ("localhost", Allow),
            ("localhost:4321", Allow),
            ("127.0.0.1:", Allow),     // empty port is fine for SplitHostPort
            ("127.0.0.1:abc", Allow),  // port is never validated
            ("[127.0.0.1]:80", Allow), // brackets are stripped
            ("[localhost]:80", Allow),
            ("", Forbidden),          // HTTP/1.0 without Host
            ("LOCALHOST", Forbidden), // case-sensitive
            ("Localhost:80", Forbidden),
            ("localhost.", Forbidden),
            ("localhost.:80", Forbidden),
            ("127.0.0.2", Forbidden),
            ("0.0.0.0:80", Forbidden),
            ("[::1]:80", Forbidden), // IPv6 loopback is not on the list
            ("::1", Forbidden),
            ("[127.0.0.1]", Forbidden), // missing port → host stays "[127.0.0.1]"
            ("evil.com", Forbidden),
            ("evil.com:80", Forbidden),
            ("127.0.0.1.evil.com", Forbidden),
            ("localhost.evil.com:80", Forbidden),
            ("127.0.0.1:80:80", Forbidden), // too many colons → host unchanged
            (":80", Forbidden),
            (" 127.0.0.1", Forbidden),
            ("127.0.0.1 ", Forbidden),
        ];
        for (host, want) in cases {
            assert_eq!(check_host(host), want, "host {host:?}");
        }
    }

    /// Expected values produced by Go 1.27 `net.SplitHostPort` on the same inputs.
    #[test]
    fn split_host_port_table() {
        use SplitError::*;
        type Split = Result<(&'static str, &'static str), SplitError>;
        let cases: &[(&str, Split)] = &[
            ("a:1", Ok(("a", "1"))),
            ("a:", Ok(("a", ""))),
            (":1", Ok(("", "1"))),
            ("[::1]:80", Ok(("::1", "80"))),
            ("[a]:", Ok(("a", ""))),
            ("a", Err(MissingPort)),
            ("[a]", Err(MissingPort)),
            ("[a]b:1", Err(MissingPort)),
            ("[a]:b:1", Err(TooManyColons)),
            ("a:b:1", Err(TooManyColons)),
            ("[a:1", Err(MissingBracket)),
            ("a[:1", Err(UnexpectedOpenBracket)),
            ("[a[]:1", Err(UnexpectedOpenBracket)),
            ("a]:1", Err(UnexpectedCloseBracket)),
            ("[a]:1]", Err(UnexpectedCloseBracket)),
            ("[a]:]1", Err(UnexpectedCloseBracket)),
            ("[a]]:1", Err(MissingPort)),
        ];
        for (input, want) in cases {
            assert_eq!(split_host_port(input), *want, "split {input:?}");
        }
    }

    #[test]
    fn effective_host_table() {
        let cases = [
            (None, None, ""),
            (None, Some("localhost:1"), "localhost:1"),
            (Some("127.0.0.1:5"), Some("evil.com"), "127.0.0.1:5"),
            (Some("evil.com"), Some("127.0.0.1"), "evil.com"),
            (Some("u:p@127.0.0.1"), None, "127.0.0.1"),
            (Some(""), Some("localhost"), "localhost"),
        ];
        for (auth, header, want) in cases {
            assert_eq!(effective_host(auth, header), want, "{auth:?} {header:?}");
        }
    }
}
