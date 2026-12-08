//! Integration with the real ffmpeg (`/opt/homebrew/bin/ffmpeg`; skipped with a reason when
//! missing). Temp dirs only, no network: the account's target mode is `test`, which makes
//! ffmpeg write `<data>/test-output/<time>-<name>.flv` instead of pushing RTMP.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use phang_media::store::{load_session, session_logs};
use phang_media::{LiveEvent, PREPARE_INTERRUPTED, Tunables};

fn clip_changes(seen: &[LiveEvent]) -> Vec<(usize, i64)> {
    seen.iter()
        .filter_map(|e| match e {
            LiveEvent::ClipChanged {
                clip_index,
                loop_number,
                ..
            } => Some((*clip_index, *loop_number)),
            _ => None,
        })
        .collect()
}

fn kill9(pid: u32) {
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGKILL,
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plays_in_order_resumes_after_kill_and_leaves_no_ffmpeg() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 3.0), ("green", 3.0), ("blue", 3.0)], false).await;
    // a pin cue on green at 1 s (fires before the kill; must not fire again in loop 1)
    fx.exec(
        "INSERT INTO pin_cues(id,item_id,product,offset_seconds,duration_seconds,product_id) VALUES('c1',?,'เสื้อ',1,0,'')",
        [&fx.items[1]],
    );
    fx.set_options(r#"{"silenceStop":false}"#);
    let media = fx.media(tunables());
    let mut rx = media.subscribe();
    let mut seen = Vec::new();

    let started = media.start(&fx.account, true).await.unwrap();
    // no cookie + keyword reply on by default → the "no chat" warning, like Go
    assert_eq!(
        started.warnings,
        Some(vec![
            "บัญชีนี้ยังไม่ได้เชื่อม TikTok — ไลฟ์นี้จะไม่มีการอ่านหรือตอบแชท".to_string()
        ])
    );
    let sid = started.session_id.clone();
    // starting again is idempotent
    let again = media.start(&fx.account, true).await.unwrap();
    assert_eq!(again.session_id, sid);
    assert_eq!(again.warnings, None);

    // the playlist file Go writes
    let list = std::fs::read_to_string(dir.join("tmp").join(format!("{sid}.txt"))).unwrap();
    assert_eq!(
        list,
        ["red", "green", "blue"]
            .iter()
            .map(|c| format!(
                "file '{}'\n",
                dir.join("clips").join(format!("{c}.mp4")).display()
            ))
            .collect::<String>()
    );

    // process group + watchdog are up
    let pid = media.ffmpeg_pid(&fx.account).expect("ffmpeg pid");
    let pgid = nix::unistd::getpgid(Some(nix::unistd::Pid::from_raw(pid as i32))).unwrap();
    assert_eq!(
        pgid.as_raw(),
        pid as i32,
        "ffmpeg leads its own process group"
    );
    let watchdog = format!("phang-media-watchdog {} {pid}", std::process::id());
    assert!(!procs_with(&watchdog).is_empty(), "watchdog running");

    wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Live { .. }),
        &mut seen,
    )
    .await;
    wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::ClipChanged { clip_index: 1, .. }),
        &mut seen,
    )
    .await;
    // mid green: kill ffmpeg like a network hang / crash would
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (st, _) = media.status(&fx.account);
        let st = st.unwrap();
        if st.clip_index == 1 && st.clip_offset >= 1.3 {
            assert_eq!(st.state, "live");
            assert_eq!(st.clip_name, "green.mp4");
            assert_eq!(st.clip_count, 3);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "never reached green 1.3 s"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    kill9(pid);
    let ev = wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Restarting { .. }),
        &mut seen,
    )
    .await;
    let LiveEvent::Restarting {
        attempt, delay_ms, ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!((attempt, delay_ms), (1, 300));
    wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Recovered { attempt: 1, .. }),
        &mut seen,
    )
    .await;
    let new_pid = media.ffmpeg_pid(&fx.account).unwrap();
    assert_ne!(new_pid, pid);
    // continue until green of loop 2
    wait_event(
        &mut rx,
        15,
        |e| {
            matches!(
                e,
                LiveEvent::ClipChanged {
                    clip_index: 1,
                    loop_number: 2,
                    ..
                }
            )
        },
        &mut seen,
    )
    .await;
    // wait for green's cue in loop 2, so the counters are easy to state
    wait_event(
        &mut rx,
        5,
        |e| matches!(e, LiveEvent::Pin { .. }),
        &mut seen,
    )
    .await;
    // the resume list (green from its offset, then blue, red, …) is in tmp/
    let resume: Vec<_> = std::fs::read_dir(dir.join("tmp"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("{sid}-r")))
        .collect();
    assert_eq!(resume.len(), 1, "{resume:?}");
    let rtext = std::fs::read_to_string(dir.join("tmp").join(&resume[0])).unwrap();
    let mut lines = rtext.lines();
    assert!(lines.next().unwrap().ends_with("green.mp4'"));
    assert!(lines.next().unwrap().starts_with("inpoint 1."));
    assert!(lines.next().unwrap().ends_with("blue.mp4'"));
    assert!(lines.next().unwrap().ends_with("red.mp4'"));

    media.stop_and_wait(&fx.account).await.unwrap();
    wait_event(
        &mut rx,
        5,
        |e| matches!(e, LiveEvent::Ended { .. }),
        &mut seen,
    )
    .await;

    // clip order: every (clip, loop) exactly once, in playlist order, nothing replayed
    let order = clip_changes(&seen);
    assert_eq!(
        order,
        vec![(0, 1), (1, 1), (2, 1), (0, 2), (1, 2)],
        "{seen:#?}"
    );

    // session row, as Go writes it
    let row = load_session(&fx.db, &sid).unwrap();
    assert_eq!(row.state, "stopped");
    assert_eq!(row.end_reason, "manual");
    assert_eq!(row.clips_played, 5);
    assert_eq!(row.pins_fired, 2); // green loop 1 (once, not again after resume) + green loop 2
    assert_eq!(row.account_name, "Test Shop");
    assert_eq!(row.playlist_name, "ทดสอบ");
    assert!(!row.ended_at.is_empty());
    let logs = session_logs(&fx.db, &sid).unwrap();
    let msgs: Vec<String> = logs
        .iter()
        .map(|l| format!("{}/{} {}", l.0, l.1, l.2))
        .collect();
    let expect_prefix = [
        "info/prepare เตรียมเพลย์ลิสต์ \"ทดสอบ\" 3 คลิป · โหมด ส่งต่อไฟล์ตรง (copy) · ปลายทาง ไฟล์ทดสอบ ",
        "info/live ส่งภาพขึ้นไลฟ์แล้ว",
        "info/clip เล่นคลิป 1/3: red.mp4 (รอบที่ 1)",
        "info/clip เล่นคลิป 2/3: green.mp4 (รอบที่ 1)",
        "pin/pin ถึงเวลาปักหมุดสินค้า: เสื้อ",
        "warn/recover ffmpeg หยุดเอง: signal: killed",
        "info/recover ต่อการส่งภาพใหม่แล้ว (ครั้งที่ 1)",
        "info/clip เล่นคลิป 3/3: blue.mp4 (รอบที่ 1)",
        "info/clip เล่นคลิป 1/3: red.mp4 (รอบที่ 2)",
        "info/clip เล่นคลิป 2/3: green.mp4 (รอบที่ 2)",
    ];
    for (i, want) in expect_prefix.iter().enumerate() {
        assert!(
            msgs[i].starts_with(want),
            "log {i}: {:?} !~ {want:?}\n{msgs:#?}",
            msgs[i]
        );
    }
    assert!(
        msgs[5].ends_with(" — จะลองต่อใหม่ครั้งที่ 1/8 ใน 0 วินาที"),
        "{}",
        msgs[5]
    );
    assert!(
        msgs.last().unwrap().starts_with("info/end ปิดไลฟ์โดยผู้ใช้"),
        "{msgs:#?}"
    );

    // the output file plays; after the restart (-y overwrites, as in Go) it starts with the
    // rest of green, then blue, red, green — not red again
    let outs = test_outputs(&dir);
    assert_eq!(outs.len(), 1, "{outs:?}");
    let name = outs[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with("-test_shop.flv"), "{name}");
    assert!(probe_duration(&outs[0]) > 5.0);
    let runs = colour_runs(&outs[0]);
    let runs: String = runs.into_iter().filter(|c| *c != '?').collect();
    assert!(runs.starts_with("gbrg"), "colour runs {runs}");

    // nothing left: list files removed, no ffmpeg / watchdog
    assert!(!dir.join("tmp").join(format!("{sid}.txt")).exists());
    assert!(!dir.join("tmp").join(&resume[0]).exists());
    assert_no_procs(&dir.to_string_lossy(), 5).await;
    assert_no_procs(&watchdog, 5).await;
    assert_no_procs(
        &format!("phang-media-watchdog {} {new_pid}", std::process::id()),
        5,
    )
    .await;
    assert_eq!(media.active_count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silence_stop_ends_the_live() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 2.0)], true).await;
    let media = fx.media(Tunables {
        silence_stop_seconds: 1,
        ..tunables()
    });
    let mut rx = media.subscribe();
    let mut seen = Vec::new();
    let sid = media.start(&fx.account, true).await.unwrap().session_id;
    let ev = wait_event(
        &mut rx,
        20,
        |e| matches!(e, LiveEvent::Ended { .. }),
        &mut seen,
    )
    .await;
    assert!(
        matches!(ev, LiveEvent::Ended { ref reason, .. } if reason == "silence"),
        "{ev:?}"
    );
    let row = load_session(&fx.db, &sid).unwrap();
    assert_eq!(
        (row.state.as_str(), row.end_reason.as_str()),
        ("stopped", "silence")
    );
    let logs = session_logs(&fx.db, &sid).unwrap();
    assert!(
        logs.iter().any(|l| l.0 == "warn"
            && l.1 == "silence"
            && l.2 == "เสียงเงียบนาน 1 วินาที — ปิดไลฟ์อัตโนมัติ"),
        "{logs:#?}"
    );
    assert_eq!(logs.last().unwrap().2, "ปิดไลฟ์เพราะเสียงเงียบนาน");
    assert_no_procs(&dir.to_string_lossy(), 5).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_stop_then_auto_restart() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 2.0), ("blue", 2.0)], false).await;
    fx.set_options(r#"{"silenceStop":false}"#);
    fx.exec(
        "UPDATE accounts SET auto_stop_seconds=2, auto_restart_seconds=1 WHERE id=?",
        [&fx.account],
    );
    let media = fx.media(tunables());
    let mut rx = media.subscribe();
    let mut seen = Vec::new();
    let first = media.start(&fx.account, true).await.unwrap().session_id;
    let ev = wait_event(
        &mut rx,
        15,
        |e| matches!(e, LiveEvent::Ended { .. }),
        &mut seen,
    )
    .await;
    assert!(matches!(ev, LiveEvent::Ended { ref reason, .. } if reason == "auto_stop"));
    wait_event(
        &mut rx,
        5,
        |e| matches!(e, LiveEvent::AutoRestartScheduled { .. }),
        &mut seen,
    )
    .await;
    let (st, next) = media.status(&fx.account);
    assert!(st.is_none());
    assert!(next.ends_with('Z') && next.len() == 20, "{next}");
    let ev = wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Started { .. }),
        &mut seen,
    )
    .await;
    let LiveEvent::Started { session_id, .. } = ev else {
        unreachable!()
    };
    assert_ne!(session_id, first);
    assert_eq!(media.status(&fx.account).1, "");
    let logs = session_logs(&fx.db, &first).unwrap();
    let msgs: Vec<&str> = logs.iter().map(|l| l.2.as_str()).collect();
    assert!(msgs.contains(&"ตั้งปิดไลฟ์อัตโนมัติเมื่อครบ 2 วินาที"), "{msgs:#?}");
    assert!(msgs.contains(&"ปิดไลฟ์อัตโนมัติเมื่อครบเวลา"), "{msgs:#?}");
    assert_eq!(*msgs.last().unwrap(), "จะเปิดไลฟ์รอบใหม่ใน 1 วินาที");
    // a manual stop also cancels the loop
    media.stop_and_wait(&fx.account).await.unwrap();
    assert_eq!(media.status(&fx.account), (None, String::new()));
    assert_eq!(
        load_session(&fx.db, &session_id).unwrap().end_reason,
        "manual"
    );
    assert_no_procs(&dir.to_string_lossy(), 5).await;
}

/// A fake ffmpeg that prints its arguments (with the stream key) to stderr and fails: the
/// supervisor must back off, give up after `max_restarts`, and never store the raw key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_loop_gives_up_and_masks_the_key() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 1.0)], false).await;
    let fake = dir.join("fake-ffmpeg");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho \"Error opening output $*\" >&2\nexit 1\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    fx.db
        .set_setting("ffmpeg_path", &fake.to_string_lossy())
        .unwrap();
    let key = "live_123456789_SECRETKEY";
    let enc = fx.vault.seal(key);
    fx.exec(
        "UPDATE accounts SET target_mode='rtmp', rtmp_url='rtmp://push.example/live/', stream_key_enc=? WHERE id=?",
        [&enc, &fx.account],
    );
    fx.set_options(r#"{"silenceStop":false}"#);
    let media = fx.media(Tunables {
        max_restarts: 3,
        restart_delay_ms: 100,
        backoff_max_ms: 250,
        ..tunables()
    });
    let mut rx = media.subscribe();
    let mut seen = Vec::new();
    let t0 = std::time::Instant::now();
    let sid = media.start(&fx.account, true).await.unwrap().session_id;
    let ev = wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Ended { .. }),
        &mut seen,
    )
    .await;
    let elapsed = t0.elapsed();
    let LiveEvent::Ended { reason, label, .. } = ev else {
        unreachable!()
    };
    assert_eq!(reason, "error");
    let delays: Vec<u64> = seen
        .iter()
        .filter_map(|e| match e {
            LiveEvent::Restarting { delay_ms, .. } => Some(*delay_ms),
            _ => None,
        })
        .collect();
    assert_eq!(delays, vec![100, 200, 250]);
    assert!(elapsed >= Duration::from_millis(550), "{elapsed:?}");
    assert!(
        label.starts_with("ไลฟ์หยุดเพราะเกิดข้อผิดพลาด · ลองต่อใหม่ครบ 3 ครั้งแล้วยังหยุดอีก · ffmpeg หยุดเอง: exit status 1 — Error opening output "),
        "{label}"
    );
    assert!(
        label.contains("rtmp://push.example/live/liv•••KEY"),
        "{label}"
    );
    let row = load_session(&fx.db, &sid).unwrap();
    assert_eq!(
        (row.state.as_str(), row.end_reason.as_str()),
        ("error", "error")
    );
    let logs = session_logs(&fx.db, &sid).unwrap();
    let warns: Vec<&str> = logs
        .iter()
        .filter(|l| l.1 == "recover" && l.0 == "warn")
        .map(|l| l.2.as_str())
        .collect();
    assert_eq!(warns.len(), 3);
    assert!(
        warns[0].contains(" (หยุดก่อนเริ่มส่งภาพได้) — จะลองต่อใหม่ครั้งที่ 1/3 ใน 0 วินาที"),
        "{}",
        warns[0]
    );
    // the raw key is nowhere in the database
    let c = fx.db.conn();
    for (table, col) in [
        ("session_logs", "message"),
        ("audit", "detail"),
        ("sessions", "end_reason"),
    ] {
        let n: i64 = c
            .query_row(
                &format!("SELECT count(*) FROM {table} WHERE {col} LIKE ?"),
                [format!("%{key}%")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0, "{table}.{col} leaks the stream key");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_thumb_and_prepare_like_go() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 2.0)], false).await;
    let media = fx.media(tunables());
    let src = dir.join("clips/red.mp4");
    let pr = media.probe_video(&src).await.unwrap();
    assert_eq!(
        (pr.width, pr.height, pr.vcodec.as_str(), pr.acodec.as_str()),
        (160, 120, "h264", "aac")
    );
    assert!((pr.duration - 2.0).abs() < 0.1, "{}", pr.duration);
    assert!(media.probe_video(Path::new("/nope.mp4")).await.is_err());

    let thumb = dir.join("thumbs/v0.jpg");
    std::fs::create_dir_all(thumb.parent().unwrap()).unwrap();
    media.make_thumb(&src, &thumb, pr.duration).await.unwrap();
    let tp = media.probe_video(&thumb).await.unwrap();
    assert_eq!((tp.width, tp.vcodec.as_str()), (540, "mjpeg"));
    assert!(
        tp.height % 2 == 0 && (404..=406).contains(&tp.height),
        "{}",
        tp.height
    );

    // prepare: re-encode into library/<vid>-prepared-<unix>.mp4 and update the row
    let mut rx = media.subscribe();
    let mut seen = Vec::new();
    assert_eq!(
        media.prepare_video(&fx.videos[0]).await.unwrap(),
        "preparing"
    );
    let ev = wait_event(
        &mut rx,
        30,
        |e| matches!(e, LiveEvent::PrepareFinished { .. }),
        &mut seen,
    )
    .await;
    assert!(
        matches!(ev, LiveEvent::PrepareFinished { ok: true, .. }),
        "{ev:?}"
    );
    let (path, state, w, acodec): (String, String, i64, String) = fx
        .db
        .conn()
        .query_row(
            "SELECT path,prepare_state,width,acodec FROM videos WHERE id=?",
            [&fx.videos[0]],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(state, "done");
    assert_eq!((w, acodec.as_str()), (160, "aac"));
    let lib = dir.join("library").to_string_lossy().into_owned();
    assert!(
        path.starts_with(&lib) && path.contains("v0-prepared-") && path.ends_with(".mp4"),
        "{path}"
    );
    assert!(src.exists(), "a source outside library/ is kept, like Go");
    assert_eq!(
        media.prepare_video("nope").await.unwrap_err().code,
        "VIDEO_NOT_FOUND"
    );
}

/// App closing in the middle of a preparation (a historic bug): the prepare ffmpeg (stuck on
/// a FIFO that never delivers) and the live's ffmpeg + silence watcher are all gone after
/// `stop_all`, and the video row is not left in `preparing`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_all_kills_live_silence_watch_and_prepare() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    let fx = fixture(&dir, &[("red", 3.0)], false).await;
    let media = fx.media(tunables());
    let mut rx = media.subscribe();
    let mut seen = Vec::new();
    let sid = media.start(&fx.account, true).await.unwrap().session_id;
    wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Live { .. }),
        &mut seen,
    )
    .await;
    // silence watcher (default option on) runs next to the push
    let list = dir.join("tmp").join(format!("{sid}.txt"));
    let ps = procs_with(&list.to_string_lossy());
    assert!(ps.iter().any(|p| p.contains("silencedetect")), "{ps:#?}");

    let fifo = dir.join("clips/stuck.mp4");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    fx.exec(
        "INSERT INTO videos(id,filename,path,created_at) VALUES('vstuck','stuck.mp4',?,'x')",
        [fifo.to_string_lossy()],
    );
    media.prepare_video("vstuck").await.unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while procs_with("vstuck-prepared-").is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "prepare ffmpeg never started"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let t0 = std::time::Instant::now();
    media.stop_all().await;
    assert!(t0.elapsed() < Duration::from_secs(8));
    assert_no_procs(&dir.to_string_lossy(), 3).await;
    let (state, err): (String, String) = fx
        .db
        .conn()
        .query_row(
            "SELECT prepare_state,prepare_error FROM videos WHERE id='vstuck'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (state.as_str(), err.as_str()),
        ("error", PREPARE_INTERRUPTED)
    );
    let row = load_session(&fx.db, &sid).unwrap();
    assert_eq!(
        (row.state.as_str(), row.end_reason.as_str()),
        ("stopped", "shutdown")
    );
    // no new lives after shutdown
    assert_eq!(
        media.start(&fx.account, true).await.unwrap_err().code,
        "SHUTTING_DOWN"
    );
    let left: Vec<_> = std::fs::read_dir(dir.join("library"))
        .map(|r| r.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "partial prepare output left: {left:?}");
}

/// The app process dies abruptly (SIGKILL: no Drop, no stop_all). The watchdog must take the
/// ffmpeg group down within a couple of seconds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_orphan_ffmpeg_when_the_app_is_killed() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    // build the fixture here, then let a child copy of this test binary run the live
    drop(fixture(&dir, &[("red", 3.0), ("blue", 3.0)], false).await);
    let exe = std::env::current_exe().unwrap();
    let mut child = std::process::Command::new(exe)
        .args([
            "--ignored",
            "--exact",
            "child_app_mode",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("PHANG_MEDIA_CHILD_DIR", &dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .unwrap();
    use std::io::BufRead;
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        line.clear();
        if out.read_line(&mut line).unwrap() == 0 {
            panic!("child exited before it was ready");
        }
        if line.contains("CHILD READY") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "child never got ready"
        );
    }
    let needle = dir.to_string_lossy().into_owned();
    assert!(!procs_with(&needle).is_empty(), "child's ffmpeg is running");
    child.kill().unwrap(); // SIGKILL
    child.wait().unwrap();
    assert_no_procs(&needle, 4).await;
    assert_no_procs(&format!("phang-media-watchdog {}", child.id()), 2).await;
}

/// Runs only as the child of `no_orphan_ffmpeg_when_the_app_is_killed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn child_app_mode() {
    let Some(dir) = std::env::var_os("PHANG_MEDIA_CHILD_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let db = std::sync::Arc::new(phang_core::Db::open(dir.join("phanglive.db")).unwrap());
    let media = phang_media::Media::new(
        db,
        std::sync::Arc::new(phang_vault::Vault::from_key(&KEY)),
        &dir,
        std::sync::Arc::new(phang_media::NoHooks),
        tunables(),
    );
    let mut rx = media.subscribe();
    media.start("acct1", true).await.unwrap();
    let mut seen = Vec::new();
    wait_event(
        &mut rx,
        10,
        |e| matches!(e, LiveEvent::Live { .. }),
        &mut seen,
    )
    .await;
    println!("CHILD READY");
    tokio::time::sleep(Duration::from_secs(60)).await;
}
