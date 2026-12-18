//! End-to-end checks against a real server on 127.0.0.1 with a temporary data folder (no
//! network beyond loopback, never the user's real data).

use std::sync::Arc;

use phang_server::app::App;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Server {
    port: u16,
    app: Arc<App>,
    dir: tempfile::TempDir,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

async fn start() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_string_lossy().into_owned();
    let db = phang_core::Db::open(dir.path().join("phanglive.db")).unwrap();
    let vault = phang_vault::Vault::load_or_create(dir.path()).unwrap();
    let cookie = phang_vault::CookieClient::new().unwrap();
    let app = App::new(
        db,
        data,
        String::new(),
        vault,
        cookie,
        phang_media::Tunables::default(),
        tokio::runtime::Handle::current(),
    );
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = ln.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(phang_server::server::serve(ln, Arc::clone(&app), async {
        let _ = rx.await;
    }));
    Server {
        port,
        app,
        dir,
        stop: Some(tx),
        task,
    }
}

impl Server {
    async fn shutdown(mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }
}

/// (status, headers text, body)
async fn call(
    port: u16,
    method: &str,
    path: &str,
    host: &str,
    body: &str,
) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, head.to_lowercase(), body.to_string())
}

fn local(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

#[tokio::test(flavor = "multi_thread")]
async fn health_guard_and_mux() {
    let s = start().await;
    let h = local(s.port);
    let (st, head, body) = call(s.port, "GET", "/api/health", &h, "").await;
    assert_eq!(st, 200);
    assert!(head.contains("content-type: application/json; charset=utf-8"));
    assert!(body.starts_with("{\"ok\":true,\"version\":"));
    assert!(body.ends_with("}\n"));

    let (st, _, body) = call(s.port, "GET", "/api/health", "evil.example", "").await;
    assert_eq!((st, body.as_str()), (403, "forbidden\n"));

    let (st, _, body) = call(s.port, "GET", "/api/nope", &h, "").await;
    assert_eq!((st, body.as_str()), (404, "404 page not found\n"));

    // No UI: no catch-all, so a known path with the wrong method is a 405.
    let (st, head, _) = call(s.port, "PATCH", "/api/health", &h, "").await;
    assert_eq!(st, 405);
    assert!(head.contains("allow: get, head"));

    // Comments download of a live that never existed.
    let (st, _, body) = call(s.port, "GET", "/api/live/nope/comments", &h, "").await;
    assert_eq!(st, 404);
    assert!(body.contains("SESSION_NOT_FOUND"), "{body}");

    // Not clean: redirected like Go's mux.
    let (st, head, _) = call(s.port, "GET", "/api//health", &h, "").await;
    assert_eq!(st, 301);
    assert!(head.contains("location: /api/health"));
    s.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_and_bodies() {
    let s = start().await;
    let h = local(s.port);
    let (st, _, body) = call(
        s.port,
        "POST",
        "/api/accounts",
        &h,
        r#"{"name":" ร้าน <A> "}"#,
    )
    .await;
    assert_eq!(st, 201);
    assert!(
        body.contains("\"name\":\"ร้าน \\u003cA\\u003e\""),
        "Go escapes < and > in JSON: {body}"
    );
    let id = body.split("\"id\":\"").nth(1).unwrap()[..24].to_string();

    let (st, _, body) = call(s.port, "PUT", &format!("/api/accounts/{id}"), &h, "{bad").await;
    assert_eq!(st, 400);
    assert_eq!(
        body,
        "{\"error\":{\"code\":\"INVALID_REQUEST\",\"message\":\"ข้อมูลไม่ถูกต้อง\"}}\n"
    );

    // Trailing data after the first object is ignored (Go's json.Decoder).
    let (st, _, body) = call(
        s.port,
        "PUT",
        &format!("/api/accounts/{id}"),
        &h,
        r#"{"Title":"ค่ำ","autoStopSeconds":59} trailing"#,
    )
    .await;
    assert_eq!(st, 400, "{body}");
    assert!(body.contains("INVALID_LIVE_SETTINGS"));

    let (st, _, body) = call(s.port, "GET", "/api/accounts/nope", &h, "").await;
    assert_eq!(st, 404);
    assert!(body.contains("ACCOUNT_NOT_FOUND"));

    let (st, _, body) = call(s.port, "GET", "/api/accounts", &h, "").await;
    assert_eq!(st, 200);
    assert!(
        body.contains("\"live\":null,\"nextRestartAt\":\"\",\"clipCount\":0,\"playlistName\":\"\"")
    );
    s.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn live_start_with_unusable_ffmpeg_records_the_error() {
    let s = start().await;
    let h = local(s.port);
    let dir = s.dir.path().to_path_buf();
    // A clip, a playlist, a test-mode account and an ffmpeg that cannot run.
    std::fs::write(dir.join("clip.mp4"), b"not really a video").unwrap();
    let fake = dir.join("ffmpeg");
    std::fs::write(&fake, b"#!/bin/sh\n").unwrap();
    let clip = dir.join("clip.mp4").to_string_lossy().into_owned();
    {
        let c = rusqlite::Connection::open(dir.join("phanglive.db")).unwrap();
        c.execute_batch(&format!(
            "INSERT INTO videos(id,filename,path,created_at) VALUES('v1','clip.mp4','{clip}','2026-01-01T00:00:00Z');
             INSERT INTO playlists(id,name,created_at) VALUES('p1','pl','2026-01-01T00:00:00Z');
             INSERT INTO playlist_items(id,playlist_id,video_id,position) VALUES('i1','p1','v1',1);
             INSERT INTO accounts(id,name,playlist_id,target_mode,created_at) VALUES('a1','ร้าน','p1','test','2026-01-01T00:00:00Z');
             INSERT INTO settings(key,value) VALUES('ffmpeg_path','{}');",
            fake.to_string_lossy()
        ))
        .unwrap();
    }
    let (st, _, body) = call(s.port, "POST", "/api/accounts/a1/live", &h, "").await;
    assert_eq!(st, 400, "{body}");
    assert!(body.contains("FFMPEG_START_FAILED"));
    let (_, _, body) = call(s.port, "GET", "/api/sessions", &h, "").await;
    assert!(body.contains("\"state\":\"error\""), "{body}");
    let c = rusqlite::Connection::open(dir.join("phanglive.db")).unwrap();
    let msg: String = c
        .query_row(
            "SELECT message FROM session_logs WHERE stage='end'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        msg.ends_with("permission denied"),
        "Go's exec error text expected: {msg}"
    );
    let (st, _, body) = call(s.port, "DELETE", "/api/accounts/a1/live", &h, "").await;
    assert_eq!(st, 409);
    assert!(body.contains("NOT_LIVE"));
    s.shutdown().await;
}

/// Only a call from the Electron helper says that the live's own account has a window open; the
/// desktop app asks with `via=hub`, for the shared account's windows.
#[tokio::test(flavor = "multi_thread")]
async fn asking_for_the_hub_is_no_sign_of_an_own_window() {
    let s = start().await;
    let h = local(s.port);
    // Signed in, and without an @name, so the room is not looked up on TikTok.
    rusqlite::Connection::open(s.dir.path().join("phanglive.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO accounts(id,name,cookie_enc,created_at) VALUES('a1','ร้าน','x','2026-01-01T00:00:00Z');",
        )
        .unwrap();
    s.app.open_room("s1", &s.app.load_account("a1").unwrap());

    let (st, _, body) = call(s.port, "GET", "/api/keeper/state?via=hub", &h, "").await;
    assert_eq!(st, 200);
    assert!(body.contains("\"sessionId\":\"s1\""), "{body}");
    let (_, _, body) = call(s.port, "GET", "/api/live/s1/room", &h, "").await;
    assert!(body.contains("\"keeperSeen\":\"\""), "{body}");

    let (st, _, _) = call(s.port, "GET", "/api/keeper/state", &h, "").await;
    assert_eq!(st, 200);
    let (_, _, body) = call(s.port, "GET", "/api/live/s1/room", &h, "").await;
    assert!(body.contains("\"keeperSeen\":\"2"), "{body}");
    s.app.close_room("s1");
    s.shutdown().await;
}
