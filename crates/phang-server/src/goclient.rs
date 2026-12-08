//! A small HTTP client with Go's `http.DefaultTransport` habits, for the AI and Telegram calls:
//! the proxy comes from `HTTPS_PROXY` / `HTTP_PROXY` / `NO_PROXY` (never for loopback), HTTPS
//! through a proxy uses `CONNECT`, and errors read like Go's `*url.Error`
//! (`Post "<url>": Bad Gateway` when the proxy refuses the tunnel).

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// A finished response: status and (at most `max_body` bytes of) body.
#[derive(Debug, Clone)]
pub struct GoResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Go's text for an error from the vault's cookie client (`Get "<url>": <reason>`).
pub fn vault_error_text(e: &phang_vault::CookieGetError) -> String {
    e.to_string()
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

struct Target {
    https: bool,
    host: String,
    port: u16,
    /// `host:port` as Go writes it in CONNECT.
    authority: String,
    path_and_query: String,
}

fn parse_target(url: &str) -> Result<Target, String> {
    let uri: http::Uri = url.parse().map_err(|_| "invalid URL".to_string())?;
    let https = match uri.scheme_str() {
        Some("https") => true,
        Some("http") => false,
        Some(s) => return Err(format!("unsupported protocol scheme \"{s}\"")),
        None => return Err("unsupported protocol scheme \"\"".into()),
    };
    let host = uri
        .host()
        .ok_or_else(|| "no Host in request URL".to_string())?;
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = uri.port_u16().unwrap_or(if https { 443 } else { 80 });
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let path_and_query = uri
        .path_and_query()
        .map_or("/".to_string(), |p| p.as_str().to_string());
    Ok(Target {
        https,
        host,
        port,
        authority,
        path_and_query,
    })
}

struct Proxy {
    host: String,
    port: u16,
    auth: Option<String>,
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
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Go `httpproxy.Config.useProxy` (the common NO_PROXY forms).
fn no_proxy_matches(no_proxy: &str, host: &str, port: u16) -> bool {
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

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for ch in input.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if ch.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Go `http.ProxyFromEnvironment` for this target.
fn proxy_for(t: &Target) -> Result<Option<Proxy>, String> {
    if is_loopback(&t.host) {
        return Ok(None);
    }
    let raw = if t.https {
        env_any(&["HTTPS_PROXY", "https_proxy"])
    } else if std::env::var_os("REQUEST_METHOD").is_some() {
        String::new()
    } else {
        env_any(&["HTTP_PROXY", "http_proxy"])
    };
    if raw.is_empty() {
        return Ok(None);
    }
    if no_proxy_matches(&env_any(&["NO_PROXY", "no_proxy"]), &t.host, t.port) {
        return Ok(None);
    }
    let with_scheme = if raw.contains("://") {
        raw.clone()
    } else {
        format!("http://{raw}")
    };
    let uri: http::Uri = with_scheme
        .parse()
        .map_err(|_| format!("invalid proxy address {raw:?}"))?;
    let scheme = uri.scheme_str().unwrap_or("http").to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("proxy scheme {scheme:?} is not supported here"));
    }
    let host = uri
        .host()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = uri
        .port_u16()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let auth = uri
        .authority()
        .and_then(|a| a.as_str().rsplit_once('@').map(|(u, _)| u.to_string()))
        .map(|u| {
            let dec = crate::router::query_unescape(&u).unwrap_or(u);
            format!("Basic {}", base64(dec.as_bytes()))
        });
    Ok(Some(Proxy { host, port, auth }))
}

/// Go's text for a dial error.
fn dial_error(addr: &str, e: &std::io::Error) -> String {
    format!("dial tcp {addr}: connect: {}", crate::media::errno_text(e))
}

async fn dial(host: &str, port: u16) -> Result<TcpStream, String> {
    let addr_text = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| format!("dial tcp: lookup {host}: no such host"))?
        .collect();
    let mut last = format!("dial tcp: lookup {host}: no such host");
    for a in addrs {
        match TcpStream::connect(a).await {
            Ok(s) => return Ok(s),
            Err(e) => last = dial_error(&a.to_string(), &e),
        }
    }
    let _ = addr_text;
    Err(last)
}

/// Read a response head (status line + headers) byte by byte so nothing after it is consumed.
async fn read_head<S: AsyncRead + Unpin>(s: &mut S) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && !buf.ends_with(b"\n\n") {
        match s.read(&mut b).await {
            Ok(0) => return Err("unexpected EOF".into()),
            Ok(_) => buf.push(b[0]),
            Err(e) => return Err(e.to_string()),
        }
        if buf.len() > 64 * 1024 {
            return Err("proxy response too large".into());
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Go's `CONNECT` step: `Err` is the error text Go would give (the status text after the code).
async fn connect_tunnel(s: &mut TcpStream, t: &Target, auth: Option<&str>) -> Result<(), String> {
    let mut req = format!(
        "CONNECT {a} HTTP/1.1\r\nHost: {a}\r\nUser-Agent: Go-http-client/1.1\r\n",
        a = t.authority
    );
    if let Some(a) = auth {
        req.push_str(&format!("Proxy-Authorization: {a}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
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

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

async fn exchange(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
    max_body: usize,
) -> Result<GoResponse, String> {
    let t = parse_target(url)?;
    let proxy = proxy_for(&t)?;
    let mut absolute_form = false;
    let mut stream = match &proxy {
        Some(p) => {
            let mut s = dial(&p.host, p.port)
                .await
                .map_err(|e| format!("proxyconnect tcp: {e}"))?;
            if t.https {
                connect_tunnel(&mut s, &t, p.auth.as_deref()).await?;
            } else {
                absolute_form = true;
            }
            s
        }
        None => dial(&t.host, t.port).await?,
    };
    let _ = stream.set_nodelay(true);
    let io: Box<dyn Io> = if t.https {
        let cfg = TLS
            .clone()
            .ok_or_else(|| "tls: no root certificates".to_string())?;
        let name =
            rustls::pki_types::ServerName::try_from(t.host.clone()).map_err(|e| e.to_string())?;
        let tls = tokio_rustls::TlsConnector::from(cfg)
            .connect(name, stream)
            .await
            .map_err(|e| format!("tls: {e}"))?;
        Box::new(tls)
    } else {
        stream.flush().await.map_err(|e| e.to_string())?;
        Box::new(stream)
    };
    let (mut send, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let target = if absolute_form {
        url.to_string()
    } else {
        t.path_and_query.clone()
    };
    let mut rb = http::Request::builder()
        .method(method)
        .uri(target)
        .header(
            http::header::HOST,
            if (t.https && t.port == 443) || (!t.https && t.port == 80) {
                t.host.clone()
            } else {
                t.authority.clone()
            },
        )
        .header(http::header::USER_AGENT, "Go-http-client/1.1");
    for (k, v) in headers {
        rb = rb.header(*k, *v);
    }
    if let Some(p) = proxy.as_ref().filter(|_| absolute_form)
        && let Some(a) = &p.auth
    {
        rb = rb.header("Proxy-Authorization", a.as_str());
    }
    let req = rb
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| e.to_string())?;
    let res = send.send_request(req).await.map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let collected = Limited::new(res.into_body(), max_body).collect().await;
    let body = match collected {
        Ok(c) => c.to_bytes().to_vec(),
        Err(_) => Vec::new(),
    };
    Ok(GoResponse { status, body })
}

/// `client.Do(req)` with a context deadline: errors as `<Method> "<url>": <reason>`.
pub async fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
    timeout: Duration,
    max_body: usize,
) -> Result<GoResponse, String> {
    let op = {
        let mut c = method.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
            None => String::new(),
        }
    };
    match tokio::time::timeout(timeout, exchange(method, url, headers, body, max_body)).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(format!("{op} {}: {e}", go_quote(url))),
        Err(_) => Err(format!("{op} {}: context deadline exceeded", go_quote(url))),
    }
}

/// Go `strconv.Quote` for the ASCII URLs used here.
fn go_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_proxy_rules() {
        assert!(no_proxy_matches("*", "api.openai.com", 443));
        assert!(no_proxy_matches("openai.com", "api.openai.com", 443));
        assert!(no_proxy_matches(".openai.com", "api.openai.com", 443));
        assert!(!no_proxy_matches("", "api.openai.com", 443));
        assert!(!no_proxy_matches("example.com:80", "example.com", 443));
    }

    #[test]
    fn b64() {
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64(b"a"), "YQ==");
    }

    #[test]
    fn quote() {
        assert_eq!(
            go_quote("https://api.openai.com/v1/chat/completions"),
            "\"https://api.openai.com/v1/chat/completions\""
        );
    }

    #[tokio::test]
    async fn refused_tunnel_reads_like_go() {
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = ln.accept().await.unwrap();
            let _ = read_head(&mut s).await;
            let _ = s
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
        });
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let t = parse_target("https://api.openai.com/v1/chat/completions").unwrap();
        assert_eq!(
            connect_tunnel(&mut s, &t, None).await,
            Err("Bad Gateway".to_string())
        );
    }
}
