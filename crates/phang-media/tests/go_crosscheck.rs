//! Cross-check against the Go engine: both engines run on the same temp data folder with
//! `ffmpeg_path` pointing at a fake ffmpeg (and ffprobe next to it) that only records its
//! argv. Every command line (probe, thumbnail, prepare, live push in each encode/target mode,
//! silence watcher) must be identical after normalising the random session id and the time
//! stamps. No network, no real data folder; skipped (with the reason) without `go`.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use phang_core::Db;
use phang_media::{Media, NoHooks, Tunables};
use phang_vault::Vault;

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
        .unwrap_or(false)
}

fn go_binary() -> Option<PathBuf> {
    if !on_path("go") {
        eprintln!("SKIP: `go` not on PATH, Go cross-check not run");
        return None;
    }
    let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("phang-media-go");
    std::fs::create_dir_all(&out_dir).unwrap();
    let bin = out_dir.join("go-backend");
    let out = Command::new("go")
        .args(["build", "-mod=readonly", "-buildvcs=false", "-o"])
        .arg(&bin)
        .arg(".")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../backend"))
        .env("GOPROXY", "off")
        .env("GOFLAGS", "")
        .output()
        .unwrap();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("GOPROXY=off") || err.contains("module lookup disabled") {
            eprintln!("SKIP: Go modules not cached (offline build failed): {err}");
            return None;
        }
        panic!("go build failed:\n{err}");
    }
    Some(bin)
}

struct GoEngine {
    child: Child,
    port: u16,
}

impl GoEngine {
    fn start(bin: &Path, data: &Path) -> GoEngine {
        let mut child = Command::new(bin)
            .arg("-data")
            .arg(data)
            .args(["-port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim()
            .strip_prefix("LISTEN ")
            .expect("LISTEN line")
            .parse()
            .unwrap();
        GoEngine { child, port }
    }

    fn req(&self, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let status = resp[9..12].parse().unwrap();
        let body = resp.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
        (status, body.to_owned())
    }
}

impl Drop for GoEngine {
    fn drop(&mut self) {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(self.child.id() as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fake ffmpeg / ffprobe: append `ARGV <name>`, one argument per line, `END`, to `log`. The
/// fake ffmpeg then reads stdin until it is closed (Go and Rust send "q" and close it to stop a
/// live); the fake ffprobe prints a fixed probe result.
fn write_fakes(dir: &Path, log: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    // one file per invocation, renamed into place when complete (fakes run concurrently)
    std::fs::create_dir_all(log).unwrap();
    let rec = format!(
        "d='{}'\n{{ echo \"ARGV $(basename \"$0\")\"; for a in \"$@\"; do printf '%s\\n' \"$a\"; done; echo END; }} > \"$d/.$$\"\nmv \"$d/.$$\" \"$d/$$.log\"\n",
        log.display()
    );
    let ffmpeg = format!("#!/bin/sh\n{rec}cat >/dev/null\nexit 0\n");
    let ffprobe = format!(
        "#!/bin/sh\n{rec}echo '{{\"streams\":[{{\"codec_type\":\"video\",\"codec_name\":\"h264\",\"width\":160,\"height\":120}},{{\"codec_type\":\"audio\",\"codec_name\":\"aac\"}}],\"format\":{{\"duration\":\"3.000000\"}}}}'\n"
    );
    for (name, body) in [("ffmpeg", ffmpeg), ("ffprobe", ffprobe)] {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Recorded invocations `(tool, argv)`, sorted (concurrent fakes have no reliable order).
fn read_log(log: &Path) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(log).unwrap().filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".log") {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let mut cur: Option<(String, Vec<String>)> = None;
        for line in text.lines() {
            if let Some(name) = line.strip_prefix("ARGV ") {
                cur = Some((name.to_owned(), Vec::new()));
            } else if line == "END" {
                out.extend(cur.take());
            } else if let Some(c) = cur.as_mut() {
                c.1.push(line.to_owned());
            }
        }
    }
    out.sort();
    out
}

fn clear_log(log: &Path) {
    std::fs::remove_dir_all(log).unwrap();
    std::fs::create_dir_all(log).unwrap();
}

/// Replace what is random or time-dependent: the session id of list files, the time stamp of
/// test-output file names, the unix time of prepared files.
fn normalize(args: &[String], data: &Path) -> Vec<String> {
    let data = data.to_string_lossy().into_owned();
    args.iter()
        .map(|a| {
            let mut a = a.replace(&data, "<DATA>");
            if let Some(rest) = a.strip_prefix("<DATA>/tmp/")
                && rest.len() == 28
                && rest.ends_with(".txt")
            {
                a = "<DATA>/tmp/<SID>.txt".into();
            }
            if let Some(rest) = a.strip_prefix("<DATA>/test-output/")
                && rest.len() > 16
            {
                a = format!("<DATA>/test-output/<TIME>{}", &rest[15..]);
            }
            if let Some(i) = a.find("-prepared-") {
                a = format!("{}-prepared-<UNIX>.mp4", &a[..i]);
            }
            a
        })
        .collect()
}

async fn wait_until(mut f: impl FnMut() -> bool, what: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Mode {
    name: &'static str,
    encode: &'static str,
    target: &'static str,
    overlay: bool,
}

const MODES: [Mode; 5] = [
    Mode {
        name: "copy→file",
        encode: "copy",
        target: "test",
        overlay: false,
    },
    Mode {
        name: "encode→file",
        encode: "encode",
        target: "test",
        overlay: false,
    },
    Mode {
        name: "copy→rtmp",
        encode: "copy",
        target: "rtmp",
        overlay: false,
    },
    Mode {
        name: "encode→rtmp",
        encode: "encode",
        target: "rtmp",
        overlay: false,
    },
    Mode {
        name: "copy+overlay→rtmp",
        encode: "copy",
        target: "rtmp",
        overlay: true,
    },
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_command_lines_as_go() {
    let Some(go) = go_binary() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let fake = tmp.path().join("fake");
    let log = tmp.path().join("argv");
    write_fakes(&fake, &log);
    // fixture: the clip files only need to exist (the fakes never read them)
    let clips = tmp.path().join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    for c in ["a.mp4", "it's b.mp4"] {
        std::fs::write(clips.join(c), b"x").unwrap();
    }
    let overlay = tmp.path().join("logo.png");
    std::fs::write(&overlay, b"png").unwrap();

    let db = Arc::new(Db::open(data.join("phanglive.db")).unwrap());
    db.set_setting("ffmpeg_path", &fake.join("ffmpeg").to_string_lossy())
        .unwrap();
    // Go creates vault.key on start; start it once first so both use the same key.
    drop(GoEngine::start(&go, &data));
    let vault = Arc::new(Vault::load_or_create(&data).unwrap());
    let key = "live_0123456789_secret";
    {
        let c = db.conn();
        c.execute(
            "INSERT INTO accounts(id,name,playlist_id,rtmp_url,stream_key_enc,created_at) VALUES('acct','Shop One','pl',' rtmp://push.example/live/ ',?,'x')",
            [vault.seal(key)],
        )
        .unwrap();
        c.execute(
            "INSERT INTO playlists(id,name,created_at) VALUES('pl','PL','x')",
            [],
        )
        .unwrap();
    }

    let go_eng = GoEngine::start(&go, &data);
    // ---- import through Go: ffprobe + thumbnail command lines
    let paths: Vec<String> = ["a.mp4", "it's b.mp4"]
        .iter()
        .map(|c| clips.join(c).to_string_lossy().into_owned())
        .collect();
    let (st, body) = go_eng.req(
        "POST",
        "/api/videos/import",
        &serde_json::json!({"paths": paths, "copy": false}).to_string(),
    );
    assert_eq!(st, 200, "{body}");
    let res: serde_json::Value = serde_json::from_str(&body).unwrap();
    let vids: Vec<String> = res["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().expect("imported").to_owned())
        .collect();
    {
        let c = db.conn();
        for (i, v) in vids.iter().enumerate() {
            c.execute(
                "INSERT INTO playlist_items(id,playlist_id,video_id,position) VALUES(?,'pl',?,?)",
                rusqlite::params![format!("it{i}"), v, i as i64],
            )
            .unwrap();
        }
    }
    let go_import = read_log(&log);
    clear_log(&log);

    let media = Media::new(
        db.clone(),
        vault.clone(),
        &data,
        Arc::new(NoHooks),
        Tunables::default(),
    );
    for (p, v) in paths.iter().zip(&vids) {
        let pr = media.probe_video(Path::new(p)).await.unwrap();
        assert_eq!(
            (pr.width, pr.vcodec.as_str(), pr.duration),
            (160, "h264", 3.0)
        );
        media
            .make_thumb(
                Path::new(p),
                &data.join("thumbs").join(format!("{v}.jpg")),
                pr.duration,
            )
            .await
            .unwrap();
    }
    let rust_import = read_log(&log);
    clear_log(&log);
    assert_eq!(go_import.len(), 4, "{go_import:#?}");
    assert_eq!(
        go_import
            .iter()
            .map(|x| (x.0.clone(), normalize(&x.1, &data)))
            .collect::<Vec<_>>(),
        rust_import
            .iter()
            .map(|x| (x.0.clone(), normalize(&x.1, &data)))
            .collect::<Vec<_>>(),
        "probe/thumbnail command lines differ"
    );

    // ---- live push in every encode/target mode (+ the silence watcher)
    for m in &MODES {
        let ov_json = if m.overlay {
            serde_json::json!({"overlay": {"path": overlay.to_string_lossy(), "pos": "bl", "scale": 30, "opacity": 45}})
        } else {
            serde_json::json!({})
        };
        {
            let c = db.conn();
            c.execute(
                "UPDATE accounts SET encode_mode=?, target_mode=? WHERE id='acct'",
                [m.encode, m.target],
            )
            .unwrap();
            c.execute(
                "INSERT INTO account_options(account_id,json) VALUES('acct',?) ON CONFLICT(account_id) DO UPDATE SET json=excluded.json",
                [ov_json.to_string()],
            )
            .unwrap();
        }
        // Go
        let (st, body) = go_eng.req("POST", "/api/accounts/acct/live", "");
        assert_eq!(st, 201, "{}: {body}", m.name);
        let go_start: serde_json::Value = serde_json::from_str(&body).unwrap();
        wait_until(|| read_log(&log).len() >= 2, "Go push + silence").await;
        let (st, _) = go_eng.req("DELETE", "/api/accounts/acct/live", "");
        assert_eq!(st, 204);
        wait_until(
            || {
                go_eng
                    .req("GET", "/api/live", "")
                    .1
                    .contains("\"items\":[]")
            },
            "Go live ended",
        )
        .await;
        let go_runs = read_log(&log);
        clear_log(&log);
        // Rust
        let started = media.start("acct", true).await.unwrap();
        let ok = tokio::time::timeout(Duration::from_secs(10), async {
            while read_log(&log).len() < 2 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            ok.is_ok(),
            "Rust push + silence: {:?}",
            std::fs::read_to_string(&log)
        );
        media.stop_and_wait("acct").await.unwrap();
        let rust_runs = read_log(&log);
        clear_log(&log);

        let go_n: Vec<_> = go_runs.iter().map(|x| normalize(&x.1, &data)).collect();
        let rust_n: Vec<_> = rust_runs.iter().map(|x| normalize(&x.1, &data)).collect();
        assert_eq!(
            go_n, rust_n,
            "{}: push/silence command lines differ",
            m.name
        );
        assert_eq!(go_n.len(), 2, "{}", m.name);
        let push = go_n
            .iter()
            .find(|a| a.iter().any(|x| x == "pipe:1"))
            .expect("push command");
        if m.target == "rtmp" {
            assert_eq!(
                push.last().unwrap(),
                &format!("rtmp://push.example/live/{key}")
            );
        }
        if m.overlay {
            assert!(push.iter().any(|a| a == "-filter_complex"), "{}", m.name);
        }
        // the start answers agree too (warnings)
        assert_eq!(
            serde_json::to_value(&started.warnings).unwrap(),
            go_start["warnings"],
            "{}",
            m.name
        );
        // and the session rows are written the same way
        let rows: Vec<(String, String, String, String, String)> = {
            let c = db.conn();
            let mut s = c
                .prepare("SELECT account_name,playlist_id,playlist_name,state,end_reason FROM sessions ORDER BY rowid DESC LIMIT 2")
                .unwrap();
            s.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
        };
        assert_eq!(rows[0], rows[1], "{}: session rows differ", m.name);
        let logs: Vec<Vec<(String, String, String)>> = {
            let c = db.conn();
            let sids: Vec<String> = c
                .prepare("SELECT id FROM sessions ORDER BY rowid DESC LIMIT 2")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            drop(c);
            sids.iter()
                .map(|s| {
                    phang_media::store::session_logs(&db, s)
                        .unwrap()
                        .into_iter()
                        .map(|(l, st, msg)| {
                            // file names carry the start time
                            let msg = match msg.find("ไฟล์ทดสอบ ") {
                                Some(i) => msg[..i].to_owned(),
                                None => msg,
                            };
                            (l, st, msg)
                        })
                        .collect()
                })
                .collect()
        };
        assert_eq!(logs[0], logs[1], "{}: session logs differ", m.name);
    }

    // ---- prepare (re-encode) of the first clip
    let (st, body) = go_eng.req("POST", &format!("/api/videos/{}/prepare", vids[0]), "");
    assert_eq!(st, 202, "{body}");
    wait_until(
        || {
            db.conn()
                .query_row(
                    "SELECT prepare_state FROM videos WHERE id=?",
                    [&vids[0]],
                    |r| r.get::<_, String>(0),
                )
                .unwrap()
                == "done"
        },
        "Go prepare done",
    )
    .await;
    let go_prep = read_log(&log);
    clear_log(&log);
    db.conn()
        .execute(
            "UPDATE videos SET path=?, prepare_state='' WHERE id=?",
            [&paths[0], &vids[0]],
        )
        .unwrap();
    let mut rx = media.subscribe();
    assert_eq!(media.prepare_video(&vids[0]).await.unwrap(), "preparing");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(phang_media::LiveEvent::PrepareFinished { ok, .. }) = rx.recv().await {
                assert!(ok);
                break;
            }
        }
    })
    .await
    .unwrap();
    let rust_prep = read_log(&log);
    let n = |v: &Vec<(String, Vec<String>)>| {
        v.iter()
            .map(|x| (x.0.clone(), normalize(&x.1, &data)))
            .collect::<Vec<_>>()
    };
    assert_eq!(n(&go_prep), n(&rust_prep), "prepare command lines differ");
    assert_eq!(go_prep.len(), 2); // ffmpeg re-encode + ffprobe of the result
    drop(go_eng);
    media.stop_all().await;
}
