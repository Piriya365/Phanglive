//! Smoke test of the integrated engine with the real ffmpeg (phang-media under phang-server):
//! the `phanglive-backend` binary on a temp data folder, driven over HTTP like the UI does.
//!
//! account (target mode `test`, writes an .flv) → import 3 testsrc clips → playlist → POST
//! live → `/api/live` goes `live` and the clip index advances → `kill -9` the push ffmpeg in
//! the middle of a clip → it is restarted and carries on from that clip (no clip is played
//! again) → DELETE live → start again → SIGTERM the server → no ffmpeg left (`pgrep -f <temp
//! dir>`) and every session row is closed.
//!
//! Skipped (with a printed reason) when ffmpeg/ffprobe are missing. Unix only (pgrep/kill).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn find_tool(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// One HTTP/1.1 request with `Connection: close`: (status, JSON body or Null).
fn call(port: u16, method: &str, path: &str, body: &str) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn wait_for<T>(what: &str, limit: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pgrep(pattern: &str) -> Vec<u32> {
    let out = Command::new("pgrep")
        .arg("-f")
        .arg(pattern)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

fn make_clip(ffmpeg: &Path, dst: &Path, pattern: &str) {
    let st = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("{pattern}=size=320x240:rate=15:duration=4"))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=4"])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "15",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(dst)
        .status()
        .unwrap();
    assert!(st.success(), "making {dst:?}");
}

/// Kills the server if the test fails half-way (never leaves an engine running).
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// The push ffmpeg (not the silence watcher, which reads the same list without `-progress`).
fn push_pids(data: &Path) -> Vec<u32> {
    pgrep(&format!("progress pipe:1 .*{}/tmp/", data.display()))
}

fn start_server(data: &Path) -> (Child, u16) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_phanglive-backend"))
        .arg("-data")
        .arg(data)
        .args(["-port", "0"])
        .env_remove("HTTPS_PROXY")
        .env_remove("HTTP_PROXY")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let port = line
        .trim()
        .strip_prefix("LISTEN ")
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("no LISTEN line: {line:?}"));
    (child, port)
}

/// Clip log lines (`เล่นคลิป i/n: …`) and recover lines of a session, in order.
fn session_logs(db: &Path, sid: &str) -> Vec<(String, String)> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut st = c
        .prepare("SELECT stage, message FROM session_logs WHERE session_id=? ORDER BY id")
        .unwrap();
    st.query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn live_item(port: u16) -> Option<Value> {
    let (_, v) = call(port, "GET", "/api/live", "");
    v["items"].as_array().and_then(|a| a.first().cloned())
}

#[test]
fn live_with_real_ffmpeg_recovers_and_shuts_down_clean() {
    let (Some(ffmpeg), Some(_)) = (find_tool("ffmpeg"), find_tool("ffprobe")) else {
        println!("SKIP live_with_real_ffmpeg: ffmpeg/ffprobe not found");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let clips: Vec<PathBuf> = ["testsrc", "smptebars", "rgbtestsrc"]
        .iter()
        .enumerate()
        .map(|(i, pat)| {
            let p = src.join(format!("clip{}.mp4", i + 1));
            make_clip(&ffmpeg, &p, pat);
            p
        })
        .collect();

    let (child, port) = start_server(&data);
    let mut server = Server(child);
    let db = data.join("phanglive.db");

    // account → clips → playlist
    let (st, a) = call(port, "POST", "/api/accounts", r#"{"name":"smoke"}"#);
    assert_eq!(st, 201, "{a}");
    let acct = a["id"].as_str().unwrap().to_string();
    let paths: Vec<String> = clips.iter().map(|p| p.display().to_string()).collect();
    let (st, imp) = call(
        port,
        "POST",
        "/api/videos/import",
        &serde_json::json!({ "paths": paths }).to_string(),
    );
    assert_eq!(st, 200, "{imp}");
    let vids: Vec<String> = imp["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r["id"]
                .as_str()
                .unwrap_or_else(|| panic!("import failed: {r}"))
                .to_string()
        })
        .collect();
    assert_eq!(vids.len(), 3);
    let (st, pl) = call(port, "POST", "/api/playlists", r#"{"name":"smoke list"}"#);
    assert_eq!(st, 201, "{pl}");
    let pid = pl["id"].as_str().unwrap().to_string();
    let (st, v) = call(
        port,
        "POST",
        &format!("/api/playlists/{pid}/items"),
        &serde_json::json!({ "videoIds": vids }).to_string(),
    );
    assert!(st < 300, "{st} {v}");
    let (st, v) = call(
        port,
        "PUT",
        &format!("/api/accounts/{acct}"),
        &serde_json::json!({ "playlistId": pid, "targetMode": "test", "encodeMode": "copy" })
            .to_string(),
    );
    assert_eq!(st, 200, "{v}");

    // live
    let (st, v) = call(port, "POST", &format!("/api/accounts/{acct}/live"), "");
    assert_eq!(st, 201, "{v}");
    let sid = v["sessionId"].as_str().unwrap().to_string();
    wait_for("state live", Duration::from_secs(20), || {
        live_item(port).filter(|i| i["state"] == "live")
    });
    // clip index advances 0 → 1; kill ffmpeg in the middle of clip 2 (index 1)
    wait_for("clip 2 at ≥1.5 s", Duration::from_secs(20), || {
        live_item(port).filter(|i| i["clipIndex"] == 1 && i["clipOffset"].as_f64() >= Some(1.5))
    });
    let push = push_pids(&data);
    assert_eq!(push.len(), 1, "one push ffmpeg: {push:?}");
    let st = Command::new("kill")
        .args(["-9", &push[0].to_string()])
        .status()
        .unwrap();
    assert!(st.success());
    wait_for("recovered", Duration::from_secs(20), || {
        session_logs(&db, &sid)
            .iter()
            .any(|(s, m)| s == "recover" && m.starts_with("ต่อการส่งภาพใหม่แล้ว"))
            .then_some(())
    });
    let new_push = push_pids(&data);
    assert_eq!(new_push.len(), 1, "restarted: {new_push:?}");
    assert_ne!(new_push[0], push[0]);
    // after the restart the playlist carries on: clip 3 next, then the loop to clip 1
    wait_for("clip 1 again (loop 2)", Duration::from_secs(30), || {
        live_item(port).filter(|i| i["clipIndex"] == 0 && i["loops"].as_i64() >= Some(1))
    });
    let logs = session_logs(&db, &sid);
    let clip_lines: Vec<&str> = logs
        .iter()
        .filter(|(s, _)| s == "clip")
        .map(|(_, m)| m.as_str())
        .collect();
    println!("clip sequence: {clip_lines:#?}");
    let recover: Vec<&str> = logs
        .iter()
        .filter(|(s, _)| s == "recover")
        .map(|(_, m)| m.as_str())
        .collect();
    println!("recover log: {recover:#?}");
    let order: Vec<&str> = clip_lines
        .iter()
        .map(|m| m.split(':').next().unwrap_or(""))
        .collect();
    assert_eq!(
        order,
        ["เล่นคลิป 1/3", "เล่นคลิป 2/3", "เล่นคลิป 3/3", "เล่นคลิป 1/3"],
        "every clip once per loop, clip 2 not repeated after the crash: {logs:#?}"
    );
    assert!(clip_lines[3].ends_with("(รอบที่ 2)"), "{clip_lines:?}");

    // stop
    let (st, _) = call(port, "DELETE", &format!("/api/accounts/{acct}/live"), "");
    assert_eq!(st, 204);
    wait_for("live list empty", Duration::from_secs(15), || {
        live_item(port).is_none().then_some(())
    });
    let (st, _) = call(port, "DELETE", &format!("/api/accounts/{acct}/live"), "");
    assert_eq!(st, 409, "NOT_LIVE after stop");
    // only the engine itself (its `-data` argument) may still mention the data folder
    let engine = server.0.id();
    let others = || -> Vec<u32> {
        pgrep(&data.display().to_string())
            .into_iter()
            .filter(|p| *p != engine)
            .collect()
    };
    assert!(others().is_empty(), "no ffmpeg after stop: {:?}", others());

    // start again, then SIGTERM the server while live
    let (st, v) = call(port, "POST", &format!("/api/accounts/{acct}/live"), "");
    assert_eq!(st, 201, "{v}");
    let sid2 = v["sessionId"].as_str().unwrap().to_string();
    wait_for("second live", Duration::from_secs(20), || {
        live_item(port).filter(|i| i["state"] == "live")
    });
    let st = Command::new("kill")
        .args(["-TERM", &server.0.id().to_string()])
        .status()
        .unwrap();
    assert!(st.success());
    let status = wait_for("server exit", Duration::from_secs(30), || {
        server.0.try_wait().unwrap()
    });
    assert!(status.success(), "server exit: {status:?}");
    let left = pgrep(&data.display().to_string());
    assert!(left.is_empty(), "processes left behind: {left:?}");

    let c = rusqlite::Connection::open(&db).unwrap();
    let rows: Vec<(String, String, String, String, i64)> = c
        .prepare("SELECT id, state, ended_at, end_reason, clips_played FROM sessions ORDER BY started_at")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    println!("sessions: {rows:#?}");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1.as_str(), rows[0].3.as_str()),
        (sid.as_str(), "stopped", "manual")
    );
    assert!(
        rows[0].4 >= 4,
        "clips_played counts each clip once: {rows:?}"
    );
    assert_eq!(
        (rows[1].0.as_str(), rows[1].1.as_str(), rows[1].3.as_str()),
        (sid2.as_str(), "stopped", "shutdown")
    );
    assert!(
        rows.iter().all(|r| !r.2.is_empty()),
        "ended_at set: {rows:?}"
    );
    let flv: Vec<_> = std::fs::read_dir(data.join("test-output"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.metadata().is_ok_and(|m| m.len() > 0))
        .collect();
    assert!(!flv.is_empty(), "test output written");
}
