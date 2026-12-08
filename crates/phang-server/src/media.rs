//! What the server needs from ffmpeg/ffprobe and the stream supervisor ([`MediaBackend`]), and
//! [`GoCompatMedia`], a temporary implementation until the `phang-media` crate plugs in.
//!
//! Every method is blocking and is called from a blocking thread (`spawn_blocking`), like the Go
//! code it replaces (`exec.Command(...).Run()`), except [`PushEvents`] callbacks, which the
//! backend may call from any thread.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::Clip;

/// `media.StillArgs`: still frames 540 px wide, JPEG quality 3.
pub const THUMB_WIDTH: u32 = 540;
pub const THUMB_QUALITY: u32 = 3;
/// Values from MECHANICS.md used by the push and prepare commands (stream.go constants).
pub const AUDIO_BITRATE: &str = "128k";
pub const ENCODE_PRESET: &str = "veryfast";
pub const ENCODE_VIDEO_KBPS: u32 = 4500;
pub const ENCODE_MAXRATE_KBPS: u32 = 6000;
pub const ENCODE_BUFSIZE_KBPS: u32 = 9000;
pub const GOP_FRAMES: u32 = 60;
/// `stopGraceSeconds`: after "q" on stdin, ffmpeg is killed if still running.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// ffprobe / thumbnail time limit (`context.WithTimeout(…, 30*time.Second)`).
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(30);

/// `ffmpegCandidates`.
pub const FFMPEG_CANDIDATES: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];

/// Go `probe`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub vcodec: String,
    pub acodec: String,
}

/// Go `overlayOpt` (the part of the account options the push needs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayOpt {
    pub path: String,
    pub pos: String,
    pub scale: i64,
    pub opacity: i64,
}

/// One push to start (Go `liveSession` fields the supervisor needs).
#[derive(Debug, Clone)]
pub struct PushSpec {
    pub session_id: String,
    pub account_id: String,
    pub bin: String,
    pub args: Vec<String>,
    /// The concat list the silence watcher reads too.
    pub list_path: String,
    pub clips: Vec<Clip>,
    /// Start the silence watcher (`opts.SilenceStop`) — only after the first spawn succeeded.
    pub silence_stop: bool,
}

/// Where a push is (Go `Status` reads these from `liveSession`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PushStatus {
    /// "starting" until ffmpeg reports progress, then "live".
    pub state: String,
    pub clip_index: usize,
    pub clip_offset: f64,
    pub loops: i64,
    pub pinned: String,
}

/// What the supervisor reports back; the server writes the database, rooms, Telegram, audit.
pub trait PushEvents: Send + Sync {
    /// Go `m.logf(sid, level, stage, …)` (session_logs row).
    fn log(&self, session_id: &str, level: &str, stage: &str, message: &str);
    /// First progress: `UPDATE sessions SET state='live'` + log "ส่งภาพขึ้นไลฟ์แล้ว".
    fn went_live(&self, session_id: &str);
    /// `UPDATE sessions SET clips_played=?`.
    fn clips_played(&self, session_id: &str, n: i64);
    /// `UPDATE sessions SET pins_fired=?`.
    fn pins_fired(&self, session_id: &str, n: i64);
    /// A cue fired (or its auto-unpin): queue a pin/unpin for the live helper page when the
    /// account has auto-pin on (`enqueuePin` + `options(...).AutoPin`).
    fn pin(&self, session_id: &str, account_id: &str, op: &str, product_id: &str);
    /// The push ended for good (`finish(ls, reason, detail)`): reason is "manual", "auto_stop",
    /// "silence", "shutdown" or "error".
    fn finished(&self, session_id: &str, reason: &str, detail: &str);
}

/// A running push.
pub trait PushHandle: Send + Sync {
    /// Go `stopSession(ls, reason)`: first reason wins; "q" on stdin, kill after the grace time;
    /// the supervisor then calls `finished(reason, "")`.
    fn stop(&self, reason: &str);
    fn status(&self) -> PushStatus;
    /// The ffmpeg process has exited (used by StopAll to wait up to 5 s).
    fn exited(&self) -> bool;
}

/// Everything ffmpeg/ffprobe the HTTP engine uses.
pub trait MediaBackend: Send + Sync {
    /// Go `findTool(name, override)`: the override when it is an existing non-directory file,
    /// else `$PATH`, else the Homebrew/system folders; "" when not found.
    fn find_tool(&self, name: &str, override_path: &str) -> String;
    /// Go `probeVideo` with a known ffprobe path.
    fn probe(&self, ffprobe: &str, path: &str) -> Result<Probe, String>;
    /// Go `makeThumb` with a known ffmpeg path.
    fn make_thumb(&self, ffmpeg: &str, src: &str, dst: &str, duration: f64) -> Result<(), String>;
    /// The encode of `hPrepareVideo` (blocking). `Err` carries ffmpeg's combined output.
    fn prepare(&self, ffmpeg: &str, src: &str, dst: &str) -> Result<(), String>;
    /// Go `buildPushArgs`.
    fn push_args(
        &self,
        list_path: &str,
        target: &str,
        encode_mode: &str,
        to_file: bool,
        overlay: Option<&OverlayOpt>,
    ) -> Vec<String>;
    /// Go `spawn` (first start) + the supervision that follows (`wait`, restarts, progress, pin
    /// cues, silence watcher). `Err` is Go's text of the start error, e.g.
    /// `fork/exec fake-tools/ffmpeg: permission denied`.
    fn start_push(
        &self,
        spec: PushSpec,
        events: Arc<dyn PushEvents>,
    ) -> Result<Arc<dyn PushHandle>, String>;
    /// First line of `ffmpeg -version` ("" on failure) for the diagnostics export.
    fn ffmpeg_version(&self, ffmpeg: &str) -> String;
}

// ---------------------------------------------------------------- Go-compatible errors

/// Go's text for an errno (darwin `syscall` error table, the ones exec can produce).
pub fn errno_text(e: &std::io::Error) -> String {
    let known = match e.raw_os_error() {
        Some(1) => Some("operation not permitted"),
        Some(2) => Some("no such file or directory"),
        Some(7) => Some("argument list too long"),
        Some(8) => Some("exec format error"),
        Some(12) => Some("cannot allocate memory"),
        Some(13) => Some("permission denied"),
        Some(20) => Some("not a directory"),
        Some(21) => Some("is a directory"),
        Some(26) => Some("text file busy"),
        Some(62) => Some("too many levels of symbolic links"),
        Some(63) => Some("file name too long"),
        _ => None,
    };
    if let Some(k) = known {
        return k.to_string();
    }
    let s = e.to_string();
    let s = s.split(" (os error").next().unwrap_or(&s).to_string();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

/// Go `exec.Cmd.Start` error: `fork/exec <path>: <errno>`.
pub fn start_error(bin: &str, e: &std::io::Error) -> String {
    format!("fork/exec {bin}: {}", errno_text(e))
}

/// Go `*exec.ExitError` text: `exit status N` or `signal: <name>`.
pub fn exit_text(st: &ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    if let Some(code) = st.code() {
        return format!("exit status {code}");
    }
    let sig = st.signal().unwrap_or(0);
    let name = match sig {
        1 => "hangup".to_string(),
        2 => "interrupt".to_string(),
        3 => "quit".to_string(),
        6 => "abort trap".to_string(),
        9 => "killed".to_string(),
        10 => "bus error".to_string(),
        11 => "segmentation fault".to_string(),
        13 => "broken pipe".to_string(),
        15 => "terminated".to_string(),
        n => format!("signal {n}"),
    };
    format!("signal: {name}")
}

// ---------------------------------------------------------------- pure helpers from Go

/// Go `overlayFilter`.
pub fn overlay_filter(o: &OverlayOpt) -> String {
    let scale = if (5..=100).contains(&o.scale) {
        o.scale
    } else {
        20
    };
    let op = if (10..=100).contains(&o.opacity) {
        o.opacity
    } else {
        100
    };
    let pos = match o.pos.as_str() {
        "tl" => "x=24:y=24",
        "tr" => "x=main_w-overlay_w-24:y=24",
        "bl" => "x=24:y=main_h-overlay_h-24",
        "br" => "x=main_w-overlay_w-24:y=main_h-overlay_h-24",
        "center" => "x=(main_w-overlay_w)/2:y=(main_h-overlay_h)/2",
        _ => "x=main_w-overlay_w-24:y=24",
    };
    format!(
        "[1:v][0:v]scale2ref=w=main_w*{scale}/100:h=ow/mdar[ovs][base];[ovs]format=rgba,colorchannelmixer=aa={:.2}[ov];[base][ov]overlay={pos}:shortest=1[v]",
        op as f64 / 100.0
    )
}

/// Go `buildPushArgs`.
pub fn build_push_args(
    list_path: &str,
    target: &str,
    encode_mode: &str,
    to_file: bool,
    ov: Option<&OverlayOpt>,
) -> Vec<String> {
    let mut a: Vec<String> = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "warning",
        "-progress",
        "pipe:1",
        "-re",
        "-stream_loop",
        "-1",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        list_path,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if encode_mode == "encode" {
        if let Some(o) = ov {
            a.extend([
                "-loop".to_string(),
                "1".to_string(),
                "-i".to_string(),
                o.path.clone(),
                "-filter_complex".to_string(),
                overlay_filter(o),
                "-map".to_string(),
                "[v]".to_string(),
                "-map".to_string(),
                "0:a:0?".to_string(),
            ]);
        } else {
            a.extend(["-map", "0:v:0", "-map", "0:a:0?"].map(String::from));
        }
        a.extend([
            "-c:v".to_string(),
            "libx264".to_string(),
            "-preset".to_string(),
            ENCODE_PRESET.to_string(),
            "-b:v".to_string(),
            format!("{ENCODE_VIDEO_KBPS}k"),
            "-maxrate".to_string(),
            format!("{ENCODE_MAXRATE_KBPS}k"),
            "-bufsize".to_string(),
            format!("{ENCODE_BUFSIZE_KBPS}k"),
            "-pix_fmt".to_string(),
            "yuv420p".to_string(),
            "-g".to_string(),
            GOP_FRAMES.to_string(),
            "-c:a".to_string(),
            "aac".to_string(),
            "-b:a".to_string(),
            AUDIO_BITRATE.to_string(),
        ]);
    } else {
        a.extend(["-c", "copy"].map(String::from));
    }
    if to_file {
        a.push("-y".to_string());
    }
    a.extend(["-f".to_string(), "flv".to_string(), target.to_string()]);
    a
}

/// The `hPrepareVideo` arguments.
pub fn prepare_args(src: &str, dst: &str) -> Vec<String> {
    let mut a: Vec<String> = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-y",
        "-i",
        src,
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-c:v",
        "libx264",
        "-preset",
        ENCODE_PRESET,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.extend([
        "-b:v".to_string(),
        format!("{ENCODE_VIDEO_KBPS}k"),
        "-maxrate".to_string(),
        format!("{ENCODE_MAXRATE_KBPS}k"),
        "-bufsize".to_string(),
        format!("{ENCODE_BUFSIZE_KBPS}k"),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-g".to_string(),
        GOP_FRAMES.to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        AUDIO_BITRATE.to_string(),
        "-ar".to_string(),
        "44100".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        dst.to_string(),
    ]);
    a
}

// ---------------------------------------------------------------- temporary implementation

/// Runs the real ffmpeg/ffprobe for probing, thumbnails and clip preparation exactly like Go,
/// and starts a push, but supervises it only minimally: no restart/backoff, no clip/pin-cue
/// tracking and no silence watcher (that is `phang-media`'s job). A push that ends by itself is
/// finished as an error.
#[derive(Debug, Default)]
pub struct GoCompatMedia;

fn is_exec_file(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Run a command with a time limit; returns (status, stdout+stderr as requested).
fn run_limited(
    mut cmd: Command,
    capture_stdout: bool,
    combined: bool,
    limit: Option<Duration>,
) -> Result<(ExitStatus, Vec<u8>), std::io::Error> {
    cmd.stdin(Stdio::null());
    cmd.stdout(if capture_stdout || combined {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    cmd.stderr(if combined {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let mut child = cmd.spawn()?;
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut readers = Vec::new();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let out = Arc::clone(&out);
        readers.push(std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => out
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&buf[..n]),
                }
            }
        }));
    }
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if limit.is_some_and(|l| start.elapsed() >= l) {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    for r in readers {
        let _ = r.join();
    }
    let data = std::mem::take(&mut *out.lock().unwrap_or_else(|e| e.into_inner()));
    Ok((status, data))
}

impl MediaBackend for GoCompatMedia {
    fn find_tool(&self, name: &str, override_path: &str) -> String {
        if !override_path.is_empty() && std::fs::metadata(override_path).is_ok_and(|m| !m.is_dir())
        {
            return override_path.to_string();
        }
        // exec.LookPath: absolute $PATH entries only (Go refuses results relative to ".").
        if let Some(path) = std::env::var_os("PATH") {
            for d in std::env::split_paths(&path) {
                if !d.is_absolute() {
                    continue;
                }
                let p = d.join(name);
                if is_exec_file(&p) {
                    return crate::gopath::clean(&p.to_string_lossy());
                }
            }
        }
        for d in FFMPEG_CANDIDATES {
            let p = format!("{d}/{name}");
            if std::fs::metadata(&p).is_ok_and(|m| !m.is_dir()) {
                return p;
            }
        }
        String::new()
    }

    fn probe(&self, ffprobe: &str, path: &str) -> Result<Probe, String> {
        let mut cmd = Command::new(ffprobe);
        cmd.args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            path,
        ]);
        let (st, out) = run_limited(cmd, true, false, Some(TOOL_TIMEOUT))
            .map_err(|e| start_error(ffprobe, &e))?;
        if !st.success() {
            return Err(exit_text(&st));
        }
        let doc: serde_json::Value = serde_json::from_slice(&out).map_err(|e| e.to_string())?;
        let mut p = Probe {
            duration: doc
                .pointer("/format/duration")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0),
            ..Probe::default()
        };
        if let Some(streams) = doc.get("streams").and_then(|v| v.as_array()) {
            for s in streams {
                let ty = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
                let name = s.get("codec_name").and_then(|v| v.as_str()).unwrap_or("");
                match ty {
                    "video" if p.vcodec.is_empty() => {
                        p.vcodec = name.to_string();
                        p.width = s.get("width").and_then(|v| v.as_i64()).unwrap_or(0);
                        p.height = s.get("height").and_then(|v| v.as_i64()).unwrap_or(0);
                    }
                    "audio" if p.acodec.is_empty() => p.acodec = name.to_string(),
                    _ => {}
                }
            }
        }
        Ok(p)
    }

    fn make_thumb(&self, ffmpeg: &str, src: &str, dst: &str, duration: f64) -> Result<(), String> {
        let at = if duration > 0.0 && duration < 1.0 {
            "0.0"
        } else {
            "0.5"
        };
        let mut cmd = Command::new(ffmpeg);
        cmd.args([
            "-v",
            "error",
            "-y",
            "-ss",
            at,
            "-i",
            src,
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={THUMB_WIDTH}:-2"),
            "-q:v",
            &THUMB_QUALITY.to_string(),
            dst,
        ]);
        let (st, _) = run_limited(cmd, false, false, Some(TOOL_TIMEOUT))
            .map_err(|e| start_error(ffmpeg, &e))?;
        if st.success() {
            Ok(())
        } else {
            Err(exit_text(&st))
        }
    }

    fn prepare(&self, ffmpeg: &str, src: &str, dst: &str) -> Result<(), String> {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(prepare_args(src, dst));
        match run_limited(cmd, false, true, None) {
            Err(_) => Err(String::new()), // Go: CombinedOutput returns no output on a start error
            Ok((st, out)) if st.success() => {
                let _ = out;
                Ok(())
            }
            Ok((_, out)) => Err(String::from_utf8_lossy(&out).into_owned()),
        }
    }

    fn push_args(
        &self,
        list_path: &str,
        target: &str,
        encode_mode: &str,
        to_file: bool,
        overlay: Option<&OverlayOpt>,
    ) -> Vec<String> {
        build_push_args(list_path, target, encode_mode, to_file, overlay)
    }

    fn start_push(
        &self,
        spec: PushSpec,
        events: Arc<dyn PushEvents>,
    ) -> Result<Arc<dyn PushHandle>, String> {
        let mut cmd = Command::new(&spec.bin);
        cmd.args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| start_error(&spec.bin, &e))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let h = Arc::new(TempPush {
            sid: spec.session_id.clone(),
            child: Arc::new(Mutex::new(Some(child))),
            st: Mutex::new(TempState {
                status: PushStatus {
                    state: "starting".into(),
                    ..PushStatus::default()
                },
                stop_reason: String::new(),
                exited: false,
                tail: Vec::new(),
            }),
        });
        if let Some(err) = stderr {
            let h2 = Arc::clone(&h);
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    let mut st = h2.st.lock().unwrap_or_else(|e| e.into_inner());
                    st.tail.push(line);
                    if st.tail.len() > 20 {
                        st.tail.remove(0);
                    }
                }
            });
        }
        if let Some(out) = stdout {
            let h2 = Arc::clone(&h);
            let ev = Arc::clone(&events);
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if !line.starts_with("out_time_us=") {
                        continue;
                    }
                    let mut st = h2.st.lock().unwrap_or_else(|e| e.into_inner());
                    if st.status.state == "starting" {
                        st.status.state = "live".into();
                        drop(st);
                        ev.went_live(&h2.sid);
                    }
                }
            });
        }
        let h2 = Arc::clone(&h);
        std::thread::spawn(move || {
            let started = Instant::now();
            let status = loop {
                let mut guard = h2.child.lock().unwrap_or_else(|e| e.into_inner());
                match guard.as_mut().map(Child::try_wait) {
                    Some(Ok(Some(st))) => break Some(st),
                    Some(Ok(None)) => {}
                    _ => break None,
                }
                drop(guard);
                std::thread::sleep(Duration::from_millis(100));
            };
            let (reason, tail) = {
                let mut st = h2.st.lock().unwrap_or_else(|e| e.into_inner());
                st.exited = true;
                (st.stop_reason.clone(), st.tail.join(" | "))
            };
            let _ = started;
            if !reason.is_empty() {
                events.finished(&h2.sid, &reason, "");
                return;
            }
            let mut msg = "ffmpeg หยุดเอง".to_string();
            if let Some(st) = status
                && !st.success()
            {
                msg.push_str(": ");
                msg.push_str(&exit_text(&st));
            }
            if !tail.is_empty() {
                msg.push_str(" — ");
                msg.push_str(&phang_core::text::truncate_runes(&tail, 400));
            }
            events.finished(&h2.sid, "error", &msg);
        });
        Ok(h)
    }

    fn ffmpeg_version(&self, ffmpeg: &str) -> String {
        let mut cmd = Command::new(ffmpeg);
        cmd.arg("-version");
        match run_limited(cmd, true, false, None) {
            Ok((st, out)) if st.success() => String::from_utf8_lossy(&out)
                .split('\n')
                .next()
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        }
    }
}

struct TempState {
    status: PushStatus,
    stop_reason: String,
    exited: bool,
    tail: Vec<String>,
}

struct TempPush {
    sid: String,
    child: Arc<Mutex<Option<Child>>>,
    st: Mutex<TempState>,
}

impl PushHandle for TempPush {
    fn stop(&self, reason: &str) {
        {
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            if !st.stop_reason.is_empty() {
                return;
            }
            st.stop_reason = reason.to_string();
        }
        let mut guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = guard.as_mut()
            && let Some(mut stdin) = c.stdin.take()
        {
            let _ = stdin.write_all(b"q");
        }
        let pid = guard.as_ref().map(Child::id);
        drop(guard);
        if pid.is_some() {
            let me = Arc::clone(&self.child);
            std::thread::spawn(move || {
                std::thread::sleep(STOP_GRACE);
                let mut g = me.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ch) = g.as_mut()
                    && matches!(ch.try_wait(), Ok(None))
                {
                    let _ = ch.kill();
                }
            });
        }
    }

    fn status(&self) -> PushStatus {
        self.st
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
            .clone()
    }

    fn exited(&self) -> bool {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).exited
    }
}
