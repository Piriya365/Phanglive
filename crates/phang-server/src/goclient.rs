//! The AI and Telegram calls' HTTP client: [`phang_vault::gohttp`] (Go's `http.Transport`
//! habits — proxy from `HTTPS_PROXY` / `HTTP_PROXY` / `NO_PROXY` or a fixed proxy URL, schemes
//! http / https / socks5 / socks5h, `CONNECT` for HTTPS) with Go's `*url.Error` texts
//! (`Post "<url>": Bad Gateway` when the proxy refuses the tunnel). The cookie calls of the
//! vault use the same client, so per-account proxies get SOCKS5 too.

use std::time::Duration;

use http::{HeaderMap, HeaderName, HeaderValue};
use phang_vault::gohttp::{self, ProxyMode};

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

/// `client.Do(req)` with a context deadline and the environment's proxy: errors as
/// `<Method> "<url>": <reason>`.
pub async fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
    timeout: Duration,
    max_body: usize,
) -> Result<GoResponse, String> {
    request_via(method, url, headers, body, timeout, max_body, None).await
}

/// [`request`] through a fixed proxy (`Some("socks5://…")`, Go `http.ProxyURL`) or the
/// environment's (`None`).
pub async fn request_via(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
    timeout: Duration,
    max_body: usize,
    proxy: Option<&str>,
) -> Result<GoResponse, String> {
    let op = {
        let mut c = method.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
            None => String::new(),
        }
    };
    let fail = |e: &str| format!("{op} {}: {e}", gohttp::go_quote(url));
    let u = url::Url::parse(url).map_err(|_| fail("invalid URL"))?;
    let mut h = HeaderMap::new();
    for (k, v) in headers {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| fail("invalid header"))?;
        let val = HeaderValue::from_str(v).map_err(|_| {
            fail(&format!(
                "net/http: invalid header field value for {}",
                gohttp::go_quote(k)
            ))
        })?;
        h.append(name, val);
    }
    let mode = proxy.map_or(ProxyMode::Environment, ProxyMode::Fixed);
    let exchange = async {
        let res = gohttp::send(method, &u, &h, body, mode).await?;
        let status = res.status;
        let body = res.read_limited(max_body).await;
        Ok::<_, String>(GoResponse { status, body })
    };
    match tokio::time::timeout(timeout, exchange).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(fail(&e)),
        Err(_) => Err(fail("context deadline exceeded")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    /// A loopback HTTP origin that echoes the request line.
    async fn origin() -> u16 {
        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = ln.accept().await {
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut b = [0u8; 1];
                    while !buf.ends_with(b"\r\n\r\n") {
                        if s.read(&mut b).await.unwrap_or(0) == 0 {
                            return;
                        }
                        buf.push(b[0]);
                    }
                    let line = String::from_utf8_lossy(&buf)
                        .lines()
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let _ = s
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{line}",
                                line.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        port
    }

    /// A one-connection SOCKS5 server (no auth, or user/password) that connects to loopback and
    /// records the requested target; `reply` != 0 refuses with that code.
    async fn socks5(
        auth: Option<(&'static str, &'static str)>,
        reply: u8,
    ) -> (u16, tokio::task::JoinHandle<String>) {
        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ln.local_addr().unwrap().port();
        let h = tokio::spawn(async move {
            let (mut s, _) = ln.accept().await.unwrap();
            let mut b = [0u8; 2];
            s.read_exact(&mut b).await.unwrap();
            let mut m = vec![0u8; usize::from(b[1])];
            s.read_exact(&mut m).await.unwrap();
            if let Some((u, p)) = auth {
                assert!(m.contains(&2));
                s.write_all(&[5, 2]).await.unwrap();
                let mut v = [0u8; 2];
                s.read_exact(&mut v).await.unwrap();
                let mut user = vec![0u8; usize::from(v[1])];
                s.read_exact(&mut user).await.unwrap();
                let mut l = [0u8; 1];
                s.read_exact(&mut l).await.unwrap();
                let mut pass = vec![0u8; usize::from(l[0])];
                s.read_exact(&mut pass).await.unwrap();
                assert_eq!(
                    (user.as_slice(), pass.as_slice()),
                    (u.as_bytes(), p.as_bytes())
                );
                s.write_all(&[1, 0]).await.unwrap();
            } else {
                s.write_all(&[5, 0]).await.unwrap();
            }
            let mut h = [0u8; 5];
            s.read_exact(&mut h).await.unwrap();
            assert_eq!(h[3], 3, "host name, resolved by the proxy");
            let mut name = vec![0u8; usize::from(h[4])];
            s.read_exact(&mut name).await.unwrap();
            let mut pb = [0u8; 2];
            s.read_exact(&mut pb).await.unwrap();
            let target = format!(
                "{}:{}",
                String::from_utf8_lossy(&name),
                u16::from_be_bytes(pb)
            );
            if reply != 0 {
                s.write_all(&[5, reply, 0, 1, 0, 0, 0, 0, 0, 0])
                    .await
                    .unwrap();
                return target;
            }
            assert_eq!(&name, b"localhost", "loopback only");
            let mut up = TcpStream::connect(("127.0.0.1", u16::from_be_bytes(pb)))
                .await
                .unwrap();
            s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            target
        });
        (port, h)
    }

    #[tokio::test]
    async fn socks5_proxy_carries_the_request() {
        let o = origin().await;
        let (sp, seen) = socks5(Some(("shop", "pw")), 0).await;
        let px = format!("socks5://shop:pw@127.0.0.1:{sp}");
        let res = request_via(
            "POST",
            &format!("http://localhost:{o}/bot/sendMessage"),
            &[("Content-Type", "application/x-www-form-urlencoded")],
            b"a=1".to_vec(),
            Duration::from_secs(5),
            1024,
            Some(&px),
        )
        .await
        .unwrap();
        assert_eq!(res.status, 200);
        assert_eq!(res.body, b"POST /bot/sendMessage HTTP/1.1");
        assert_eq!(seen.await.unwrap(), format!("localhost:{o}"));
    }

    #[tokio::test]
    async fn socks5_refusal_reads_like_go() {
        let (sp, _) = socks5(None, 1).await;
        let px = format!("socks5h://127.0.0.1:{sp}");
        let err = request_via(
            "POST",
            "https://api.openai.com/v1/chat/completions",
            &[],
            Vec::new(),
            Duration::from_secs(5),
            1024,
            Some(&px),
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            format!(
                "Post \"https://api.openai.com/v1/chat/completions\": socks connect tcp 127.0.0.1:{sp}->api.openai.com:443: unknown error general SOCKS server failure"
            )
        );
    }

    #[tokio::test]
    async fn refused_tunnel_reads_like_go() {
        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ln.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = ln.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
        });
        let px = format!("http://127.0.0.1:{port}");
        let err = request_via(
            "POST",
            "https://api.openai.com/v1/chat/completions",
            &[],
            Vec::new(),
            Duration::from_secs(5),
            1024,
            Some(&px),
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            "Post \"https://api.openai.com/v1/chat/completions\": Bad Gateway"
        );
    }
}
