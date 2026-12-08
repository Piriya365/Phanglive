//! Shared fixture for the ffmpeg integration tests. Everything lives in a temp dir; the real
//! data folder (`~/Library/Application Support/ผังไลฟ์`) is never touched. No network.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use phang_core::Db;
use phang_media::{LiveEvent, Media, NoHooks, Tunables};
use phang_vault::Vault;
use tokio::sync::broadcast;

pub const FFMPEG: &str = "/opt/homebrew/bin/ffmpeg";
pub const FFPROBE: &str = "/opt/homebrew/bin/ffprobe";
pub const KEY: [u8; 32] = [7; 32];

/// `false` (and a printed reason) when the real ffmpeg is not installed.
pub fn have_ffmpeg() -> bool {
    if Path::new(FFMPEG).is_file() && Path::new(FFPROBE).is_file() {
        true
    } else {
        eprintln!("SKIP: {FFMPEG} / {FFPROBE} not found; ffmpeg integration test not run");
        false
    }
}

/// A short clip: solid colour, 160x120, 25 fps, keyframe every 10 frames, sine (or silent) audio.
pub fn make_clip(path: &Path, color: &str, secs: f64, silent: bool) {
    let audio = if silent {
        "anullsrc=r=44100:cl=stereo".to_string()
    } else {
        format!("sine=f=440:r=44100:d={secs}")
    };
    let st = Command::new(FFMPEG)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c={color}:s=160x120:r=25:d={secs}"))
        .args(["-f", "lavfi", "-i", &audio])
        .args([
            "-t",
            &secs.to_string(),
            "-c:v",
            "libx264",
            "-g",
            "10",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(path)
        .status()
        .unwrap();
    assert!(st.success(), "make clip {color}");
}

pub struct Fixture {
    pub dir: PathBuf,
    pub db: Arc<Db>,
    pub vault: Arc<Vault>,
    pub account: String,
    pub playlist: String,
    pub videos: Vec<String>,
    pub items: Vec<String>,
}

pub fn tunables() -> Tunables {
    Tunables {
        stop_grace: Duration::from_secs(2),
        restart_delay_ms: 300,
        backoff_max_ms: 1000,
        ..Tunables::default()
    }
}

/// Database with one account (`test` target, `copy` mode) and one playlist of `clips`
/// (`(colour, seconds)`), made with the real ffmpeg; durations come from ffprobe.
pub async fn fixture(dir: &Path, clips: &[(&str, f64)], silent: bool) -> Fixture {
    std::fs::create_dir_all(dir.join("clips")).unwrap();
    let db = Arc::new(Db::open(dir.join("phanglive.db")).unwrap());
    db.set_setting("ffmpeg_path", FFMPEG).unwrap();
    let vault = Arc::new(Vault::from_key(&KEY));
    let probe_media = Media::new(
        db.clone(),
        vault.clone(),
        dir,
        Arc::new(NoHooks),
        Tunables::default(),
    );
    let account = "acct1".to_string();
    let playlist = "pl1".to_string();
    let now = phang_core::now_iso();
    {
        let c = db.conn();
        c.execute(
            "INSERT INTO accounts(id,name,playlist_id,encode_mode,target_mode,created_at) VALUES(?,?,?,?,?,?)",
            rusqlite::params![account, "Test Shop", playlist, "copy", "test", now],
        )
        .unwrap();
        c.execute(
            "INSERT INTO playlists(id,name,created_at) VALUES(?,?,?)",
            rusqlite::params![playlist, "ทดสอบ", now],
        )
        .unwrap();
    }
    let mut videos = Vec::new();
    let mut items = Vec::new();
    for (i, (color, secs)) in clips.iter().enumerate() {
        let path = dir.join("clips").join(format!("{color}.mp4"));
        make_clip(&path, color, *secs, silent);
        let pr = probe_media.probe_video(&path).await.unwrap();
        let vid = format!("v{i}");
        let iid = format!("i{i}");
        let c = db.conn();
        c.execute(
            "INSERT INTO videos(id,filename,path,size_bytes,duration_sec,width,height,vcodec,acodec,thumb_path,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            rusqlite::params![vid, format!("{color}.mp4"), path.to_string_lossy(), 1, pr.duration, pr.width, pr.height, pr.vcodec, pr.acodec, "", now],
        )
        .unwrap();
        c.execute(
            "INSERT INTO playlist_items(id,playlist_id,video_id,position) VALUES(?,?,?,?)",
            rusqlite::params![iid, playlist, vid, i as i64],
        )
        .unwrap();
        videos.push(vid);
        items.push(iid);
    }
    Fixture {
        dir: dir.to_path_buf(),
        db,
        vault,
        account,
        playlist,
        videos,
        items,
    }
}

impl Fixture {
    pub fn media(&self, tun: Tunables) -> Media {
        Media::new(
            self.db.clone(),
            self.vault.clone(),
            &self.dir,
            Arc::new(NoHooks),
            tun,
        )
    }

    pub fn set_options(&self, json: &str) {
        self.db
            .conn()
            .execute(
                "INSERT INTO account_options(account_id,json) VALUES(?,?) ON CONFLICT(account_id) DO UPDATE SET json=excluded.json",
                rusqlite::params![self.account, json],
            )
            .unwrap();
    }

    pub fn exec(&self, sql: &str, p: impl rusqlite::Params) {
        self.db.conn().execute(sql, p).unwrap();
    }
}

/// Wait for the first event matching `pred` (panics after `secs`).
pub async fn wait_event(
    rx: &mut broadcast::Receiver<LiveEvent>,
    secs: u64,
    mut pred: impl FnMut(&LiveEvent) -> bool,
    seen: &mut Vec<LiveEvent>,
) -> LiveEvent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for event; seen: {seen:#?}"))
            .expect("event channel");
        seen.push(ev.clone());
        if pred(&ev) {
            return ev;
        }
    }
}

/// Command lines of processes whose arguments contain `needle` (`pgrep -fl`).
pub fn procs_with(needle: &str) -> Vec<String> {
    let out = Command::new("pgrep")
        .arg("-fl")
        .arg(needle)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .filter(|l| !l.contains("pgrep"))
        .collect()
}

/// Poll until no process mentions `needle` (or panic after `secs`).
pub async fn assert_no_procs(needle: &str, secs: u64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let left = procs_with(needle);
        if left.is_empty() {
            return;
        }
        if std::time::Instant::now() > deadline {
            panic!("processes still running for {needle}: {left:#?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Colours of `file` sampled 4× per second (`r`, `g`, `b`, `?`), consecutive repeats collapsed.
pub fn colour_runs(file: &Path) -> Vec<char> {
    let out = Command::new(FFMPEG)
        .args(["-v", "error", "-i"])
        .arg(file)
        .args([
            "-vf",
            "fps=4,scale=1:1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .unwrap();
    let mut runs = Vec::new();
    for px in out.stdout.as_chunks::<3>().0 {
        let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
        let c = if r > 150 && g < 100 && b < 100 {
            'r'
        } else if g > 90 && r < 90 && b < 90 {
            'g'
        } else if b > 150 && r < 100 && g < 100 {
            'b'
        } else {
            '?'
        };
        if runs.last() != Some(&c) {
            runs.push(c);
        }
    }
    runs
}

/// Duration (s) of a media file by ffprobe.
pub fn probe_duration(file: &Path) -> f64 {
    let out = Command::new(FFPROBE)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0)
}

pub fn test_outputs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("test-output"))
        .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}
