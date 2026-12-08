//! gohttp against local servers only (127.0.0.1): an HTTP origin, an HTTP proxy that refuses
//! CONNECT, and a small SOCKS5 server. Nothing reaches the internet: a refused tunnel never
//! connects anywhere, and SOCKS targets are loopback.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// An HTTP origin that answers every request with its request head as the body.
async fn origin() -> u16 {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = ln.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let Ok(head) = read_head(&mut s).await else {
                    return;
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{head}",
                    head.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

/// An HTTP proxy that refuses every request with `status` and records the request heads.
async fn refusing_proxy(status: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = ln.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = ln.accept().await else {
                return;
            };
            let seen = seen2.clone();
            tokio::spawn(async move {
                if let Ok(h) = read_head(&mut s).await {
                    seen.lock().unwrap().push(h);
                }
                let _ = s
                    .write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes())
                    .await;
            });
        }
    });
    (port, seen)
}

#[derive(Debug, Default, Clone)]
struct SocksSeen {
    methods: Vec<u8>,
    creds: Option<(String, String)>,
    atyp: u8,
    target: String,
}

/// A SOCKS5 server (RFC 1928/1929). `need_auth`: require user/password; `reply`: 0 = connect
/// (to loopback only), else answer this failure code.
async fn socks_server(
    need_auth: Option<(&'static str, &'static str)>,
    reply: u8,
) -> (u16, Arc<Mutex<Vec<SocksSeen>>>) {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = ln.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = ln.accept().await else {
                return;
            };
            let seen = seen2.clone();
            tokio::spawn(async move {
                let mut rec = SocksSeen::default();
                let mut b = [0u8; 2];
                s.read_exact(&mut b).await.unwrap();
                assert_eq!(b[0], 5);
                let mut m = vec![0u8; usize::from(b[1])];
                s.read_exact(&mut m).await.unwrap();
                rec.methods = m.clone();
                if let Some((u, p)) = need_auth {
                    if !m.contains(&2) {
                        s.write_all(&[5, 0xff]).await.unwrap();
                        seen.lock().unwrap().push(rec);
                        return;
                    }
                    s.write_all(&[5, 2]).await.unwrap();
                    let mut v = [0u8; 2];
                    s.read_exact(&mut v).await.unwrap();
                    let mut user = vec![0u8; usize::from(v[1])];
                    s.read_exact(&mut user).await.unwrap();
                    let mut pl = [0u8; 1];
                    s.read_exact(&mut pl).await.unwrap();
                    let mut pass = vec![0u8; usize::from(pl[0])];
                    s.read_exact(&mut pass).await.unwrap();
                    let (user, pass) = (
                        String::from_utf8(user).unwrap(),
                        String::from_utf8(pass).unwrap(),
                    );
                    let ok = user == u && pass == p;
                    rec.creds = Some((user, pass));
                    s.write_all(&[1, if ok { 0 } else { 1 }]).await.unwrap();
                    if !ok {
                        seen.lock().unwrap().push(rec);
                        return;
                    }
                } else {
                    s.write_all(&[5, 0]).await.unwrap();
                }
                let mut h = [0u8; 4];
                s.read_exact(&mut h).await.unwrap();
                rec.atyp = h[3];
                let host = match h[3] {
                    1 => {
                        let mut a = [0u8; 4];
                        s.read_exact(&mut a).await.unwrap();
                        std::net::Ipv4Addr::from(a).to_string()
                    }
                    3 => {
                        let mut l = [0u8; 1];
                        s.read_exact(&mut l).await.unwrap();
                        let mut n = vec![0u8; usize::from(l[0])];
                        s.read_exact(&mut n).await.unwrap();
                        String::from_utf8(n).unwrap()
                    }
                    t => panic!("address type {t}"),
                };
                let mut pb = [0u8; 2];
                s.read_exact(&mut pb).await.unwrap();
                let port = u16::from_be_bytes(pb);
                rec.target = format!("{host}:{port}");
                seen.lock().unwrap().push(rec);
                if reply != 0 {
                    s.write_all(&[5, reply, 0, 1, 0, 0, 0, 0, 0, 0])
                        .await
                        .unwrap();
                    return;
                }
                assert!(host == "localhost" || host == "127.0.0.1", "loopback only");
                let mut up = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    (port, seen)
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

async fn get(u: &str, proxy: ProxyMode<'_>) -> Result<(u16, String), String> {
    let r = send("GET", &url(u), &HeaderMap::new(), Vec::new(), proxy).await?;
    let st = r.status;
    let body = r.read_limited(1 << 20).await;
    Ok((st, String::from_utf8_lossy(&body).into_owned()))
}

#[tokio::test]
async fn direct_request_sends_go_headers() {
    let o = origin().await;
    let (st, head) = get(
        &format!("http://127.0.0.1:{o}/a?b=1"),
        ProxyMode::Environment,
    )
    .await
    .unwrap();
    assert_eq!(st, 200);
    assert!(head.starts_with("GET /a?b=1 HTTP/1.1\r\n"), "{head}");
    assert!(head.contains(&format!("Host: 127.0.0.1:{o}\r\n")), "{head}");
    assert!(
        head.contains("User-Agent: Go-http-client/1.1\r\n"),
        "{head}"
    );
}

#[tokio::test]
async fn refused_tunnel_reads_like_go() {
    let (p, seen) = refusing_proxy("502 Bad Gateway").await;
    let px = format!("http://127.0.0.1:{p}");
    let err = get(
        "https://www.tiktok.com/node-webapp/api/common-app-context",
        ProxyMode::Fixed(&px),
    )
    .await
    .unwrap_err();
    assert_eq!(err, "Bad Gateway");
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0],
        "CONNECT www.tiktok.com:443 HTTP/1.1\r\nHost: www.tiktok.com:443\r\nUser-Agent: Go-http-client/1.1\r\n\r\n"
    );
}

#[tokio::test]
async fn tunnel_sends_proxy_authorization() {
    let (p, seen) = refusing_proxy("407 Proxy Authentication Required").await;
    let px = format!("http://us%40r:p%3Ass@127.0.0.1:{p}");
    let err = get("https://www.tiktok.com/", ProxyMode::Fixed(&px))
        .await
        .unwrap_err();
    assert_eq!(err, "Proxy Authentication Required");
    // base64("us@r:p:ss")
    assert!(
        seen.lock().unwrap()[0].contains("Proxy-Authorization: Basic dXNAcjpwOnNz\r\n"),
        "{:?}",
        seen.lock().unwrap()
    );
}

#[tokio::test]
async fn unreachable_proxy_is_proxyconnect() {
    let err = get(
        "https://www.tiktok.com/",
        ProxyMode::Fixed("http://127.0.0.1:9"),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        "proxyconnect tcp: dial tcp 127.0.0.1:9: connect: connection refused"
    );
}

#[tokio::test]
async fn refused_dial_reads_like_go() {
    let err = get("http://127.0.0.1:9/x", ProxyMode::Environment)
        .await
        .unwrap_err();
    assert_eq!(err, "dial tcp 127.0.0.1:9: connect: connection refused");
}

#[tokio::test]
async fn http_proxy_gets_absolute_form_with_auth() {
    let (p, seen) = refusing_proxy("200 OK").await;
    let px = format!("http://u:p@127.0.0.1:{p}");
    let (st, _) = get("http://127.0.0.1:1/path?q=1", ProxyMode::Fixed(&px))
        .await
        .unwrap();
    assert_eq!(st, 200);
    let head = seen.lock().unwrap()[0].clone();
    assert!(
        head.starts_with("GET http://127.0.0.1:1/path?q=1 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(
        head.contains("Proxy-Authorization: Basic dTpw\r\n"),
        "{head}"
    );
}

#[tokio::test]
async fn socks5_connects_by_name_without_local_dns() {
    let o = origin().await;
    let (sp, seen) = socks_server(None, 0).await;
    let px = format!("socks5://127.0.0.1:{sp}");
    let (st, head) = get(
        &format!("http://localhost:{o}/via-socks"),
        ProxyMode::Fixed(&px),
    )
    .await
    .unwrap();
    assert_eq!(st, 200);
    assert!(head.starts_with("GET /via-socks HTTP/1.1\r\n"), "{head}");
    assert!(head.contains(&format!("Host: localhost:{o}\r\n")), "{head}");
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!(s.methods, vec![0]);
    assert_eq!(s.atyp, 3, "domain name sent to the proxy");
    assert_eq!(s.target, format!("localhost:{o}"));
}

#[tokio::test]
async fn socks5h_with_user_and_password() {
    let o = origin().await;
    let (sp, seen) = socks_server(Some(("shop", "s3cret")), 0).await;
    let px = format!("socks5h://shop:s3cret@127.0.0.1:{sp}");
    let (st, _) = get(&format!("http://127.0.0.1:{o}/x"), ProxyMode::Fixed(&px))
        .await
        .unwrap();
    assert_eq!(st, 200);
    let s = seen.lock().unwrap()[0].clone();
    assert_eq!(s.methods, vec![0, 2]);
    assert_eq!(s.creds, Some(("shop".into(), "s3cret".into())));
    assert_eq!(s.atyp, 1);
    assert_eq!(s.target, format!("127.0.0.1:{o}"));
}

#[tokio::test]
async fn socks5_errors_read_like_go() {
    let (sp, _) = socks_server(None, 5).await;
    let px = format!("socks5://127.0.0.1:{sp}");
    let err = get("https://www.tiktok.com/", ProxyMode::Fixed(&px))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        format!(
            "socks connect tcp 127.0.0.1:{sp}->www.tiktok.com:443: unknown error connection refused"
        )
    );

    let (sp, _) = socks_server(Some(("shop", "right")), 0).await;
    let px = format!("socks5://shop:wrong@127.0.0.1:{sp}");
    let err = get("http://localhost:1/", ProxyMode::Fixed(&px))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        format!(
            "socks connect tcp 127.0.0.1:{sp}->localhost:1: username/password authentication failed"
        )
    );

    let px = format!("socks5://127.0.0.1:{sp}");
    let err = get("http://localhost:1/", ProxyMode::Fixed(&px))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        format!(
            "socks connect tcp 127.0.0.1:{sp}->localhost:1: no acceptable authentication methods"
        )
    );
}

#[test]
fn proxy_urls() {
    let p = parse_proxy_url("socks5://a%40b:c@127.0.0.1").unwrap();
    assert_eq!(p.kind, Kind::Socks5);
    assert_eq!(p.port, 1080);
    assert_eq!(p.user, Some(("a@b".into(), "c".into())));
    assert_eq!(parse_proxy_url("https://proxy.local").unwrap().port, 443);
    assert_eq!(parse_proxy_url("http://[::1]:3128").unwrap().host, "::1");
    assert!(parse_proxy_url("ftp://proxy.local").is_err());
    assert!(proxy_scheme_supported("SOCKS5H"));
    assert!(!proxy_scheme_supported("socks4"));
}

#[test]
fn no_proxy_rules() {
    assert!(no_proxy_matches("*", "api.openai.com", 443));
    assert!(no_proxy_matches("openai.com", "api.openai.com", 443));
    assert!(no_proxy_matches(".openai.com", "api.openai.com", 443));
    assert!(!no_proxy_matches("", "api.openai.com", 443));
    assert!(!no_proxy_matches("example.com:80", "example.com", 443));
}
