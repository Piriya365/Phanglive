//! A small HTTP/1.1 client with Go's `http.Transport` habits, shared by the cookie calls
//! ([`crate::CookieClient`]) and the engine's AI / Telegram calls (phang-server `goclient`):
//!
//! * proxy: a fixed per-account proxy (Go `http.ProxyURL`), or the environment
//!   (`HTTPS_PROXY` / `HTTP_PROXY` / `NO_PROXY`, never for loopback — Go
//!   `http.ProxyFromEnvironment`); schemes `http`, `https`, `socks5`, `socks5h`;
//! * HTTPS through an HTTP(S) proxy uses `CONNECT`; plain HTTP is sent in absolute form;
//!   SOCKS5 asks the proxy to connect by host name (no local DNS), with user/password when the
//!   proxy URL has them;
//! * error texts are Go's, without the `Get "<url>": ` prefix the caller adds: a refused tunnel
//!   is the proxy's status text (`Bad Gateway`), a refused dial is
//!   `dial tcp 127.0.0.1:9: connect: connection refused`, a proxy that cannot be reached is
//!   `proxyconnect tcp: …`, a SOCKS failure is `socks connect tcp <proxy>-><target>: …`.
//!
//! One connection per request (no keep-alive pool) and HTTP/1.1 only (Go may use HTTP/2).

use std::net::IpAddr;
use std::sync::{Arc, LazyLock};

use ::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use url::Url;

/// Go's default `User-Agent`.
pub const GO_USER_AGENT: &str = "Go-http-client/1.1";

/// Which proxy a request uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyMode<'a> {
    /// Go `http.ProxyFromEnvironment`.
    Environment,
    /// Go `http.ProxyURL(u)`: always this proxy (also for loopback, like Go).
    Fixed(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Http,
    Https,
    Socks5,
}

/// A parsed proxy URL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proxy {
    kind: Kind,
    host: String,
    port: u16,
    /// Decoded user and password (`Basic` for HTTP proxies, RFC 1929 for SOCKS5).
    user: Option<(String, String)>,
}

/// Schemes a proxy may use (Go's transport knows these; anything else is refused here).
pub fn proxy_scheme_supported(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "socks5" | "socks5h"
    )
}

fn parse_proxy_url(raw: &str) -> Result<Proxy, String> {
    let u = Url::parse(raw).map_err(|e| format!("invalid proxy address {raw:?}: {e}"))?;
    let kind = match u.scheme() {
        "http" => Kind::Http,
        "https" => Kind::Https,
        "socks5" | "socks5h" => Kind::Socks5,
        s => return Err(format!("proxy scheme {s:?} is not supported")),
    };
    let host = match u.host() {
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        Some(h) => h.to_string(),
        None => return Err(format!("invalid proxy address {raw:?}: no host")),
    };
    let port = u.port().unwrap_or(match kind {
        Kind::Http => 80,
        Kind::Https => 443,
        Kind::Socks5 => 1080,
    });
    let dec = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8_lossy()
            .into_owned()
    };
    let user = (!u.username().is_empty() || u.password().is_some())
        .then(|| (dec(u.username()), dec(u.password().unwrap_or(""))));
    Ok(Proxy {
        kind,
        host,
        port,
        user,
    })
}

fn env_any(names: &[&str]) -> String {
    for n in names {
        if let Ok(v) = std::env::var(n)
            && !v.is_empty()
        {
            return v;
        }
    }
    String::new()
}

fn is_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Go `httpproxy.Config.useProxy` (the common NO_PROXY forms).
pub(crate) fn no_proxy_matches(no_proxy: &str, host: &str, port: u16) -> bool {
    let host = host.to_ascii_lowercase();
    for entry in no_proxy.split(',') {
        let e = entry.trim().to_ascii_lowercase();
        if e.is_empty() {
            continue;
        }
        if e == "*" {
            return true;
        }
        let (name, eport) = match e.rsplit_once(':') {
            Some((n, p)) if !n.contains(':') && p.parse::<u16>().is_ok() => {
                (n.to_string(), p.parse::<u16>().ok())
            }
            _ => (e.clone(), None),
        };
        if eport.is_some_and(|p| p != port) {
            continue;
        }
        let name = name.trim_start_matches("*.").to_string();
        let bare = name.trim_start_matches('.');
        if host == bare || (name.starts_with('.') && host.ends_with(&name)) {
            return true;
        }
        if !name.starts_with('.') && host.ends_with(&format!(".{bare}")) {
            return true;
        }
    }
    false
}

/// Go `http.ProxyFromEnvironment` for a target.
fn env_proxy(https: bool, host: &str, port: u16) -> Result<Option<Proxy>, String> {
    if is_loopback(host) {
        return Ok(None);
    }
    let raw = if https {
        env_any(&["HTTPS_PROXY", "https_proxy"])
    } else if std::env::var_os("REQUEST_METHOD").is_some() {
        String::new()
    } else {
        env_any(&["HTTP_PROXY", "http_proxy"])
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if no_proxy_matches(&env_any(&["NO_PROXY", "no_proxy"]), host, port) {
        return Ok(None);
    }
    // Go httpproxy.parseProxy: a value without a usable scheme/host is retried as http://…
    let with_scheme = match Url::parse(&raw) {
        Ok(u) if u.has_host() => raw.clone(),
        _ => format!("http://{raw}"),
    };
    parse_proxy_url(&with_scheme).map(Some)
}

fn base64(input: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(input)
}

fn basic_auth(user: &Option<(String, String)>) -> Option<String> {
    user.as_ref()
        .map(|(u, p)| format!("Basic {}", base64(format!("{u}:{p}").as_bytes())))
}

/// Go's `syscall.Errno` text for the errors a dial produces.
fn errno_text(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => "connection refused".into(),
        K::ConnectionReset => "connection reset by peer".into(),
        K::TimedOut => "operation timed out".into(),
        K::NetworkUnreachable => "network is unreachable".into(),
        K::HostUnreachable => "no route to host".into(),
        K::AddrNotAvailable => "can't assign requested address".into(),
        K::PermissionDenied => "permission denied".into(),
        _ => {
            let s = e.to_string();
            let s = s.split(" (os error").next().unwrap_or(&s).to_string();
            let mut c = s.chars();
            match c.next() {
                Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
                None => s,
            }
        }
    }
}

fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Go `net.Dial("tcp", host:port)`, with Go's error texts.
async fn dial(host: &str, port: u16) -> Result<TcpStream, String> {
    let no_host = || format!("dial tcp: lookup {host}: no such host");
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| no_host())?
        .collect();
    let mut last = no_host();
    for a in addrs {
        match TcpStream::connect(a).await {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = format!("dial tcp {a}: connect: {}", errno_text(&e)),
        }
    }
    Err(last)
}

/// A response head read byte by byte so nothing after it is consumed.
async fn read_head<S: AsyncRead + Unpin>(s: &mut S) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && !buf.ends_with(b"\n\n") {
        match s.read(&mut b).await {
            Ok(0) if buf.is_empty() => return Err("EOF".into()),
            Ok(0) => return Err("unexpected EOF".into()),
            Ok(_) => buf.push(b[0]),
            Err(e) => return Err(errno_text(&e)),
        }
        if buf.len() > 64 * 1024 {
            return Err("proxy response too large".into());
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Go's `CONNECT` step. `Err` is Go's text: the status text after the code (`Bad Gateway`).
async fn connect_tunnel<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    authority: &str,
    auth: Option<&str>,
) -> Result<(), String> {
    let mut req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: {GO_USER_AGENT}\r\n"
    );
    if let Some(a) = auth {
        req.push_str(&format!("Proxy-Authorization: {a}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())
        .await
        .map_err(|e| errno_text(&e))?;
    let head = read_head(s).await?;
    let line = head.lines().next().unwrap_or("");
    let status = line
        .split_once(' ')
        .map_or("", |(_, rest)| rest.trim_start_matches(' '));
    let code: u16 = status
        .get(..3)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| format!("malformed HTTP response {line:?}"))?;
    if code != 200 {
        return Err(match status.split_once(' ') {
            Some((_, text)) => text.to_string(),
            None => "unknown status code".to_string(),
        });
    }
    Ok(())
}

/// Go `socks.Reply.String()`.
fn socks_reply_text(code: u8) -> String {
    match code {
        0x01 => "general SOCKS server failure".into(),
        0x02 => "connection not allowed by ruleset".into(),
        0x03 => "network unreachable".into(),
        0x04 => "host unreachable".into(),
        0x05 => "connection refused".into(),
        0x06 => "TTL expired".into(),
        0x07 => "command not supported".into(),
        0x08 => "address type not supported".into(),
        n => format!("unknown code: {n}"),
    }
}

async fn read_exact<S: AsyncRead + Unpin>(s: &mut S, buf: &mut [u8]) -> Result<(), String> {
    let mut got = 0;
    while got < buf.len() {
        match s.read(&mut buf[got..]).await {
            Ok(0) if got == 0 => return Err("EOF".into()),
            Ok(0) => return Err("unexpected EOF".into()),
            Ok(n) => got += n,
            Err(e) => return Err(errno_text(&e)),
        }
    }
    Ok(())
}

/// Go `socks.Dialer.DialWithConn` (CONNECT command), errors without the `socks connect` prefix.
async fn socks5_handshake<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    host: &str,
    port: u16,
    user: Option<&(String, String)>,
) -> Result<(), String> {
    let w = |e: std::io::Error| errno_text(&e);
    let mut hello = vec![5u8];
    if user.is_some() {
        hello.extend([2, 0x00, 0x02]);
    } else {
        hello.extend([1, 0x00]);
    }
    s.write_all(&hello).await.map_err(w)?;
    let mut b = [0u8; 2];
    read_exact(s, &mut b).await?;
    if b[0] != 5 {
        return Err(format!("unexpected protocol version {}", b[0]));
    }
    match (b[1], user) {
        (0x00, _) => {}
        (0x02, Some((u, p))) => {
            if u.len() > 255 || p.len() > 255 {
                return Err("invalid username/password".into());
            }
            let mut a = vec![1u8, u.len() as u8];
            a.extend(u.as_bytes());
            a.push(p.len() as u8);
            a.extend(p.as_bytes());
            s.write_all(&a).await.map_err(w)?;
            read_exact(s, &mut b).await?;
            if b[0] != 1 {
                return Err("invalid username/password version".into());
            }
            if b[1] != 0 {
                return Err("username/password authentication failed".into());
            }
        }
        (0xff, _) => return Err("no acceptable authentication methods".into()),
        (m, _) => return Err(format!("unsupported authentication method {m}")),
    }
    let mut req = vec![5u8, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            req.push(1);
            req.extend(ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            req.push(4);
            req.extend(ip.octets());
        }
        Err(_) => {
            if host.len() > 255 {
                return Err("FQDN too long".into());
            }
            req.push(3);
            req.push(host.len() as u8);
            req.extend(host.as_bytes());
        }
    }
    req.extend(port.to_be_bytes());
    s.write_all(&req).await.map_err(w)?;
    let mut head = [0u8; 4];
    read_exact(s, &mut head).await?;
    if head[0] != 5 {
        return Err(format!("unexpected protocol version {}", head[0]));
    }
    if head[1] != 0 {
        return Err(format!("unknown error {}", socks_reply_text(head[1])));
    }
    if head[2] != 0 {
        return Err("non-zero reserved field".into());
    }
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8; 1];
            read_exact(s, &mut l).await?;
            usize::from(l[0])
        }
        t => return Err(format!("unknown address type {t}")),
    };
    let mut rest = vec![0u8; skip + 2];
    read_exact(s, &mut rest).await?;
    Ok(())
}

static TLS: LazyLock<Option<Arc<rustls::ClientConfig>>> = LazyLock::new(|| {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_platform_verifier()
        .ok()?
        .with_no_client_auth();
    Some(Arc::new(cfg))
});

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

async fn tls_wrap(io: Box<dyn Io>, host: &str) -> Result<Box<dyn Io>, String> {
    let cfg = TLS
        .clone()
        .ok_or_else(|| "tls: no root certificates".to_string())?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| format!("tls: {e}"))?;
    let tls = tokio_rustls::TlsConnector::from(cfg)
        .connect(name, io)
        .await
        .map_err(|e| format!("tls: {e}"))?;
    Ok(Box::new(tls))
}

/// A response whose body is read as it arrives.
#[derive(Debug)]
pub struct GoResponse {
    pub status: u16,
    pub headers: HeaderMap,
    body: hyper::body::Incoming,
}

impl GoResponse {
    /// The next piece of body; `None` at the end or on a read error (Go's `io.ReadAll` with
    /// the error ignored).
    pub async fn chunk(&mut self) -> Option<Bytes> {
        loop {
            match self.body.frame().await {
                Some(Ok(f)) => {
                    if let Ok(d) = f.into_data()
                        && !d.is_empty()
                    {
                        return Some(d);
                    }
                }
                _ => return None,
            }
        }
    }

    /// At most `limit` bytes of body.
    pub async fn read_limited(mut self, limit: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < limit {
            match self.chunk().await {
                Some(c) => out.extend_from_slice(&c),
                None => break,
            }
        }
        out.truncate(limit);
        out
    }
}

/// `Host` header value: the URL's host, plus the port when the URL has a non-default one.
fn host_header(u: &Url) -> String {
    let host = match u.host() {
        Some(url::Host::Ipv6(ip)) => format!("[{ip}]"),
        Some(h) => h.to_string(),
        None => String::new(),
    };
    match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host,
    }
}

/// Send one request. `headers` are written after `Host` and `User-Agent` (Go's order: Host,
/// User-Agent, then the rest sorted by name); `User-Agent` defaults to Go's. No timeout here:
/// the caller wraps the call (Go's `Client.Timeout` / context). `Err` is Go's error text
/// without the `<Method> "<url>": ` prefix.
pub async fn send(
    method: &str,
    url: &Url,
    headers: &HeaderMap,
    body: Vec<u8>,
    proxy: ProxyMode<'_>,
) -> Result<GoResponse, String> {
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        s => return Err(format!("unsupported protocol scheme {s:?}")),
    };
    let host = match url.host() {
        Some(url::Host::Ipv6(ip)) => ip.to_string(),
        Some(h) => h.to_string(),
        None => return Err("no Host in request URL".into()),
    };
    let port = url
        .port_or_known_default()
        .unwrap_or(if https { 443 } else { 80 });
    let authority = join_host_port(&host, port);
    let proxy = match proxy {
        ProxyMode::Fixed(raw) => Some(parse_proxy_url(raw)?),
        ProxyMode::Environment => env_proxy(https, &host, port)?,
    };

    let mut absolute_form = false;
    let io: Box<dyn Io> = match &proxy {
        None => Box::new(dial(&host, port).await?),
        Some(p) => {
            let raw = dial(&p.host, p.port)
                .await
                .map_err(|e| format!("proxyconnect tcp: {e}"))?;
            let proxy_addr = raw
                .peer_addr()
                .map_or_else(|_| join_host_port(&p.host, p.port), |a| a.to_string());
            let mut conn: Box<dyn Io> = match p.kind {
                Kind::Https => tls_wrap(Box::new(raw), &p.host)
                    .await
                    .map_err(|e| format!("proxyconnect tcp: {e}"))?,
                Kind::Http | Kind::Socks5 => Box::new(raw),
            };
            match p.kind {
                Kind::Socks5 => {
                    socks5_handshake(&mut conn, &host, port, p.user.as_ref())
                        .await
                        .map_err(|e| format!("socks connect tcp {proxy_addr}->{authority}: {e}"))?;
                }
                Kind::Http | Kind::Https if https => {
                    connect_tunnel(&mut conn, &authority, basic_auth(&p.user).as_deref()).await?;
                }
                Kind::Http | Kind::Https => absolute_form = true,
            }
            conn
        }
    };
    let io = if https {
        tls_wrap(io, &host).await?
    } else {
        io
    };

    let (mut sender, conn) = hyper::client::conn::http1::Builder::new()
        .title_case_headers(true)
        .handshake::<_, Full<Bytes>>(TokioIo::new(io))
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let target = if absolute_form {
        url.as_str().to_string()
    } else {
        let mut t = url.path().to_string();
        if let Some(q) = url.query() {
            t.push('?');
            t.push_str(q);
        }
        t
    };
    let mut rb = ::http::Request::builder()
        .method(method)
        .uri(target)
        .header(header::HOST, host_header(url));
    let ua = headers
        .get(header::USER_AGENT)
        .cloned()
        .unwrap_or(HeaderValue::from_static(GO_USER_AGENT));
    rb = rb.header(header::USER_AGENT, ua);
    let mut rest: Vec<(&HeaderName, &HeaderValue)> = headers
        .iter()
        .filter(|(k, _)| *k != header::USER_AGENT && *k != header::HOST)
        .collect();
    if absolute_form
        && let Some(a) = proxy.as_ref().and_then(|p| basic_auth(&p.user))
        && let Ok(v) = HeaderValue::from_str(&a)
    {
        rb = rb.header("Proxy-Authorization", v);
    }
    rest.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    for (k, v) in rest {
        rb = rb.header(k, v);
    }
    let req = rb
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| e.to_string())?;
    let res = sender.send_request(req).await.map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let (parts, body) = res.into_parts();
    Ok(GoResponse {
        status,
        headers: parts.headers,
        body,
    })
}

/// Go `strconv.Quote` (enough for URLs).
pub fn go_quote(s: &str) -> String {
    crate::gocompat::quote(s)
}

#[cfg(test)]
mod tests;
