//! The bookkeeping half of Go's stream `manager` (stream.go): one live per account, start
//! checks and warnings, sessions/logs/audit rows, auto-stop and auto-restart timers, status for
//! the screens. Running ffmpeg is behind [`crate::media::MediaBackend::start_push`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::params;

use crate::app::{App, lock};
use crate::gojson::J;
use crate::media::{PushEvents, PushHandle, PushSpec};
use crate::model::{Clip, load_cues, sql_err};
use crate::resp::{self, Resp};
use crate::text::{safe_name, thai_duration};

/// AutoTab.tsx limits (stream.go constants).
pub const AUTO_STOP_MIN_SECONDS: i64 = 60;
pub const AUTO_RESTART_MIN_SECONDS: i64 = 30;
pub const AUTO_MAX_SECONDS: i64 = 86400;
/// Warn when this start is the one past 3 lives at once.
pub const CONCURRENT_LIVE_WARN_AT: usize = 3;

/// Go `liveSession` (the parts the server keeps).
pub struct LiveSession {
    pub id: String,
    pub account_id: String,
    pub started_at: DateTime<Utc>,
    pub clips: Vec<Clip>,
    pub acct_name: String,
    push: Mutex<Option<Arc<dyn PushHandle>>>,
    auto_stop: Mutex<Option<tokio::task::AbortHandle>>,
    finished: AtomicBool,
}

#[derive(Default)]
struct MgrInner {
    live: HashMap<String, Arc<LiveSession>>,
    /// Every session started and not yet finished, by session id (the supervisor reports by id,
    /// possibly before the session is in `live`).
    by_sid: HashMap<String, Arc<LiveSession>>,
    restarts: HashMap<String, DateTime<Utc>>,
    timers: HashMap<String, tokio::task::AbortHandle>,
}

/// Go `manager`.
#[derive(Default)]
pub struct Manager {
    inner: Mutex<MgrInner>,
}

impl Manager {
    /// Go `activeCount`.
    pub fn active_count(&self) -> usize {
        lock(&self.inner).live.len()
    }

    /// Go `isLive`.
    pub fn is_live(&self, account_id: &str) -> bool {
        lock(&self.inner).live.contains_key(account_id)
    }

    /// Go `videoAiring`.
    pub fn video_airing(&self, vid: &str) -> bool {
        lock(&self.inner)
            .live
            .values()
            .any(|ls| ls.clips.iter().any(|c| c.video_id == vid))
    }

    /// Account ids that are live now.
    pub fn live_accounts(&self) -> Vec<String> {
        lock(&self.inner).live.keys().cloned().collect()
    }

    /// Session ids of lives that have clips (for `playlistAiring`).
    pub fn live_session_ids_with_clips(&self) -> Vec<String> {
        lock(&self.inner)
            .live
            .values()
            .filter(|ls| !ls.clips.is_empty())
            .map(|ls| ls.id.clone())
            .collect()
    }

    fn duplicate_clip(&self, account_id: &str, clips: &[Clip]) -> String {
        let g = lock(&self.inner);
        for (acct, ls) in &g.live {
            if acct == account_id {
                continue;
            }
            for other in &ls.clips {
                for c in clips {
                    if c.video_id == other.video_id {
                        return c.name.clone();
                    }
                }
            }
        }
        String::new()
    }
}

/// Go `startError` (400 with its code) or any other error (500 START_FAILED).
pub enum StartError {
    Coded(&'static str, String),
    Other(String),
}

impl StartError {
    fn coded(code: &'static str, msg: impl Into<String>) -> StartError {
        StartError::Coded(code, msg.into())
    }

    pub fn message(&self) -> &str {
        match self {
            StartError::Coded(_, m) | StartError::Other(m) => m,
        }
    }
}

/// The server's side of the supervisor callbacks.
struct Events {
    app: Weak<App>,
}

impl PushEvents for Events {
    fn log(&self, sid: &str, level: &str, stage: &str, message: &str) {
        if let Some(a) = self.app.upgrade() {
            a.logf(sid, level, stage, message);
        }
    }

    fn went_live(&self, sid: &str) {
        if let Some(a) = self.app.upgrade() {
            let _ = a
                .conn()
                .execute("UPDATE sessions SET state='live' WHERE id=?", [sid]);
            a.logf(sid, "info", "live", "ส่งภาพขึ้นไลฟ์แล้ว");
        }
    }

    fn clips_played(&self, sid: &str, n: i64) {
        if let Some(a) = self.app.upgrade() {
            let _ = a.conn().execute(
                "UPDATE sessions SET clips_played=? WHERE id=?",
                params![n, sid],
            );
        }
    }

    fn pins_fired(&self, sid: &str, n: i64) {
        if let Some(a) = self.app.upgrade() {
            let _ = a.conn().execute(
                "UPDATE sessions SET pins_fired=? WHERE id=?",
                params![n, sid],
            );
        }
    }

    fn pin(&self, sid: &str, account_id: &str, op: &str, product_id: &str) {
        if let Some(a) = self.app.upgrade()
            && a.options(account_id).auto_pin
        {
            a.enqueue_pin(sid, op, product_id);
        }
    }

    fn finished(&self, sid: &str, reason: &str, detail: &str) {
        if let Some(a) = self.app.upgrade() {
            let ls = lock(&a.mgr.inner).by_sid.get(sid).cloned();
            if let Some(ls) = ls {
                a.finish(&ls, reason, detail);
            }
        }
    }
}

impl App {
    /// Go `m.logf`.
    pub fn logf(&self, sid: &str, level: &str, stage: &str, message: &str) {
        let _ = self.conn().execute(
            "INSERT INTO session_logs(session_id,at,level,stage,message) VALUES(?,?,?,?,?)",
            params![sid, phang_core::now_iso(), level, stage, message],
        );
    }

    /// Go `loadClips`.
    pub fn load_clips(&self, playlist_id: &str) -> Option<(Vec<Clip>, String)> {
        let c = self.conn();
        let name: String = c
            .query_row(
                "SELECT name FROM playlists WHERE id=?",
                [playlist_id],
                |r| r.get(0),
            )
            .ok()?;
        let mut st = c
            .prepare("SELECT i.id, v.id, v.filename, v.path, v.duration_sec FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.playlist_id=? ORDER BY i.position")
            .ok()?;
        let rows = st
            .query_map([playlist_id], |r| {
                Ok(Clip {
                    item_id: r.get(0)?,
                    video_id: r.get(1)?,
                    name: r.get(2)?,
                    path: r.get(3)?,
                    duration: r.get(4)?,
                    cues: Vec::new(),
                })
            })
            .ok()?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.ok()?);
        }
        drop(st);
        for clip in &mut out {
            clip.cues = load_cues(&c, &clip.item_id);
        }
        Some((out, name))
    }

    /// Go `clipFormatWarning`.
    fn clip_format_warning(&self, clips: &[Clip]) -> String {
        let mut formats: Vec<String> = Vec::new();
        let c = self.conn();
        for clip in clips {
            if let Ok((w, h, vc, ac)) = c.query_row(
                "SELECT width,height,vcodec,acodec FROM videos WHERE id=?",
                [&clip.video_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            ) {
                let f = format!("{w}x{h} {vc} {ac}");
                if !formats.contains(&f) {
                    formats.push(f);
                }
            }
        }
        if formats.len() > 1 {
            "คลิปในเพลย์ลิสต์มีขนาด/รูปแบบต่างกัน — โหมดส่งต่อไฟล์ตรงอาจภาพค้างตอนเปลี่ยนคลิป แนะนำกด “เตรียมคลิป” ในคลังวิดีโอ หรือเปลี่ยนเป็นเข้ารหัสใหม่".to_string()
        } else {
            String::new()
        }
    }

    /// Go `manager.Start`. Returns the session id and the warnings (empty = Go's nil).
    pub fn start_live(
        &self,
        account_id: &str,
        manual: bool,
    ) -> Result<(String, Vec<String>), StartError> {
        {
            let mut g = lock(&self.mgr.inner);
            if let Some(ls) = g.live.get(account_id) {
                return Ok((ls.id.clone(), Vec::new()));
            }
            if manual && let Some(t) = g.timers.remove(account_id) {
                t.abort();
                g.restarts.remove(account_id);
            }
        }
        let Some(a) = self.load_account(account_id) else {
            return Err(StartError::coded("ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้"));
        };
        let mut warnings: Vec<String> = Vec::new();
        let target = if a.target_mode == "test" {
            let dir = self.data_path(&["test-output"]);
            let _ = std::fs::create_dir_all(&dir);
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
            crate::gopath::join(&[
                &dir,
                &format!("{stamp}-{}.flv", safe_name(&a.display_name())),
            ])
        } else {
            let key = self.vault.open(&a.stream_key_enc);
            if a.rtmp_url.trim().is_empty() || key.is_empty() {
                return Err(StartError::coded(
                    "NO_STREAM_TARGET",
                    "ยังไม่ได้ใส่ Server URL และ Stream key ของบัญชีนี้",
                ));
            }
            format!(
                "{}/{}",
                a.rtmp_url.trim().trim_end_matches('/'),
                key.trim_start_matches('/')
            )
        };
        if a.playlist_id.is_empty() {
            return Err(StartError::coded("NO_PLAYLIST", "ยังไม่ได้เลือกเพลย์ลิสต์ที่จะไลฟ์"));
        }
        let Some((clips, pl_name)) = self.load_clips(&a.playlist_id) else {
            return Err(StartError::coded("NO_PLAYLIST", "ไม่พบเพลย์ลิสต์ที่เลือก"));
        };
        if clips.is_empty() {
            return Err(StartError::coded("EMPTY_PLAYLIST", "เพลย์ลิสต์นี้ยังไม่มีคลิป"));
        }
        for c in &clips {
            if std::fs::metadata(&c.path).is_err() {
                return Err(StartError::coded(
                    "CLIP_MISSING",
                    format!("ไม่พบไฟล์วิดีโอ {}", c.name),
                ));
            }
        }
        let bin = self.ffmpeg();
        if bin.is_empty() {
            return Err(StartError::coded(
                "FFMPEG_MISSING",
                "ไม่พบโปรแกรม ffmpeg — ตั้งค่าที่หน้า ตั้งค่า",
            ));
        }
        if self.mgr.active_count() == CONCURRENT_LIVE_WARN_AT {
            warnings.push(format!(
                "ห้องนี้ทำให้มีไลฟ์พร้อมกัน {} บัญชี — เปิดหลายห้องพร้อมกันเสี่ยงถูก TikTok ระงับ และเครื่องหรือเน็ตอาจไม่พอ",
                CONCURRENT_LIVE_WARN_AT + 1
            ));
        }

        let sid = phang_core::new_id();
        let list_path = self.data_path(&["tmp", &format!("{sid}.txt")]);
        let _ = std::fs::create_dir_all(crate::gopath::dir(&list_path));
        let mut list = String::new();
        for c in &clips {
            list.push_str(&format!("file '{}'\n", c.path.replace('\'', "'\\''")));
        }
        if let Err(e) = std::fs::write(&list_path, list) {
            return Err(StartError::Other(format!(
                "open {list_path}: {}",
                crate::media::errno_text(&e)
            )));
        }
        let opts = self.options(account_id);
        let mut encode_mode = a.encode_mode.clone();
        let mut overlay = None;
        if !opts.overlay.path.is_empty() && std::fs::metadata(&opts.overlay.path).is_ok() {
            overlay = Some(opts.overlay.clone());
            encode_mode = "encode".to_string();
        }
        let dup = self.mgr.duplicate_clip(account_id, &clips);
        if !dup.is_empty() {
            warnings.push(format!(
                "คลิป {dup} กำลังออกอากาศอยู่ในอีกห้อง — คลิปซ้ำกันหลายห้องเสี่ยงถูก TikTok มองว่าเป็นเนื้อหาซ้ำ"
            ));
        }
        if opts.ai_reply && self.ai_config().1.is_empty() {
            warnings.push("เปิด AI ตอบแชทไว้ แต่ยังไม่ได้ใส่ API key — AI จะยังไม่ตอบ".to_string());
        }
        let hub = self.hub_for(account_id).1;
        if let Some(hub_acct) = hub.as_ref().filter(|_| !a.has_cookie()) {
            warnings.push(format!(
                "บัญชีนี้ยังไม่ได้เชื่อม TikTok — บัญชีกลาง {} จะตอบคอมเมนต์ให้ แต่ปักหมุดและยอดขายใช้ไม่ได้",
                hub_acct.display_name()
            ));
        } else if (opts.keyword_reply || opts.ai_reply) && !a.has_cookie() {
            warnings.push("บัญชีนี้ยังไม่ได้เชื่อม TikTok — ไลฟ์นี้จะไม่มีการอ่านหรือตอบแชท".to_string());
        }
        if encode_mode == "copy" {
            let w = self.clip_format_warning(&clips);
            if !w.is_empty() {
                warnings.push(w);
            }
        }
        let args = self.media.push_args(
            &list_path,
            &target,
            &encode_mode,
            a.target_mode == "test",
            overlay.as_ref(),
        );
        let ls = Arc::new(LiveSession {
            id: sid.clone(),
            account_id: account_id.to_string(),
            started_at: Utc::now(),
            clips: clips.clone(),
            acct_name: a.display_name(),
            push: Mutex::new(None),
            auto_stop: Mutex::new(None),
            finished: AtomicBool::new(false),
        });
        if let Err(e) = self.conn().execute(
            "INSERT INTO sessions(id,account_id,account_name,playlist_id,playlist_name,state,started_at) VALUES(?,?,?,?,?,?,?)",
            params![sid, account_id, a.display_name(), a.playlist_id, pl_name, "starting", phang_core::now_iso()],
        ) {
            return Err(StartError::Other(sql_err(&e)));
        }
        let mode = if a.encode_mode == "encode" {
            format!("เข้ารหัสใหม่ (libx264 {})", crate::media::ENCODE_PRESET)
        } else {
            "ส่งต่อไฟล์ตรง (copy)".to_string()
        };
        let dest = if a.target_mode == "test" {
            format!("ไฟล์ทดสอบ {}", crate::gopath::base(&target))
        } else {
            "เซิร์ฟเวอร์ RTMP".to_string()
        };
        self.logf(
            &sid,
            "info",
            "prepare",
            &format!(
                "เตรียมเพลย์ลิสต์ \"{pl_name}\" {} คลิป · โหมด {mode} · ปลายทาง {dest}",
                clips.len()
            ),
        );
        lock(&self.mgr.inner)
            .by_sid
            .insert(sid.clone(), Arc::clone(&ls));
        let spec = PushSpec {
            session_id: sid.clone(),
            account_id: account_id.to_string(),
            bin: bin.clone(),
            args,
            list_path,
            clips,
            silence_stop: opts.silence_stop,
        };
        let events: Arc<dyn PushEvents> = Arc::new(Events {
            app: Arc::downgrade(&self.arc()),
        });
        let push = match self.media.start_push(spec, events) {
            Ok(p) => p,
            Err(e) => {
                self.finish(&ls, "error", &format!("เปิด ffmpeg ไม่ได้: {e}"));
                return Err(StartError::coded("FFMPEG_START_FAILED", "เปิด ffmpeg ไม่ได้"));
            }
        };
        *lock(&ls.push) = Some(push);
        if !ls.finished.load(Ordering::SeqCst) {
            lock(&self.mgr.inner)
                .live
                .insert(account_id.to_string(), Arc::clone(&ls));
        }
        if let Some(secs) = a.auto_stop_seconds.filter(|s| *s > 0) {
            let me = self.arc();
            let ls2 = Arc::clone(&ls);
            let h = self.rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs as u64)).await;
                me.stop_session(&ls2, "auto_stop");
            });
            *lock(&ls.auto_stop) = Some(h.abort_handle());
            self.logf(
                &sid,
                "info",
                "auto",
                &format!("ตั้งปิดไลฟ์อัตโนมัติเมื่อครบ {}", thai_duration(secs)),
            );
        }
        self.open_room(&sid, &a);
        self.notify(
            "started",
            &a.display_name(),
            &format!("เริ่มไลฟ์เพลย์ลิสต์ \"{pl_name}\""),
        );
        self.audit("live.start", account_id, &pl_name);
        Ok((sid, warnings))
    }

    /// Go `stopSession`.
    pub fn stop_session(&self, ls: &Arc<LiveSession>, reason: &str) {
        let push = lock(&ls.push).clone();
        if let Some(p) = push {
            p.stop(reason);
        }
    }

    /// Go `manager.Stop`: `false` when the account is not live.
    pub fn mgr_stop(&self, account_id: &str) -> bool {
        let ls = {
            let mut g = lock(&self.mgr.inner);
            if let Some(t) = g.timers.remove(account_id) {
                t.abort();
                g.restarts.remove(account_id);
            }
            g.live.get(account_id).cloned()
        };
        match ls {
            Some(ls) => {
                self.stop_session(&ls, "manual");
                true
            }
            None => false,
        }
    }

    /// Go `StopAll` (shutdown): stop every live and wait up to 5 s for each ffmpeg to exit.
    pub fn stop_all(&self) {
        let list: Vec<Arc<LiveSession>> = {
            let mut g = lock(&self.mgr.inner);
            for (_, t) in g.timers.drain() {
                t.abort();
            }
            g.live.values().cloned().collect()
        };
        for ls in &list {
            self.stop_session(ls, "shutdown");
        }
        for ls in &list {
            for _ in 0..50 {
                let done = lock(&ls.push).as_ref().is_none_or(|p| p.exited());
                if done {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// Go `finish`.
    pub fn finish(&self, ls: &Arc<LiveSession>, reason: &str, detail: &str) {
        if ls.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(h) = lock(&ls.auto_stop).take() {
            h.abort();
        }
        let state = if reason == "error" {
            "error"
        } else {
            "stopped"
        };
        let _ = self.conn().execute(
            "UPDATE sessions SET state=?, ended_at=?, end_reason=? WHERE id=?",
            params![state, phang_core::now_iso(), reason, ls.id],
        );
        let mut label = match reason {
            "manual" => "ปิดไลฟ์โดยผู้ใช้",
            "auto_stop" => "ปิดไลฟ์อัตโนมัติเมื่อครบเวลา",
            "silence" => "ปิดไลฟ์เพราะเสียงเงียบนาน",
            "shutdown" => "ปิดแอป",
            "error" => "ไลฟ์หยุดเพราะเกิดข้อผิดพลาด",
            _ => "",
        }
        .to_string();
        if !detail.is_empty() {
            label.push_str(" · ");
            label.push_str(detail);
        }
        let lvl = if state == "error" { "error" } else { "info" };
        self.logf(&ls.id, lvl, "end", &label);
        let _ = std::fs::remove_file(self.data_path(&["tmp", &format!("{}.txt", ls.id)]));
        self.close_room(&ls.id);
        let event = match reason {
            "manual" | "shutdown" => "stopped",
            "auto_stop" => "auto_stopped",
            "silence" => "silence_stopped",
            "error" => "errored",
            _ => "",
        };
        if !event.is_empty() {
            self.notify(event, &ls.acct_name, &label);
        }
        self.audit("live.stop", &ls.account_id, &label);
        {
            let mut g = lock(&self.mgr.inner);
            if g.live
                .get(&ls.account_id)
                .is_some_and(|x| Arc::ptr_eq(x, ls))
            {
                g.live.remove(&ls.account_id);
            }
            g.by_sid.remove(&ls.id);
        }
        if reason == "auto_stop"
            && let Some(a) = self.load_account(&ls.account_id)
            && let Some(secs) = a.auto_restart_seconds.filter(|s| *s > 0)
        {
            let acct = ls.account_id.clone();
            let old_sid = ls.id.clone();
            let name = ls.acct_name.clone();
            let me = self.arc();
            let mut g = lock(&self.mgr.inner);
            g.restarts
                .insert(acct.clone(), Utc::now() + chrono::Duration::seconds(secs));
            let acct2 = acct.clone();
            let h = self.rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs as u64)).await;
                let me2 = Arc::clone(&me);
                let _ = tokio::task::spawn_blocking(move || {
                    {
                        let mut g = lock(&me2.mgr.inner);
                        g.restarts.remove(&acct2);
                        g.timers.remove(&acct2);
                    }
                    if let Err(e) = me2.start_live(&acct2, false) {
                        me2.logf(
                            &old_sid,
                            "error",
                            "auto",
                            &format!(
                                "เปิดไลฟ์รอบใหม่ไม่สำเร็จ — ปิดการเปิดรอบใหม่อัตโนมัติ: {}",
                                e.message()
                            ),
                        );
                        me2.notify(
                            "restart_failed",
                            &name,
                            &format!("เปิดไลฟ์รอบใหม่ไม่สำเร็จ: {}", e.message()),
                        );
                    }
                })
                .await;
            });
            g.timers.insert(acct, h.abort_handle());
            drop(g);
            self.logf(
                &ls.id,
                "info",
                "auto",
                &format!("จะเปิดไลฟ์รอบใหม่ใน {}", thai_duration(secs)),
            );
        }
    }

    /// Go `manager.Status`: the live status JSON (or none) and the next auto restart time.
    pub fn live_status(&self, account_id: &str) -> (Option<J>, String) {
        let (ls, restart) = {
            let g = lock(&self.mgr.inner);
            (
                g.live.get(account_id).cloned(),
                g.restarts.get(account_id).copied(),
            )
        };
        let next = restart.map_or(String::new(), phang_core::ids::format_iso);
        let Some(ls) = ls else {
            return (None, next);
        };
        let st = lock(&ls.push)
            .as_ref()
            .map(|p| p.status())
            .unwrap_or_default();
        let state = if st.state.is_empty() {
            "starting".to_string()
        } else {
            st.state.clone()
        };
        let (mut clip_name, mut clip_dur, mut next_pin, mut next_in) =
            (String::new(), 0.0, String::new(), 0.0);
        if let Some(c) = ls.clips.get(st.clip_index) {
            clip_name = c.name.clone();
            clip_dur = c.duration;
            let mut best = -1.0f64;
            for cue in &c.cues {
                let d = cue.offset_seconds as f64 - st.clip_offset;
                if d > 0.0 && (best < 0.0 || d < best) {
                    best = d;
                    next_pin = cue.product.clone();
                }
            }
            if best > 0.0 {
                next_in = best;
            }
        }
        let j = J::obj([
            ("sessionId", J::str(&ls.id)),
            ("accountId", J::str(account_id)),
            ("state", J::str(state)),
            (
                "startedAt",
                J::str(phang_core::ids::format_iso(ls.started_at)),
            ),
            ("clipIndex", J::uint(st.clip_index)),
            ("clipCount", J::uint(ls.clips.len())),
            ("clipName", J::str(clip_name)),
            ("clipOffset", J::float(st.clip_offset)),
            ("clipDuration", J::float(clip_dur)),
            ("loops", J::int(st.loops)),
            ("pinned", J::str(&st.pinned)),
            ("nextPin", J::str(next_pin)),
            ("nextPinIn", J::float(next_in)),
        ]);
        (Some(j), next)
    }

    pub fn h_start_live(&self, id: &str) -> Resp {
        match self.start_live(id, true) {
            Ok((sid, warnings)) => resp::json(
                201,
                &J::map([
                    ("sessionId", J::str(sid)),
                    (
                        "warnings",
                        if warnings.is_empty() {
                            J::Null
                        } else {
                            J::strs(warnings)
                        },
                    ),
                ]),
            ),
            Err(StartError::Coded(code, msg)) => resp::api_err(400, code, &msg),
            Err(StartError::Other(msg)) => resp::api_err(500, "START_FAILED", &msg),
        }
    }

    pub fn h_stop_live(&self, id: &str) -> Resp {
        if !self.mgr_stop(id) {
            return resp::api_err(409, "NOT_LIVE", "บัญชีนี้ไม่ได้ไลฟ์อยู่");
        }
        resp::empty(204)
    }

    pub fn h_live_all(&self) -> Resp {
        let mut out = Vec::new();
        for id in self.mgr.live_accounts() {
            if let (Some(st), _) = self.live_status(&id) {
                out.push(st);
            }
        }
        resp::json(200, &J::map([("items", J::Arr(out))]))
    }

    /// Go `playlistAiring`.
    pub fn playlist_airing(&self, pid: &str) -> bool {
        for sid in self.mgr.live_session_ids_with_clips() {
            let cur: String = self
                .conn()
                .query_row("SELECT playlist_id FROM sessions WHERE id=?", [&sid], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            if cur == pid {
                return true;
            }
        }
        false
    }
}
