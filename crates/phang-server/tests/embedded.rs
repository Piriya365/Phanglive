//! The engine started in-process (`server::start`, what the desktop app uses): binds a free
//! port on 127.0.0.1, answers in-process calls and real loopback HTTP the same way, keeps the
//! Host guard, and shuts down (stop all, checkpoint) when asked, after which the port is closed.

use std::io::{Read, Write};
use std::net::TcpStream;

use phang_server::server::{self, Config};
use serde_json::Value;

fn http_get(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_call_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let engine = server::start(Config {
        data_dir: data.to_string_lossy().into_owned(),
        web_dir: String::new(),
        port: 0,
    })
    .await
    .unwrap();
    assert_ne!(engine.port, 0);
    assert!(data.join("phanglive.db").is_file());

    let (status, body) = engine.call("GET", "/api/health", None).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["ok"], Value::Bool(true));

    // Same answer over the socket.
    let port = engine.port;
    let raw = tokio::task::spawn_blocking(move || http_get(port, "/api/health"))
        .await
        .unwrap();
    assert!(raw.starts_with("HTTP/1.1 200"), "{raw}");
    assert!(
        raw.ends_with(&String::from_utf8_lossy(&body).into_owned()),
        "{raw}"
    );

    // Keeper endpoints the desktop hub loop uses.
    let (status, body) = engine.call("GET", "/api/keeper/state", None).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["hub"], Value::Array(vec![]));
    let (status, _) = engine
        .call(
            "POST",
            "/api/keeper/chat",
            Some(br#"{"sessionId":"nope","via":"hub","messages":[]}"#.to_vec()),
        )
        .await;
    assert_eq!(status, 404);

    engine.shutdown().await;
    engine.shutdown().await; // second call is a no-op
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}
