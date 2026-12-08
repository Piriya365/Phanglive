//! [`Media`]: the one handle the server keeps. Probe / thumbnail / prepare live here; the live
//! supervisor is in `live.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use phang_core::Db;
use phang_core::text::truncate_runes;
use phang_vault::Vault;
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, watch};
use tokio::task::{AbortHandle, JoinHandle};

use crate::api::{ApiError, LiveEvent, LiveHooks, MediaError};
use crate::args::{prepare_args, probe_args, thumb_args};
use crate::consts::{PROBE_TIMEOUT, Tunables};
use crate::live::Session;
use crate::probe::{Probe, parse_probe};
use crate::proc::{self, Spawn};
use crate::store;
use crate::tools;

/// prepare_error written when the app closes (or crashed) during a preparation. New in Rust:
/// Go left the row in `preparing` forever.
pub const PREPARE_INTERRUPTED: &str = "ปิดแอประหว่างเตรียมคลิป — กดเตรียมคลิปใหม่ได้";

/// The media engine: ffmpeg tools + live sessions. Cheap to clone.
#[derive(Clone)]
pub struct Media {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) db: Arc<Db>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) data_dir: PathBuf,
    pub(crate) hooks: Arc<dyn LiveHooks>,
    pub(crate) tun: Tunables,
    pub(crate) mgr: Mutex<MgrState>,
    pub(crate) start_lock: tokio::sync::Mutex<()>,
    pub(crate) events: broadcast::Sender<LiveEvent>,
    pub(crate) prepare_lock: tokio::sync::Mutex<()>,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) jobs: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Default)]
pub(crate) struct MgrState {
    pub(crate) live: HashMap<String, Arc<Session>>,
    pub(crate) restarts: HashMap<String, DateTime<Utc>>,
    pub(crate) timers: HashMap<String, AbortHandle>,
}

impl Inner {
    pub(crate) fn mgr(&self) -> MutexGuard<'_, MgrState> {
        self.mgr.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn emit(&self, ev: LiveEvent) {
        let _ = self.events.send(ev);
    }
    pub(crate) fn shutting_down(&self) -> bool {
        *self.shutdown.borrow()
    }
}

impl Media {
    /// `data_dir` is the engine's `-data` folder (`tmp/`, `test-output/`, `library/` live there).
    pub fn new(
        db: Arc<Db>,
        vault: Arc<Vault>,
        data_dir: impl Into<PathBuf>,
        hooks: Arc<dyn LiveHooks>,
        tunables: Tunables,
    ) -> Media {
        let (events, _) = broadcast::channel(256);
        let (shutdown, _) = watch::channel(false);
        Media {
            inner: Arc::new(Inner {
                db,
                vault,
                data_dir: strip_cur_dir(data_dir.into()),
                hooks,
                tun: tunables,
                mgr: Mutex::new(MgrState::default()),
                start_lock: tokio::sync::Mutex::new(()),
                events,
                prepare_lock: tokio::sync::Mutex::new(()),
                shutdown,
                jobs: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.inner.db
    }

    pub fn data_dir(&self) -> &Path {
        &self.inner.data_dir
    }

    /// Live events (clip changes, restarts, ends, …). Slow receivers lose old events.
    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.inner.events.subscribe()
    }

    /// Run `f` with the engine on a blocking thread (all SQLite work goes through here).
    pub(crate) async fn blocking<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&Inner) -> R + Send + 'static,
        R: Send + 'static,
    {
        let inner = self.inner.clone();
        match tokio::task::spawn_blocking(move || f(&inner)).await {
            Ok(r) => r,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    /// Go `(*server).ffmpeg()`.
    pub async fn ffmpeg(&self) -> Option<PathBuf> {
        self.blocking(|i| tools::ffmpeg_path(&i.db)).await
    }

    /// Go `(*server).ffprobe()`.
    pub async fn ffprobe(&self) -> Option<PathBuf> {
        self.blocking(|i| tools::ffprobe_path(&i.db)).await
    }

    /// Go `probeVideo(path)`: ffprobe JSON, 30 s timeout.
    pub async fn probe_video(&self, path: &Path) -> Result<Probe, MediaError> {
        let bin = self
            .ffprobe()
            .await
            .ok_or(MediaError::ToolMissing("ไม่พบ ffprobe"))?;
        probe_with(&bin, path).await
    }

    /// Go `makeThumb(src, dst, duration)`: one JPEG frame 540 px wide, 30 s timeout.
    pub async fn make_thumb(
        &self,
        src: &Path,
        dst: &Path,
        duration: f64,
    ) -> Result<(), MediaError> {
        let bin = self
            .ffmpeg()
            .await
            .ok_or(MediaError::ToolMissing("ไม่พบ ffmpeg"))?;
        let args = thumb_args(&lossy(src), &lossy(dst), duration);
        let (st, _) = run_capture(&bin, &args, false, None).await?;
        st
    }

    /// Mark rows a crash left in `preparing` as failed (call once at startup). New in Rust: Go
    /// kept them `preparing`, which blocked preparing that clip again.
    pub async fn recover_interrupted_prepares(&self) -> usize {
        self.blocking(|i| {
            i.db.conn()
                .execute(
                    "UPDATE videos SET prepare_state='error', prepare_error=? WHERE prepare_state='preparing'",
                    [PREPARE_INTERRUPTED],
                )
                .unwrap_or(0)
        })
        .await
    }

    /// Go `hPrepareVideo`: re-encode one library clip in the background (one at a time).
    /// `Ok("preparing")` = Go's 202 (also when it is already preparing).
    pub async fn prepare_video(&self, vid: &str) -> Result<&'static str, ApiError> {
        let v = vid.to_owned();
        let row = self
            .blocking(move |i| {
                i.db.conn().query_row(
                    "SELECT path,prepare_state FROM videos WHERE id=?",
                    [&v],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
            })
            .await;
        let Ok((path, state)) = row else {
            return Err(ApiError {
                status: 404,
                code: "VIDEO_NOT_FOUND",
                message: "ไม่พบวิดีโอ".into(),
            });
        };
        if state == "preparing" {
            return Ok("preparing");
        }
        if self.video_airing(vid) {
            return Err(ApiError {
                status: 409,
                code: "VIDEO_AIRING",
                message: "คลิปนี้กำลังออกอากาศ ปิดไลฟ์ก่อนแล้วค่อยเตรียม".into(),
            });
        }
        let Some(bin) = self.ffmpeg().await else {
            return Err(ApiError {
                status: 400,
                code: "FFMPEG_MISSING",
                message: "ไม่พบ ffmpeg".into(),
            });
        };
        let v = vid.to_owned();
        self.blocking(move |i| {
            let _ = i.db.conn().execute(
                "UPDATE videos SET prepare_state='preparing', prepare_error='' WHERE id=?",
                [&v],
            );
        })
        .await;
        let me = self.clone();
        let vid = vid.to_owned();
        let h = tokio::spawn(async move { me.prepare_job(vid, path, bin).await });
        let mut jobs = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.retain(|j| !j.is_finished());
        jobs.push(h);
        Ok("preparing")
    }

    async fn prepare_job(self, vid: String, path: String, bin: PathBuf) {
        let _one = self.inner.prepare_lock.lock().await;
        let stop = self.inner.shutdown.subscribe();
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let lib = self.inner.data_dir.join("library");
        let dst = lib.join(format!("{vid}-prepared-{unix}.mp4"));
        let _ = std::fs::create_dir_all(&lib);
        let args = prepare_args(&path, &lossy(&dst));
        let fail = |me: &Media, msg: String| {
            let me = me.clone();
            let vid = vid.clone();
            async move {
                let v2 = vid.clone();
                let m2 = msg.clone();
                me.blocking(move |i| {
                    let _ = i.db.conn().execute(
                        "UPDATE videos SET prepare_state='error', prepare_error=? WHERE id=?",
                        [&m2, &v2],
                    );
                })
                .await;
                me.inner.emit(LiveEvent::PrepareFinished {
                    video_id: vid,
                    ok: false,
                    error: msg,
                });
            }
        };
        if *stop.borrow() {
            fail(&self, PREPARE_INTERRUPTED.into()).await;
            return;
        }
        let res = run_capture(&bin, &args, true, Some(stop)).await;
        if matches!(res, Err(MediaError::Interrupted)) {
            let _ = std::fs::remove_file(&dst);
            fail(&self, PREPARE_INTERRUPTED.into()).await;
            return;
        }
        let ok = matches!(res, Ok((Ok(()), _)));
        if !ok {
            let out = match &res {
                Ok((_, out)) => out.clone(),
                Err(_) => String::new(), // Go: start failure → CombinedOutput is empty
            };
            let _ = std::fs::remove_file(&dst);
            fail(&self, truncate_runes(out.trim(), 300)).await;
            return;
        }
        let pr = match self.ffprobe().await {
            Some(fp) => probe_with(&fp, &dst).await.unwrap_or_default(),
            None => Probe::default(),
        };
        let size = std::fs::metadata(&dst).map(|m| m.len() as i64).unwrap_or(0);
        let dst_s = lossy(&dst);
        let v = vid.clone();
        let p = path.clone();
        self.blocking(move |i| {
            let _ = i.db.conn().execute(
                "UPDATE videos SET path=?, size_bytes=?, duration_sec=?, width=?, height=?, vcodec=?, acodec=?, prepare_state='done', prepare_error='' WHERE id=?",
                rusqlite::params![dst_s, size, pr.duration, pr.width, pr.height, pr.vcodec, pr.acodec, v],
            );
            if p.starts_with(&*lossy(&i.data_dir.join("library"))) {
                let _ = std::fs::remove_file(&p);
            }
            let base = Path::new(&dst_s)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            store::audit(&i.db, "video.prepare", "", &base);
        })
        .await;
        self.inner.emit(LiveEvent::PrepareFinished {
            video_id: vid,
            ok: true,
            error: String::new(),
        });
    }
}

/// Drop `.` components like Go's `filepath.Join` does (`-data .` → `library/…`, not
/// `./library/…`), so paths written to the database match Go's.
fn strip_cur_dir(p: PathBuf) -> PathBuf {
    p.components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect()
}

pub(crate) fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Go `probeVideo` with a known ffprobe.
pub async fn probe_with(bin: &Path, path: &Path) -> Result<Probe, MediaError> {
    let args = probe_args(&lossy(path));
    let mut p = proc::spawn(
        bin.as_os_str(),
        &args,
        Spawn {
            stdin: false,
            stdout: true,
            stderr: false,
            watchdog: false,
        },
    )?;
    let mut out = p.take_stdout();
    let work = async {
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            o.read_to_end(&mut buf).await?;
        }
        let st = p.wait().await?;
        Ok::<_, std::io::Error>((st, buf))
    };
    match tokio::time::timeout(PROBE_TIMEOUT, work).await {
        Ok(Ok((st, buf))) => {
            if let Some(e) = proc::exit_text(&st) {
                return Err(MediaError::Exit(e));
            }
            parse_probe(&buf).map_err(MediaError::Json)
        }
        Ok(Err(e)) => Err(MediaError::Io(e)),
        Err(_) => {
            p.kill_and_reap().await;
            Err(MediaError::Exit("signal: killed".into()))
        }
    }
}

/// Run a short ffmpeg job. `combined`: collect stdout+stderr (Go `CombinedOutput`, no
/// timeout); otherwise 30 s timeout and output discarded (Go `CommandContext(...).Run()`).
async fn run_capture(
    bin: &Path,
    args: &[String],
    combined: bool,
    stop: Option<watch::Receiver<bool>>,
) -> Result<(Result<(), MediaError>, String), MediaError> {
    let mut p = proc::spawn(
        bin.as_os_str(),
        args,
        Spawn {
            stdin: false,
            stdout: combined,
            stderr: combined,
            watchdog: combined,
        },
    )?;
    if combined {
        let out = p.take_stdout();
        let err = p.take_stderr();
        let buf = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let pump = |r: Option<Box<dyn tokio::io::AsyncRead + Unpin + Send>>| {
            let buf = buf.clone();
            async move {
                if let Some(mut r) = r {
                    let mut chunk = [0u8; 4096];
                    while let Ok(n) = r.read(&mut chunk).await {
                        if n == 0 {
                            break;
                        }
                        buf.lock().await.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        };
        let a = pump(out.map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>));
        let b = pump(err.map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>));
        let waited = async {
            let r = tokio::join!(a, b, p.wait());
            r.2
        };
        let st = match stop {
            Some(mut stop) => {
                tokio::select! {
                    st = waited => Some(st),
                    _ = stop.wait_for(|s| *s) => None,
                }
            }
            None => Some(waited.await),
        };
        let Some(st) = st else {
            p.kill_and_reap().await;
            return Err(MediaError::Interrupted);
        };
        let text = String::from_utf8_lossy(&buf.lock().await).into_owned();
        let st = st?;
        p.kill_and_reap().await; // retire the watchdog
        let r = match proc::exit_text(&st) {
            Some(e) => Err(MediaError::Exit(e)),
            None => Ok(()),
        };
        return Ok((r, text));
    }
    match tokio::time::timeout(PROBE_TIMEOUT, p.wait()).await {
        Ok(st) => {
            let st = st?;
            Ok((
                match proc::exit_text(&st) {
                    Some(e) => Err(MediaError::Exit(e)),
                    None => Ok(()),
                },
                String::new(),
            ))
        }
        Err(_) => {
            p.kill_and_reap().await;
            Ok((
                Err(MediaError::Exit("signal: killed".into())),
                String::new(),
            ))
        }
    }
}
