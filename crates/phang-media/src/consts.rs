//! Values from MECHANICS.md / stream.go / media.go / features.go, kept as written there.

use std::time::Duration;

/// media.buildArgs: `-b:a 128k`.
pub const AUDIO_BITRATE: &str = "128k";
/// media.buildArgs string table.
pub const ENCODE_PRESET: &str = "veryfast";
/// media.rateControlFor (default when no override).
pub const ENCODE_VIDEO_KBPS: u32 = 4500;
/// bitrate×4÷3.
pub const ENCODE_MAXRATE_KBPS: u32 = 6000;
/// bitrate×2.
pub const ENCODE_BUFSIZE_KBPS: u32 = 9000;
/// Default `-g`.
pub const GOP_FRAMES: u32 = 60;
/// FFMPEG_STOP_TIMEOUT default 5 s: wait after "q" before killing.
pub const STOP_GRACE_SECONDS: u64 = 5;
/// Warn when this start is the one past 3 (message shows 4).
pub const CONCURRENT_LIVE_WARN_AT: usize = 3;
/// FFMPEG_MAX_RESTARTS default.
pub const FFMPEG_MAX_RESTARTS: u32 = 8;
/// FFMPEG_RESTART_DELAY default 1 s.
pub const FFMPEG_RESTART_DELAY_MS: u64 = 1000;
/// FFMPEG_RESTART_BACKOFF_MAX default 30 s.
pub const FFMPEG_BACKOFF_MAX_MS: u64 = 30_000;
/// FFMPEG_RECOVER_AFTER default 10 s: a run this long clears the crash count.
pub const FFMPEG_RECOVER_AFTER_MS: u64 = 10_000;
/// FFMPEG_STARTUP_GRACE default 3 s: a run shorter than this "stopped before sending video".
pub const FFMPEG_STARTUP_GRACE_MS: u64 = 3000;
/// AutoTab.tsx AUTO_STOP_MIN_SECONDS.
pub const AUTO_STOP_MIN_SECONDS: i64 = 60;
/// AutoTab.tsx AUTO_RESTART_MIN_SECONDS.
pub const AUTO_RESTART_MIN_SECONDS: i64 = 30;
/// AutoTab.tsx AUTO_MAX_SECONDS.
pub const AUTO_MAX_SECONDS: i64 = 86_400;
/// SILENCE_STOP_SEC (features.go).
pub const SILENCE_STOP_SECONDS: i64 = 180;
/// media.silenceArgs: `silencedetect=noise=-50dB`.
pub const SILENCE_NOISE_DB: i32 = -50;
/// media.StillArgs: thumbnails 540 px wide.
pub const THUMB_WIDTH: u32 = 540;
/// media.StillArgs: `-q:v 3`.
pub const THUMB_QUALITY: u32 = 3;
/// ffprobe / thumbnail timeout (context.WithTimeout 30 s).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// Lines of ffmpeg stderr kept for the crash message.
pub const STDERR_TAIL_LINES: usize = 20;

/// Where Go looks for ffmpeg/ffprobe after `ffmpeg_path` and `PATH` (`ffmpegCandidates`).
pub const FFMPEG_CANDIDATES: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];
/// What Electron adds to `PATH` for a Finder-launched app (electron/main.js).
pub const FINDER_PATH_ADDITIONS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// Resume (new, not in Go): how much playlist a resumed run lists before it would wrap.
pub const RESUME_SPAN_SECONDS: f64 = 2.0 * 86_400.0;
/// Resume: upper bound on lines in a resume list.
pub const RESUME_MAX_ENTRIES: usize = 20_000;
/// Resume: when this close to a clip's end, resume at the next clip instead.
pub const RESUME_TAIL_SKIP_SECONDS: f64 = 0.5;
/// Resume: offsets below this count as "start of clip" (no `inpoint`).
pub const RESUME_MIN_INPOINT_SECONDS: f64 = 0.05;

/// The timing knobs of the supervisor. [`Tunables::default`] is exactly Go's values;
/// tests shorten them.
#[derive(Debug, Clone)]
pub struct Tunables {
    pub stop_grace: Duration,
    pub restart_delay_ms: u64,
    pub backoff_max_ms: u64,
    pub max_restarts: u32,
    pub recover_after: Duration,
    pub startup_grace: Duration,
    pub silence_stop_seconds: i64,
}

impl Default for Tunables {
    fn default() -> Self {
        Tunables {
            stop_grace: Duration::from_secs(STOP_GRACE_SECONDS),
            restart_delay_ms: FFMPEG_RESTART_DELAY_MS,
            backoff_max_ms: FFMPEG_BACKOFF_MAX_MS,
            max_restarts: FFMPEG_MAX_RESTARTS,
            recover_after: Duration::from_millis(FFMPEG_RECOVER_AFTER_MS),
            startup_grace: Duration::from_millis(FFMPEG_STARTUP_GRACE_MS),
            silence_stop_seconds: SILENCE_STOP_SECONDS,
        }
    }
}

impl Tunables {
    /// Go `restartDelay(crash)` with these knobs.
    pub fn restart_delay(&self, crash: u32) -> Duration {
        backoff(crash, self.restart_delay_ms, self.backoff_max_ms)
    }
}

/// Go `restartDelay` (sessions.(*mediaRuntime).backoffDelay): start at FFMPEG_RESTART_DELAY,
/// double once per crash after the first while under the cap, then cap at
/// FFMPEG_RESTART_BACKOFF_MAX.
pub fn restart_delay(crash: u32) -> Duration {
    backoff(crash, FFMPEG_RESTART_DELAY_MS, FFMPEG_BACKOFF_MAX_MS)
}

fn backoff(crash: u32, first_ms: u64, max_ms: u64) -> Duration {
    let mut d = first_ms;
    let mut i = 1;
    while i < crash && d < max_ms {
        d = d.saturating_mul(2);
        i += 1;
    }
    if d > max_ms {
        d = max_ms;
    }
    Duration::from_millis(d)
}
