//! The live manager (Go stream.go `manager`): start/stop/status, the ffmpeg supervisor with
//! crash restart + backoff, auto-stop / auto-restart, silence stop, session rows.

use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use phang_core::ids::format_iso;
use phang_core::text::truncate_runes;
use phang_core::{new_id, now_iso};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::api::{LiveEvent, LiveStatus, NotLive, StartError, Started};
use crate::args::{Overlay, build_push_args, concat_list, redact, rtmp_target, silence_args};
use crate::consts::{CONCURRENT_LIVE_WARN_AT, ENCODE_PRESET, STDERR_TAIL_LINES};
use crate::engine::{Inner, Media, lossy};
use crate::filename::safe_name;
use crate::proc::{self, Proc, Spawn};
use crate::progress::{Action, TrackClip, Tracker, parse_progress_line, resume_list_text};
use crate::store::{self, Account, Clip};
use crate::text::thai_duration;
use crate::tools;

/// One live (Go `liveSession`). The stream key is kept only to mask it in messages.
pub(crate) struct Session {
    pub(crate) id: String,
    pub(crate) account_id: String,
    pub(crate) acct_name: String,
    pub(crate) playlist_id: String,
    pub(crate) started_at: DateTime<Utc>,
    pub(crate) clips: Vec<Clip>,
    list_path: PathBuf,
    bin: PathBuf,
    target: String,
    encode_mode: String,
    to_file: bool,
    overlay: Option<Overlay>,
    key: String,
    st: Mutex<SessState>,
    stop_tx: watch::Sender<bool>,
    done_tx: watch::Sender<bool>,
}

struct SessState {
    tracker: Tracker,
    stop_reason: String,
    pid: Option<u32>,
    stderr_tail: VecDeque<String>,
    auto_stop: Option<tokio::task::AbortHandle>,
    silence: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
    crashes: u32,
    resume_list: Option<PathBuf>,
    runs: u32,
    finished: bool,
}

impl Session {
    fn st(&self) -> MutexGuard<'_, SessState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn args_for(&self, list: &str) -> Vec<String> {
        build_push_args(
            list,
            &self.target,
            &self.encode_mode,
            self.to_file,
            self.overlay.as_ref(),
        )
    }

    fn status(&self) -> LiveStatus {
        let st = self.st();
        let t = &st.tracker;
        let mut s = LiveStatus {
            session_id: self.id.clone(),
            account_id: self.account_id.clone(),
            state: if t.live { "live" } else { "starting" }.into(),
            started_at: format_iso(self.started_at),
            clip_index: t.cur_index,
            clip_count: self.clips.len(),
            clip_name: String::new(),
            clip_offset: t.cur_offset,
            clip_duration: 0.0,
            loops: t.loops,
            pinned: t.pinned.clone(),
            next_pin: String::new(),
            next_pin_in: 0.0,
            auto_stop_at: None,
        };
        if let Some(c) = self.clips.get(t.cur_index) {
            s.clip_name = c.name.clone();
            s.clip_duration = c.duration;
            let (name, inn) = t.next_pin();
            s.next_pin = name;
            s.next_pin_in = inn;
        }
        s
    }
}

/// What the blocking half of `start` hands back.
struct Prepared {
    account: Account,
    clips: Vec<Clip>,
    sid: String,
    list_path: PathBuf,
    bin: PathBuf,
    target: String,
    key: String,
    encode_mode: String,
    overlay: Option<Overlay>,
    silence_stop: bool,
    warnings: Vec<String>,
    pl_name: String,
}

fn reason_label(reason: &str) -> &'static str {
    match reason {
        "manual" => "ปิดไลฟ์โดยผู้ใช้",
        "auto_stop" => "ปิดไลฟ์อัตโนมัติเมื่อครบเวลา",
        "silence" => "ปิดไลฟ์เพราะเสียงเงียบนาน",
        "shutdown" => "ปิดแอป",
        "error" => "ไลฟ์หยุดเพราะเกิดข้อผิดพลาด",
        _ => "",
    }
}

fn reason_event(reason: &str) -> &'static str {
    match reason {
        "manual" | "shutdown" => "stopped",
        "auto_stop" => "auto_stopped",
        "silence" => "silence_stopped",
        "error" => "errored",
        _ => "",
    }
}

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl Media {
    /// Go `manager.Start(accountID, manual)`: open a live for one account (one account = one
    /// session; starting again returns the running one). `manual` cancels a pending
    /// auto-restart.
    pub fn start<'a>(
        &'a self,
        account_id: &'a str,
        manual: bool,
    ) -> BoxFut<'a, Result<Started, StartError>> {
        Box::pin(self.start_inner(account_id.to_owned(), manual))
    }

    async fn start_inner(&self, account_id: String, manual: bool) -> Result<Started, StartError> {
        let _one = self.inner.start_lock.lock().await;
        if self.inner.shutting_down() {
            return Err(StartError::bad("SHUTTING_DOWN", "แอปกำลังปิด"));
        }
        {
            let mut m = self.inner.mgr();
            if let Some(ls) = m.live.get(&account_id) {
                return Ok(Started {
                    session_id: ls.id.clone(),
                    warnings: None,
                });
            }
            if manual && let Some(t) = m.timers.remove(&account_id) {
                t.abort();
                m.restarts.remove(&account_id);
            }
        }
        let acct = account_id.clone();
        let p = self.blocking(move |i| prepare_start(i, &acct)).await?;

        let paths: Vec<TrackClip> = p
            .clips
            .iter()
            .map(|c| TrackClip {
                name: c.name.clone(),
                duration: c.duration,
                cues: c.cues.clone(),
            })
            .collect();
        let (stop_tx, _) = watch::channel(false);
        let (done_tx, _) = watch::channel(false);
        let ls = Arc::new(Session {
            id: p.sid.clone(),
            account_id: account_id.clone(),
            acct_name: p.account.display_name(),
            playlist_id: p.account.playlist_id.clone(),
            started_at: Utc::now(),
            clips: p.clips,
            list_path: p.list_path,
            bin: p.bin,
            target: p.target,
            encode_mode: p.encode_mode,
            to_file: p.account.target_mode == "test",
            overlay: p.overlay,
            key: p.key,
            st: Mutex::new(SessState {
                tracker: Tracker::new(paths),
                stop_reason: String::new(),
                pid: None,
                stderr_tail: VecDeque::new(),
                auto_stop: None,
                silence: None,
                crashes: 0,
                resume_list: None,
                runs: 0,
                finished: false,
            }),
            stop_tx,
            done_tx,
        });

        let args = ls.args_for(&lossy(&ls.list_path));
        let first = match self.spawn_push(&ls, &args) {
            Ok(p) => p,
            Err(e) => {
                let detail = format!(
                    "เปิด ffmpeg ไม่ได้: {}",
                    proc::start_error_text(ls.bin.as_os_str(), &e)
                );
                self.finish(&ls, "error", &detail).await;
                return Err(StartError::bad("FFMPEG_START_FAILED", "เปิด ffmpeg ไม่ได้"));
            }
        };
        self.inner.mgr().live.insert(account_id.clone(), ls.clone());
        let sup = self.clone();
        let ls2 = ls.clone();
        tokio::spawn(async move { sup.supervise(ls2, first).await });

        if let Some(secs) = p.account.auto_stop_seconds.filter(|s| *s > 0) {
            let me = self.clone();
            let ls3 = ls.clone();
            let h = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs as u64)).await;
                me.stop_session(&ls3, "auto_stop");
            });
            ls.st().auto_stop = Some(h.abort_handle());
            self.log(
                &ls.id,
                "info",
                "auto",
                &format!("ตั้งปิดไลฟ์อัตโนมัติเมื่อครบ {}", thai_duration(secs)),
            )
            .await;
        }

        let sid = ls.id.clone();
        let account = p.account.clone();
        self.blocking(move |i| i.hooks.open_room(&sid, &account))
            .await;
        if p.silence_stop {
            self.start_silence_watch(&ls);
        }
        let name = ls.acct_name.clone();
        let pl_name = p.pl_name.clone();
        let acct = account_id.clone();
        self.blocking(move |i| {
            i.hooks
                .notify("started", &name, &format!("เริ่มไลฟ์เพลย์ลิสต์ \"{pl_name}\""));
            store::audit(&i.db, "live.start", &acct, &pl_name);
        })
        .await;
        self.inner.emit(LiveEvent::Started {
            session_id: ls.id.clone(),
            account_id,
        });
        Ok(Started {
            session_id: ls.id.clone(),
            warnings: (!p.warnings.is_empty()).then_some(p.warnings),
        })
    }

    /// Go `manager.Stop(accountID)`: ask the account's live to stop (returns at once; the
    /// session ends when ffmpeg has quit). Also cancels a pending auto-restart.
    pub fn stop(&self, account_id: &str) -> Result<(), NotLive> {
        let ls = {
            let mut m = self.inner.mgr();
            if let Some(t) = m.timers.remove(account_id) {
                t.abort();
                m.restarts.remove(account_id);
            }
            m.live.get(account_id).cloned()
        };
        match ls {
            Some(ls) => {
                self.stop_session(&ls, "manual");
                Ok(())
            }
            None => Err(NotLive),
        }
    }

    /// Like [`Media::stop`] but waits until the session has ended (rows written, ffmpeg gone).
    pub async fn stop_and_wait(&self, account_id: &str) -> Result<(), NotLive> {
        let ls = self.inner.mgr().live.get(account_id).cloned();
        self.stop(account_id)?;
        if let Some(ls) = ls {
            let mut rx = ls.done_tx.subscribe();
            let _ = rx.wait_for(|d| *d).await;
        }
        Ok(())
    }

    /// Go `manager.StopAll()` (app shutdown): every live stops with reason `shutdown`, pending
    /// auto-restarts are dropped, running clip preparations are killed, and this waits until
    /// every ffmpeg is gone. Afterwards `start` refuses (`SHUTTING_DOWN`).
    pub async fn stop_all(&self) {
        self.inner.shutdown.send_replace(true);
        // let a start that is already running finish, so its session is stopped below
        let _no_more_starts = self.inner.start_lock.lock().await;
        let list: Vec<Arc<Session>> = {
            let mut m = self.inner.mgr();
            for (_, t) in m.timers.drain() {
                t.abort();
            }
            m.restarts.clear();
            m.live.values().cloned().collect()
        };
        for ls in &list {
            self.stop_session(ls, "shutdown");
        }
        let limit = self.inner.tun.stop_grace + Duration::from_secs(5);
        for ls in &list {
            let mut rx = ls.done_tx.subscribe();
            let _ = tokio::time::timeout(limit, rx.wait_for(|d| *d)).await;
        }
        let jobs: Vec<JoinHandle<()>> = {
            let mut j = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
            j.drain(..).collect()
        };
        for j in jobs {
            let _ = tokio::time::timeout(limit, j).await;
        }
    }

    /// Go `manager.Status(accountID)`: the live's status (or `None`) and the next auto-restart
    /// time (RFC 3339 UTC, `""` when none).
    pub fn status(&self, account_id: &str) -> (Option<LiveStatus>, String) {
        let (ls, restart) = {
            let m = self.inner.mgr();
            (
                m.live.get(account_id).cloned(),
                m.restarts.get(account_id).copied(),
            )
        };
        (
            ls.map(|ls| ls.status()),
            restart.map(format_iso).unwrap_or_default(),
        )
    }

    /// Go `hLiveAll` items (sorted by start time; Go's order is random).
    pub fn list(&self) -> Vec<LiveStatus> {
        let mut all: Vec<Arc<Session>> = self.inner.mgr().live.values().cloned().collect();
        all.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        all.iter().map(|ls| ls.status()).collect()
    }

    /// Go `activeCount`.
    pub fn active_count(&self) -> usize {
        self.inner.mgr().live.len()
    }

    /// Go `isLive`.
    pub fn is_live(&self, account_id: &str) -> bool {
        self.inner.mgr().live.contains_key(account_id)
    }

    /// The running session id of an account.
    pub fn session_id(&self, account_id: &str) -> Option<String> {
        self.inner.mgr().live.get(account_id).map(|l| l.id.clone())
    }

    /// Go `videoAiring(vid)` (also the check in `hDeleteVideo`).
    pub fn video_airing(&self, vid: &str) -> bool {
        self.inner
            .mgr()
            .live
            .values()
            .any(|ls| ls.clips.iter().any(|c| c.video_id == vid))
    }

    /// Go `playlistAiring(pid)`.
    pub fn playlist_airing(&self, pid: &str) -> bool {
        self.inner
            .mgr()
            .live
            .values()
            .any(|ls| !ls.clips.is_empty() && ls.playlist_id == pid)
    }

    /// pid of the account's live ffmpeg (diagnostics / tests).
    pub fn ffmpeg_pid(&self, account_id: &str) -> Option<u32> {
        let ls = self.inner.mgr().live.get(account_id).cloned()?;
        ls.st().pid
    }

    /// Go `m.logf(sid, level, stage, …)`: one session log row.
    pub async fn log(&self, sid: &str, level: &str, stage: &str, message: &str) {
        let (sid, level, stage, message) = (
            sid.to_owned(),
            level.to_owned(),
            stage.to_owned(),
            message.to_owned(),
        );
        self.blocking(move |i| store::session_log(&i.db, &sid, &level, &stage, &message))
            .await;
    }

    /// Go `stopSession(ls, reason)`: first reason wins; the supervisor sends `q`, then kills
    /// after the grace time.
    pub(crate) fn stop_session(&self, ls: &Session, reason: &str) {
        {
            let mut st = ls.st();
            if !st.stop_reason.is_empty() {
                return;
            }
            st.stop_reason = reason.to_owned();
        }
        ls.stop_tx.send_replace(true);
    }

    fn spawn_push(&self, ls: &Arc<Session>, args: &[String]) -> std::io::Result<Proc> {
        let p = proc::spawn(ls.bin.as_os_str(), args, Spawn::PUSH)?;
        let mut st = ls.st();
        st.pid = p.pid();
        st.stderr_tail.clear();
        st.runs += 1;
        Ok(p)
    }

    /// Go `wait` loop: run ffmpeg, on exit either finish (stopped) or restart with backoff.
    async fn supervise(self, ls: Arc<Session>, first: Proc) {
        let mut proc = first;
        loop {
            let run_start = Instant::now();
            let status = self.run_once(&ls, &mut proc).await;
            let ran = run_start.elapsed();
            let (reason, tail) = {
                let st = ls.st();
                (
                    st.stop_reason.clone(),
                    st.stderr_tail
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" | "),
                )
            };
            if !reason.is_empty() {
                self.finish(&ls, &reason, "").await;
                return;
            }
            let mut msg = "ffmpeg หยุดเอง".to_owned();
            match &status {
                Ok(st) => {
                    if let Some(e) = proc::exit_text(st) {
                        msg.push_str(&format!(": {e}"));
                    }
                }
                Err(e) => msg.push_str(&format!(": {e}")),
            }
            if !tail.is_empty() {
                msg.push_str(&format!(" — {}", truncate_runes(&tail, 400)));
            }
            let msg = redact(&msg, &ls.key);
            let tun = &self.inner.tun;
            let n = {
                let mut st = ls.st();
                if ran >= tun.recover_after {
                    st.crashes = 0;
                }
                st.crashes += 1;
                st.crashes
            };
            if n > tun.max_restarts {
                let detail = format!("ลองต่อใหม่ครบ {} ครั้งแล้วยังหยุดอีก · {msg}", tun.max_restarts);
                self.finish(&ls, "error", &detail).await;
                self.cancel_auto_restart(&ls.account_id);
                return;
            }
            let early = if ran < tun.startup_grace {
                " (หยุดก่อนเริ่มส่งภาพได้)"
            } else {
                ""
            };
            let delay = tun.restart_delay(n);
            self.log(
                &ls.id,
                "warn",
                "recover",
                &format!(
                    "{}{early} — จะลองต่อใหม่ครั้งที่ {n}/{} ใน {:.0} วินาที",
                    truncate_runes(&msg, 300),
                    tun.max_restarts,
                    delay.as_secs_f64()
                ),
            )
            .await;
            self.inner.emit(LiveEvent::Restarting {
                session_id: ls.id.clone(),
                account_id: ls.account_id.clone(),
                attempt: n,
                max_attempts: tun.max_restarts,
                delay_ms: delay.as_millis() as u64,
                message: msg.clone(),
            });
            let mut stop_rx = ls.stop_tx.subscribe();
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = stop_rx.wait_for(|s| *s) => {}
            }
            let reason = ls.st().stop_reason.clone();
            if !reason.is_empty() {
                self.finish(&ls, &reason, "").await;
                return;
            }
            let list = match self.resume_list(&ls) {
                Ok(l) => l,
                Err(e) => {
                    self.finish(&ls, "error", &format!("เปิด ffmpeg ใหม่ไม่ได้: {e}"))
                        .await;
                    return;
                }
            };
            let args = ls.args_for(&lossy(&list));
            proc = match self.spawn_push(&ls, &args) {
                Ok(p) => p,
                Err(e) => {
                    let e = proc::start_error_text(ls.bin.as_os_str(), &e);
                    self.finish(&ls, "error", &format!("เปิด ffmpeg ใหม่ไม่ได้: {e}"))
                        .await;
                    return;
                }
            };
            self.log(
                &ls.id,
                "info",
                "recover",
                &format!("ต่อการส่งภาพใหม่แล้ว (ครั้งที่ {n})"),
            )
            .await;
            self.inner.emit(LiveEvent::Recovered {
                session_id: ls.id.clone(),
                account_id: ls.account_id.clone(),
                attempt: n,
            });
        }
    }

    /// Write the list the next run starts from (resume where the last run stopped) and set the
    /// tracker's time map. Returns the list path (the original list when starting over).
    fn resume_list(&self, ls: &Arc<Session>) -> std::io::Result<PathBuf> {
        let mut st = ls.st();
        let plan = st.tracker.plan_resume();
        st.tracker.set_run(plan.map);
        if let Some(old) = st.resume_list.take() {
            let _ = std::fs::remove_file(old);
        }
        let Some(entries) = plan.list else {
            return Ok(ls.list_path.clone());
        };
        let paths: Vec<String> = ls.clips.iter().map(|c| c.path.clone()).collect();
        let path = self
            .inner
            .data_dir
            .join("tmp")
            .join(format!("{}-r{}.txt", ls.id, st.runs));
        std::fs::write(&path, resume_list_text(&entries, &paths))?;
        st.resume_list = Some(path.clone());
        Ok(path)
    }

    /// One ffmpeg run: feed progress to the tracker, keep the stderr tail, honour stop
    /// requests ("q", grace, kill). Returns when ffmpeg has exited and its output is drained.
    async fn run_once(
        &self,
        ls: &Arc<Session>,
        proc: &mut Proc,
    ) -> std::io::Result<std::process::ExitStatus> {
        let mut stdin = proc.take_stdin();
        let out_task = proc.take_stdout().map(|out| {
            let me = self.clone();
            let ls = ls.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).split(b'\n');
                while let Ok(Some(line)) = lines.next_segment().await {
                    let line = String::from_utf8_lossy(&line);
                    let Some(secs) = parse_progress_line(line.trim_end_matches('\r')) else {
                        continue;
                    };
                    let actions = ls.st().tracker.on_progress(secs);
                    if !actions.is_empty() {
                        me.apply(&ls, actions).await;
                    }
                }
            })
        });
        let err_task = proc.take_stderr().map(|err| {
            let ls = ls.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).split(b'\n');
                while let Ok(Some(line)) = lines.next_segment().await {
                    let line = String::from_utf8_lossy(&line);
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let line = redact(line, &ls.key);
                    let mut st = ls.st();
                    st.stderr_tail.push_back(line);
                    while st.stderr_tail.len() > STDERR_TAIL_LINES {
                        st.stderr_tail.pop_front();
                    }
                }
            })
        });
        let mut stop_rx = ls.stop_tx.subscribe();
        let grace = self.inner.tun.stop_grace;
        let mut deadline: Option<tokio::time::Instant> = None;
        let mut killed = false;
        let status = loop {
            if deadline.is_none() && *stop_rx.borrow_and_update() {
                // Go stopSession: "q" on stdin, close it, kill after the grace time.
                if let Some(mut w) = stdin.take() {
                    let _ = w.write_all(b"q").await;
                    let _ = w.shutdown().await;
                }
                deadline = Some(tokio::time::Instant::now() + grace);
            }
            tokio::select! {
                st = proc.wait() => break st,
                _ = stop_rx.changed(), if deadline.is_none() => {}
                _ = sleep_until_opt(deadline), if deadline.is_some() && !killed => {
                    proc.kill_now();
                    killed = true;
                }
            }
        };
        drop(stdin);
        if let Some(t) = out_task {
            let _ = t.await;
        }
        if let Some(t) = err_task {
            let _ = t.await;
        }
        proc.kill_and_reap().await; // retires the watchdog; the child is already reaped
        ls.st().pid = None;
        status
    }

    /// Carry out tracker actions in Go's order (rows + log + pin queue), then emit events.
    async fn apply(&self, ls: &Arc<Session>, actions: Vec<Action>) {
        let sid = ls.id.clone();
        let acct = ls.account_id.clone();
        let names: Vec<String> = ls.clips.iter().map(|c| c.name.clone()).collect();
        let acts = actions.clone();
        self.blocking(move |i| {
            let db = &i.db;
            let n = names.len();
            for a in acts {
                match a {
                    Action::WentLive => {
                        let _ = db
                            .conn()
                            .execute("UPDATE sessions SET state='live' WHERE id=?", [&sid]);
                        store::session_log(db, &sid, "info", "live", "ส่งภาพขึ้นไลฟ์แล้ว");
                    }
                    Action::ClipStarted {
                        clips_played,
                        index,
                        loop_number,
                    } => {
                        let _ = db.conn().execute(
                            "UPDATE sessions SET clips_played=? WHERE id=?",
                            rusqlite::params![clips_played, sid],
                        );
                        store::session_log(
                            db,
                            &sid,
                            "info",
                            "clip",
                            &format!(
                                "เล่นคลิป {}/{n}: {} (รอบที่ {loop_number})",
                                index + 1,
                                names[index]
                            ),
                        );
                    }
                    Action::Unpin {
                        product,
                        product_id,
                    } => {
                        store::session_log(
                            db,
                            &sid,
                            "info",
                            "pin",
                            &format!("ถึงเวลาเลิกปักหมุด: {product}"),
                        );
                        if !product_id.is_empty() && store::load_options(db, &acct).auto_pin {
                            i.hooks.enqueue_pin(&sid, "unpin", &product_id);
                        }
                    }
                    Action::Pin {
                        product,
                        product_id,
                        pins_fired,
                    } => {
                        if !product_id.is_empty() && store::load_options(db, &acct).auto_pin {
                            i.hooks.enqueue_pin(&sid, "pin", &product_id);
                        }
                        let _ = db.conn().execute(
                            "UPDATE sessions SET pins_fired=? WHERE id=?",
                            rusqlite::params![pins_fired, sid],
                        );
                        store::session_log(
                            db,
                            &sid,
                            "pin",
                            "pin",
                            &format!("ถึงเวลาปักหมุดสินค้า: {product}"),
                        );
                    }
                }
            }
        })
        .await;
        for a in actions {
            let ev = match a {
                Action::WentLive => LiveEvent::Live {
                    session_id: ls.id.clone(),
                    account_id: ls.account_id.clone(),
                },
                Action::ClipStarted {
                    clips_played,
                    index,
                    loop_number,
                } => LiveEvent::ClipChanged {
                    session_id: ls.id.clone(),
                    account_id: ls.account_id.clone(),
                    clip_index: index,
                    clip_count: ls.clips.len(),
                    clip_name: ls.clips[index].name.clone(),
                    loop_number,
                    clips_played,
                },
                Action::Pin {
                    product,
                    product_id,
                    ..
                } => LiveEvent::Pin {
                    session_id: ls.id.clone(),
                    account_id: ls.account_id.clone(),
                    product,
                    product_id,
                },
                Action::Unpin {
                    product,
                    product_id,
                } => LiveEvent::Unpin {
                    session_id: ls.id.clone(),
                    account_id: ls.account_id.clone(),
                    product,
                    product_id,
                },
            };
            self.inner.emit(ev);
        }
    }

    /// Go `startSilenceWatch`: a second ffmpeg reads the playlist at native speed through
    /// silencedetect; a silent stretch ends the live.
    fn start_silence_watch(&self, ls: &Arc<Session>) {
        let args = silence_args(&lossy(&ls.list_path), self.inner.tun.silence_stop_seconds);
        let Ok(mut p) = proc::spawn(
            ls.bin.as_os_str(),
            &args,
            Spawn {
                stdin: false,
                stdout: false,
                stderr: true,
                watchdog: true,
            },
        ) else {
            return;
        };
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let me = self.clone();
        let ls2 = ls.clone();
        let secs = self.inner.tun.silence_stop_seconds;
        let task = tokio::spawn(async move {
            if let Some(err) = p.take_stderr() {
                let mut lines = BufReader::new(err).split(b'\n');
                loop {
                    tokio::select! {
                        l = lines.next_segment() => match l {
                            Ok(Some(line)) => {
                                if String::from_utf8_lossy(&line).contains("silence_start") {
                                    me.log(&ls2.id, "warn", "silence", &format!(
                                        "เสียงเงียบนาน {} — ปิดไลฟ์อัตโนมัติ", thai_duration(secs))).await;
                                    me.stop_session(&ls2, "silence");
                                    break;
                                }
                            }
                            _ => break,
                        },
                        _ = &mut cancel_rx => {
                            p.kill_and_reap().await;
                            return;
                        }
                    }
                }
            }
            // Go keeps the watcher running until the session finishes and kills it.
            tokio::select! {
                _ = p.wait() => {}
                _ = &mut cancel_rx => {}
            }
            p.kill_and_reap().await;
        });
        ls.st().silence = Some((cancel_tx, task));
    }

    /// Go `cancelAutoRestart`.
    fn cancel_auto_restart(&self, account_id: &str) {
        let mut m = self.inner.mgr();
        if let Some(t) = m.timers.remove(account_id) {
            t.abort();
            m.restarts.remove(account_id);
        }
    }

    /// Go `finish(ls, reason, detail)`.
    async fn finish(&self, ls: &Arc<Session>, reason: &str, detail: &str) {
        let (auto_stop, silence, resume) = {
            let mut st = ls.st();
            if st.finished {
                return;
            }
            st.finished = true;
            (
                st.auto_stop.take(),
                st.silence.take(),
                st.resume_list.take(),
            )
        };
        if let Some(a) = auto_stop {
            a.abort();
        }
        let state = if reason == "error" {
            "error"
        } else {
            "stopped"
        };
        let mut label = reason_label(reason).to_owned();
        if !detail.is_empty() {
            label.push_str(" · ");
            label.push_str(detail);
        }
        let label = redact(&label, &ls.key);
        let (sid, r, l, st_s) = (
            ls.id.clone(),
            reason.to_owned(),
            label.clone(),
            state.to_owned(),
        );
        let list = ls.list_path.clone();
        self.blocking(move |i| {
            let _ = i.db.conn().execute(
                "UPDATE sessions SET state=?, ended_at=?, end_reason=? WHERE id=?",
                rusqlite::params![st_s, now_iso(), r, sid],
            );
            let lvl = if st_s == "error" { "error" } else { "info" };
            store::session_log(&i.db, &sid, lvl, "end", &l);
            let _ = std::fs::remove_file(&list);
            if let Some(r) = resume {
                let _ = std::fs::remove_file(r);
            }
        })
        .await;
        if let Some((cancel, task)) = silence {
            let _ = cancel.send(());
            let _ = task.await;
        }
        let (sid, acct, name, l) = (
            ls.id.clone(),
            ls.account_id.clone(),
            ls.acct_name.clone(),
            label.clone(),
        );
        let event = reason_event(reason);
        self.blocking(move |i| {
            i.hooks.close_room(&sid);
            if !event.is_empty() {
                i.hooks.notify(event, &name, &l);
            }
            store::audit(&i.db, "live.stop", &acct, &l);
        })
        .await;
        {
            let mut m = self.inner.mgr();
            if m.live
                .get(&ls.account_id)
                .is_some_and(|x| Arc::ptr_eq(x, ls))
            {
                m.live.remove(&ls.account_id);
            }
        }
        self.inner.emit(LiveEvent::Ended {
            session_id: ls.id.clone(),
            account_id: ls.account_id.clone(),
            reason: reason.to_owned(),
            state: state.to_owned(),
            label,
        });
        if reason == "auto_stop" && !self.inner.shutting_down() {
            self.schedule_auto_restart(ls).await;
        }
        ls.done_tx.send_replace(true);
    }

    async fn schedule_auto_restart(&self, ls: &Arc<Session>) {
        let acct = ls.account_id.clone();
        let a = self
            .blocking(move |i| store::load_account(&i.db, &acct).ok())
            .await;
        let Some(secs) = a.and_then(|a| a.auto_restart_seconds).filter(|s| *s > 0) else {
            return;
        };
        let d = Duration::from_secs(secs as u64);
        let acct = ls.account_id.clone();
        let old_sid = ls.id.clone();
        let name = ls.acct_name.clone();
        let me = self.clone();
        let at = Utc::now() + chrono::Duration::seconds(secs);
        {
            let mut m = self.inner.mgr();
            let a2 = acct.clone();
            let task = tokio::spawn(async move {
                tokio::time::sleep(d).await;
                {
                    let mut m = me.inner.mgr();
                    m.restarts.remove(&a2);
                    m.timers.remove(&a2);
                }
                if me.inner.shutting_down() {
                    return;
                }
                if let Err(e) = me.start(&a2, false).await {
                    me.log(
                        &old_sid,
                        "error",
                        "auto",
                        &format!("เปิดไลฟ์รอบใหม่ไม่สำเร็จ — ปิดการเปิดรอบใหม่อัตโนมัติ: {}", e.message),
                    )
                    .await;
                    let msg = format!("เปิดไลฟ์รอบใหม่ไม่สำเร็จ: {}", e.message);
                    let n = name.clone();
                    me.blocking(move |i| i.hooks.notify("restart_failed", &n, &msg))
                        .await;
                    me.inner.emit(LiveEvent::AutoRestartFailed {
                        account_id: a2,
                        error: e.message,
                    });
                }
            });
            m.restarts.insert(acct.clone(), at);
            m.timers.insert(acct.clone(), task.abort_handle());
        }
        self.log(
            &ls.id,
            "info",
            "auto",
            &format!("จะเปิดไลฟ์รอบใหม่ใน {}", thai_duration(secs)),
        )
        .await;
        self.inner.emit(LiveEvent::AutoRestartScheduled {
            account_id: acct,
            at: format_iso(at),
        });
    }
}

async fn sleep_until_opt(d: Option<tokio::time::Instant>) {
    match d {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// The blocking half of Go `Start`: checks in Go's order, the playlist file, warnings, the
/// session row and the "prepare" log line.
fn prepare_start(i: &Inner, account_id: &str) -> Result<Prepared, StartError> {
    let db = &i.db;
    let a = store::load_account(db, account_id)
        .map_err(|_| StartError::bad("ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้"))?;
    let mut warnings = Vec::new();
    let mut key = String::new();
    let target = if a.target_mode == "test" {
        let dir = i.data_dir.join("test-output");
        let _ = std::fs::create_dir_all(&dir);
        let name = format!(
            "{}-{}.flv",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            safe_name(&a.display_name())
        );
        lossy(&dir.join(name))
    } else {
        key = i.vault.open(&a.stream_key_enc);
        if a.rtmp_url.trim().is_empty() || key.is_empty() {
            return Err(StartError::bad(
                "NO_STREAM_TARGET",
                "ยังไม่ได้ใส่ Server URL และ Stream key ของบัญชีนี้",
            ));
        }
        rtmp_target(&a.rtmp_url, &key)
    };
    if a.playlist_id.is_empty() {
        return Err(StartError::bad("NO_PLAYLIST", "ยังไม่ได้เลือกเพลย์ลิสต์ที่จะไลฟ์"));
    }
    let (clips, pl_name) = store::load_clips(db, &a.playlist_id)
        .map_err(|_| StartError::bad("NO_PLAYLIST", "ไม่พบเพลย์ลิสต์ที่เลือก"))?;
    if clips.is_empty() {
        return Err(StartError::bad("EMPTY_PLAYLIST", "เพลย์ลิสต์นี้ยังไม่มีคลิป"));
    }
    for c in &clips {
        if std::fs::metadata(&c.path).is_err() {
            return Err(StartError::bad(
                "CLIP_MISSING",
                &format!("ไม่พบไฟล์วิดีโอ {}", c.name),
            ));
        }
    }
    let Some(bin) = tools::ffmpeg_path(db) else {
        return Err(StartError::bad(
            "FFMPEG_MISSING",
            "ไม่พบโปรแกรม ffmpeg — ตั้งค่าที่หน้า ตั้งค่า",
        ));
    };
    let (active, dup) = {
        let m = i.mgr();
        let mut dup = None;
        'outer: for (acct, ls) in m.live.iter() {
            if acct == account_id {
                continue;
            }
            for other in &ls.clips {
                for c in &clips {
                    if c.video_id == other.video_id {
                        dup = Some(c.name.clone());
                        break 'outer;
                    }
                }
            }
        }
        (m.live.len(), dup)
    };
    if active == CONCURRENT_LIVE_WARN_AT {
        warnings.push(format!(
            "ห้องนี้ทำให้มีไลฟ์พร้อมกัน {} บัญชี — เปิดหลายห้องพร้อมกันเสี่ยงถูก TikTok ระงับ และเครื่องหรือเน็ตอาจไม่พอ",
            CONCURRENT_LIVE_WARN_AT + 1
        ));
    }

    let sid = new_id();
    let tmp = i.data_dir.join("tmp");
    let list_path = tmp.join(format!("{sid}.txt"));
    let _ = std::fs::create_dir_all(&tmp);
    std::fs::write(
        &list_path,
        concat_list(clips.iter().map(|c| c.path.as_str())),
    )
    .map_err(|e| StartError::internal(proc::path_error_text("open", &list_path, &e)))?;
    let opts = store::load_options(db, account_id);
    let mut encode_mode = a.encode_mode.clone();
    let mut overlay = None;
    if !opts.overlay.path.is_empty() && std::fs::metadata(&opts.overlay.path).is_ok() {
        overlay = Some(opts.overlay.clone());
        encode_mode = "encode".into(); // an overlay has to be drawn into the picture
    }
    if let Some(d) = dup {
        warnings.push(format!(
            "คลิป {d} กำลังออกอากาศอยู่ในอีกห้อง — คลิปซ้ำกันหลายห้องเสี่ยงถูก TikTok มองว่าเป็นเนื้อหาซ้ำ"
        ));
    }
    if opts.ai_reply && i.vault.open(&db.get_setting("ai_key")).is_empty() {
        warnings.push("เปิด AI ตอบแชทไว้ แต่ยังไม่ได้ใส่ API key — AI จะยังไม่ตอบ".into());
    }
    let hub = i.hooks.hub_account_name(account_id);
    if let (Some(hub), false) = (&hub, a.has_cookie()) {
        warnings.push(format!(
            "บัญชีนี้ยังไม่ได้เชื่อม TikTok — บัญชีกลาง {hub} จะตอบคอมเมนต์ให้ แต่ปักหมุดและยอดขายใช้ไม่ได้"
        ));
    } else if (opts.keyword_reply || opts.ai_reply) && !a.has_cookie() {
        warnings.push("บัญชีนี้ยังไม่ได้เชื่อม TikTok — ไลฟ์นี้จะไม่มีการอ่านหรือตอบแชท".into());
    }
    if encode_mode == "copy"
        && let Some(w) = store::clip_format_warning(db, &clips)
    {
        warnings.push(w);
    }
    let insert = db.conn().execute(
        "INSERT INTO sessions(id,account_id,account_name,playlist_id,playlist_name,state,started_at) VALUES(?,?,?,?,?,?,?)",
        rusqlite::params![sid, account_id, a.display_name(), a.playlist_id, pl_name, "starting", now_iso()],
    );
    if let Err(e) = insert {
        let _ = std::fs::remove_file(&list_path);
        return Err(StartError::internal(e));
    }
    let mode = if a.encode_mode == "encode" {
        format!("เข้ารหัสใหม่ (libx264 {ENCODE_PRESET})")
    } else {
        "ส่งต่อไฟล์ตรง (copy)".to_owned()
    };
    let dest = if a.target_mode == "test" {
        format!(
            "ไฟล์ทดสอบ {}",
            std::path::Path::new(&target)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
    } else {
        "เซิร์ฟเวอร์ RTMP".to_owned()
    };
    store::session_log(
        db,
        &sid,
        "info",
        "prepare",
        &format!(
            "เตรียมเพลย์ลิสต์ \"{pl_name}\" {} คลิป · โหมด {mode} · ปลายทาง {dest}",
            clips.len()
        ),
    );
    Ok(Prepared {
        account: a,
        clips,
        sid,
        list_path,
        bin,
        target,
        key,
        encode_mode,
        overlay,
        silence_stop: opts.silence_stop,
        warnings,
        pl_name,
    })
}
