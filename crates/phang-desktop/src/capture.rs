//! Live snapshots: every few seconds (each channel has its own [`Settings`], 30 s by default) the shared reply
//! account's page for each live (its hub window) is saved as a JPEG, so the seller can look back
//! at how many people were watching and what they commented at that moment.
//!
//! Files: `<root>/@<handle>/<YYYY-MM-DD>/<HH-MM-SS>.jpg` (local time), where `<root>` is the
//! folder the seller picked or `<data>/captures`. Kept for the seller's chosen number of days, or
//! until they delete them.
//!
//! A snapshot is never dropped because of the picked folder: when it is gone (an unplugged drive)
//! or the system refuses it (macOS privacy: Desktop, Documents, Downloads, external drives), the
//! snapshot goes to `<data>/captures` instead and the live's [`LiveStatus`] says why; the first
//! refusal of a run opens the system page where the seller allows it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate};
use phang_faces::Picture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::WebviewWindow;

use crate::app::{Shell, lock};
use crate::hosts::Area;
use crate::ids;

/// Capture intervals the seller can pick (seconds).
pub const EVERY_CHOICES: &[u64] = &[15, 30, 60, 300];
/// How many days snapshots are kept; 0 = until the seller deletes them.
pub const KEEP_CHOICES: &[u64] = &[0, 7, 30, 90];
/// The settings file in the data folder.
pub const SETTINGS_FILE: &str = "capture-settings.json";

/// One channel's snapshot settings (desktop app only, so kept next to the database rather than in
/// it, see [`AllSettings`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    pub every_seconds: u64,
    pub keep_days: u64,
    /// The folder the seller picked for snapshots (absolute); `None` = `<data>/captures`. Set only
    /// through the folder picker, cleared with `{"customFolder": null}`.
    pub custom_folder: Option<PathBuf>,
    /// Keep a copy of each snapshot on this computer too (they always go to the cloud when that
    /// is on; with it off, they stay here only until sent).
    pub keep_local: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            every_seconds: 30,
            keep_days: 0,
            custom_folder: None,
            keep_local: true,
        }
    }
}

impl Settings {
    /// Values outside the choices fall back to the defaults.
    pub fn normalized(mut self) -> Self {
        let d = Self::default();
        if !EVERY_CHOICES.contains(&self.every_seconds) {
            self.every_seconds = d.every_seconds;
        }
        if !KEEP_CHOICES.contains(&self.keep_days) {
            self.keep_days = d.keep_days;
        }
        if self
            .custom_folder
            .as_ref()
            .is_some_and(|f| !f.is_absolute())
        {
            self.custom_folder = None;
        }
        self
    }

    /// Applies the fields of `patch` that are present and of the right type.
    pub fn patched(mut self, patch: &Value) -> Self {
        if let Some(v) = patch.get("enabled").and_then(Value::as_bool) {
            self.enabled = v;
        }
        if let Some(v) = patch.get("everySeconds").and_then(Value::as_u64) {
            self.every_seconds = v;
        }
        if let Some(v) = patch.get("keepDays").and_then(Value::as_u64) {
            self.keep_days = v;
        }
        if let Some(v) = patch.get("keepLocal").and_then(Value::as_bool) {
            self.keep_local = v;
        }
        // A path can't be set from the page (only the native folder picker sets one), only cleared.
        if patch.get("customFolder").is_some_and(Value::is_null) {
            self.custom_folder = None;
        }
        self.normalized()
    }

    pub fn every(&self) -> Duration {
        Duration::from_secs(self.every_seconds)
    }

    /// The folder every channel's snapshots go into: the picked one, else `<data>/captures`.
    pub fn root(&self, data_dir: &Path) -> PathBuf {
        self.custom_folder
            .clone()
            .unwrap_or_else(|| data_dir.join(DIR))
    }
}

/// Every channel's settings. The top level of the file is what all channels shared before each had
/// its own; a channel that was never set up apart still follows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllSettings {
    #[serde(flatten)]
    pub shared: Settings,
    /// By lower-case @name, without the @.
    #[serde(default)]
    pub own: BTreeMap<String, Settings>,
}

impl AllSettings {
    /// What is in force for one channel.
    pub fn of(&self, handle: &str) -> &Settings {
        self.own.get(&handle.to_lowercase()).unwrap_or(&self.shared)
    }

    /// Applies `patch` (see [`Settings::patched`]) to the channels in its `for` (a list of @names),
    /// each first set like the channel in `like` when that is given; without `for`, to the shared
    /// settings. Names that aren't @names are left out.
    pub fn patched(mut self, patch: &Value) -> Self {
        let Some(list) = patch.get("for") else {
            self.shared = self.shared.patched(patch);
            return self;
        };
        let like = patch
            .get("like")
            .and_then(Value::as_str)
            .map(|h| self.of(h).clone());
        for h in list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|h| ids::is_handle(h))
        {
            let from = like.clone().unwrap_or_else(|| self.of(h).clone());
            self.own.insert(h.to_lowercase(), from.patched(patch));
        }
        self
    }

    /// Every folder snapshots go to now.
    pub fn roots(&self, data_dir: &Path) -> BTreeSet<PathBuf> {
        std::iter::once(&self.shared)
            .chain(self.own.values())
            .map(|s| s.root(data_dir))
            .collect()
    }

    /// How long the channel folder `name` under `root` is kept; 0 (for ever) when that channel's
    /// snapshots go to another folder now.
    fn keep_days(&self, data_dir: &Path, root: &Path, name: &str) -> u64 {
        let s = self.of(name.strip_prefix('@').unwrap_or(""));
        if s.root(data_dir) == root {
            s.keep_days
        } else {
            0
        }
    }

    /// The stored settings, or the defaults when there are none (or they don't parse).
    pub fn load(data_dir: &Path) -> Self {
        let mut all = std::fs::read(data_dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default();
        all.shared = all.shared.normalized();
        all.own = all
            .own
            .into_iter()
            .map(|(h, s)| (h, s.normalized()))
            .collect();
        all
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(data_dir.join(SETTINGS_FILE), json).map_err(|e| e.to_string())
    }
}

/// The folder under the data folder that holds every capture unless the seller picked another.
pub const DIR: &str = "captures";

/// One channel's folder under `root`: `@<handle>`, or `live-<session>` for a handle that isn't
/// one (never a path outside `root`).
pub fn channel_dir(root: &Path, handle: &str, session_id: &str) -> PathBuf {
    let name = if ids::is_handle(handle) {
        format!("@{handle}")
    } else if ids::is_session_id(session_id) {
        format!("live-{session_id}")
    } else {
        "live".to_string()
    };
    root.join(name)
}

/// Whether a folder name is one [`channel_dir`] makes (so pruning a folder the seller picked never
/// looks into their own folders).
fn is_channel_name(name: &str) -> bool {
    name.starts_with('@') || name == "live" || name.starts_with("live-")
}

/// Whether a file name is one [`file_path`] makes (`HH-MM-SS.jpg`).
fn is_snapshot_name(name: &str) -> bool {
    name.strip_suffix(".jpg")
        .is_some_and(|t| chrono::NaiveTime::parse_from_str(t, "%H-%M-%S").is_ok())
}

/// `<channel>/<YYYY-MM-DD>/<HH-MM-SS>.jpg`.
pub fn file_path(channel: &Path, at: DateTime<Local>) -> PathBuf {
    channel
        .join(at.format("%Y-%m-%d").to_string())
        .join(format!("{}.jpg", at.format("%H-%M-%S")))
}

/// The snapshot of `handle` kept here from between `from` and `to` (ms) nearest the middle, in
/// any folder snapshots go to now.
pub fn nearest(data_dir: &Path, handle: &str, from: i64, to: i64) -> Option<PathBuf> {
    let at = |ms: i64| DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&Local));
    let (first, last) = (at(from)?, at(to)?);
    let mid = from + (to - from) / 2;
    let days: BTreeSet<NaiveDate> = [first.date_naive(), last.date_naive()].into();
    let mut best: Option<(i64, PathBuf)> = None;
    for root in AllSettings::load(data_dir).roots(data_dir) {
        let channel = channel_dir(&root, handle, "");
        for day in &days {
            let dir = channel.join(day.format("%Y-%m-%d").to_string());
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = e.file_name();
                let Some(t) = name
                    .to_str()
                    .and_then(|n| n.strip_suffix(".jpg"))
                    .and_then(|n| chrono::NaiveTime::parse_from_str(n, "%H-%M-%S").ok())
                    .and_then(|t| day.and_time(t).and_local_timezone(Local).earliest())
                    .map(|t| t.timestamp_millis())
                else {
                    continue;
                };
                if (from..=to).contains(&t) && best.as_ref().is_none_or(|b| (t - mid).abs() < b.0) {
                    best = Some(((t - mid).abs(), e.path()));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// How one live's snapshots are going (shown in the capture card).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStatus {
    pub handle: String,
    pub session_id: String,
    /// Snapshots saved since this live's window opened.
    pub count: u64,
    /// Local time of the last saved snapshot (`HH:MM:SS`).
    pub last_at: Option<String>,
    /// Whether the last snapshot had the live video in it (no: not started yet, or the screen is
    /// locked / asleep, when macOS stops drawing video).
    pub video: Option<bool>,
    /// The last snapshot went to the app's folder instead of the picked one.
    pub fallback: bool,
    /// `permission` (the system refused the picked folder) · `missing` (picked folder gone) ·
    /// `write` (another write error) · `snapshot` (the page could not be captured) ·
    /// `elsewhere` (the page is not this channel's live: nothing captured).
    pub problem: Option<&'static str>,
    pub error: Option<String>,
    /// A channel added by @handle that is not live now: no snapshots until it is.
    pub waiting: bool,
    /// The live plays but TikTok sends this page no live data (filled in when asked).
    pub no_chat: bool,
    /// The channel is live now (filled in when asked).
    pub on_air: bool,
    /// When this app first saw this broadcast (RFC 3339), for channels added by @handle (filled
    /// in when asked).
    pub started_at: Option<String>,
}

/// The last snapshot of a live, kept in memory only while its window is open: the channel's page
/// shows it. Saving and sending don't depend on it.
#[derive(Clone, Debug)]
pub struct LastShot {
    pub session_id: String,
    pub jpeg: Arc<Vec<u8>>,
    /// Where the live video is in it, as shares of the picture (left, top, width, height).
    pub area: Option<Area>,
    /// ms since 1970.
    pub at: i64,
}

/// Status of every live with a capture loop, by hub window label.
pub type Statuses = HashMap<String, LiveStatus>;

/// Where a snapshot went.
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    /// In the app's folder because the picked one failed: `(problem, error)`.
    pub fallback: Option<(&'static str, String)>,
}

/// Saves a snapshot under `picked` (the seller's folder) or `fallback_root` (the app's), see the
/// module docs. Errs only when neither works.
pub fn save_snapshot(
    picked: Option<&Path>,
    fallback_root: &Path,
    handle: &str,
    session_id: &str,
    at: DateTime<Local>,
    jpeg: &[u8],
) -> Result<Saved, String> {
    let problem = match picked {
        None => None,
        Some(root) if !root.is_dir() => {
            Some(("missing", format!("ไม่พบโฟลเดอร์ {}", root.display())))
        }
        Some(root) => {
            let path = file_path(&channel_dir(root, handle, session_id), at);
            match save(&path, jpeg) {
                Ok(()) => {
                    return Ok(Saved {
                        path,
                        fallback: None,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    Some(("permission", e.to_string()))
                }
                Err(e) => Some(("write", e.to_string())),
            }
        }
    };
    let path = file_path(&channel_dir(fallback_root, handle, session_id), at);
    save(&path, jpeg).map_err(|e| e.to_string())?;
    Ok(Saved {
        path,
        fallback: problem,
    })
}

/// The system page where the seller lets the app use a folder, if this system has one:
/// macOS Privacy & Security → Files and Folders.
pub fn privacy_settings_url() -> Option<&'static str> {
    cfg!(target_os = "macos").then_some(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders",
    )
}

/// Opens [`privacy_settings_url`]; whether there was one to open.
pub fn open_privacy_settings() -> bool {
    match privacy_settings_url() {
        Some(u) => tauri_plugin_opener::open_url(u, None::<&str>).is_ok(),
        None => false,
    }
}

/// The capture loop of one hub window; ends when the window is closed or replaced.
pub async fn run(
    shell: Arc<Shell>,
    window: WebviewWindow,
    label: String,
    handle: String,
    session_id: String,
) {
    lock(&shell.capture_status).insert(
        label.clone(),
        LiveStatus {
            handle: handle.clone(),
            session_id: session_id.clone(),
            ..LiveStatus::default()
        },
    );
    run_inner(&shell, &window, &label, &handle, &session_id).await;
    lock(&shell.capture_status).remove(&label);
    lock(&shell.last_shots).remove(&label);
}

async fn run_inner(
    shell: &Arc<Shell>,
    window: &WebviewWindow,
    label: &str,
    handle: &str,
    session_id: &str,
) {
    let mut failures = 0u32;
    loop {
        let s = lock(&shell.capture).of(handle).clone();
        // Switched off: look again in a few seconds, so switching on takes effect soon.
        tokio::time::sleep(if s.enabled {
            s.every()
        } else {
            Duration::from_secs(5)
        })
        .await;
        let alive = !shell.quitting.load(std::sync::atomic::Ordering::SeqCst)
            && lock(&shell.hubs).values().any(|e| e.label == label);
        if !alive {
            return;
        }
        let s = lock(&shell.capture).of(handle).clone();
        if !s.enabled {
            continue;
        }
        // The page must still be this channel's live (TikTok may move it to another channel's).
        let here = crate::hub::on_channel(window, handle);
        if let Some(st) = lock(&shell.capture_status).get_mut(label) {
            if !here {
                st.problem = Some("elsewhere");
                st.error = window.url().ok().map(|u| u.path().to_string());
            } else if st.problem == Some("elsewhere") {
                st.problem = None;
                st.error = None;
            }
        }
        if !here {
            continue;
        }
        // A channel added by @handle: only while it is live (no pictures of an empty page).
        let on_air = lock(&shell.onair).on_air(session_id, std::time::Instant::now());
        if let Some(st) = lock(&shell.capture_status).get_mut(label) {
            st.waiting = !on_air;
        }
        if !on_air {
            continue;
        }
        let (jpeg, area) = match snapshot_with_video(window.as_ref()).await {
            Ok(shot) => shot,
            Err(e) if e == "webview closed" => return,
            Err(e) => {
                failures += 1;
                // Log the first few, then now and then (a page that never loads would fill the log).
                if failures <= 3 || failures.is_multiple_of(20) {
                    phang_log::log!("capture {label}: {e}");
                }
                if let Some(st) = lock(&shell.capture_status).get_mut(label) {
                    st.problem = Some("snapshot");
                    st.error = Some(e);
                }
                continue;
            }
        };
        failures = 0;
        let video = area.is_some();
        let jpeg = Arc::new(jpeg);
        lock(&shell.last_shots).insert(
            label.to_string(),
            LastShot {
                session_id: session_id.to_string(),
                jpeg: Arc::clone(&jpeg),
                area,
                at: Local::now().timestamp_millis(),
            },
        );
        let picked = s.custom_folder.clone();
        let fallback_root = shell.data_dir.join(DIR);
        let cloud_on = lock(&shell.cloud).enabled;
        let live = lock(&shell.onair).live(session_id);
        let job = (cloud_on && crate::cloud::sendable(handle, &live.key)).then(|| {
            crate::cloud::SnapshotJob {
                handle: handle.to_string(),
                live,
                at: Local::now(),
                video,
            }
        });
        let keep_local = s.keep_local || job.is_none();
        let outbox = crate::cloud::Outbox::new(&shell.data_dir);
        let (h, sid) = (handle.to_string(), session_id.to_string());
        let saved = tauri::async_runtime::spawn_blocking(move || {
            let at = job.as_ref().map_or_else(Local::now, |j| j.at);
            let saved = if keep_local {
                save_snapshot(picked.as_deref(), &fallback_root, &h, &sid, at, &jpeg)?
            } else {
                // Only the cloud keeps it: wait in the outbox until sent.
                let path = outbox.put_file(&jpeg).map_err(|e| e.to_string())?;
                Saved {
                    path,
                    fallback: None,
                }
            };
            if let Some(job) = &job
                && let Err(e) = outbox.put(&job.entry(saved.path.clone(), !keep_local))
            {
                phang_log::log!("cloud: outbox: {e}");
            }
            Ok::<_, String>(saved)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let mut statuses = lock(&shell.capture_status);
        let Some(st) = statuses.get_mut(label) else {
            continue;
        };
        match saved {
            Ok(saved) => {
                st.count += 1;
                st.last_at = Some(Local::now().format("%H:%M:%S").to_string());
                st.video = Some(video);
                st.fallback = saved.fallback.is_some();
                let first_refusal = saved
                    .fallback
                    .as_ref()
                    .is_some_and(|(k, _)| *k == "permission" && st.problem != Some("permission"));
                if let Some((kind, e)) = saved.fallback {
                    if st.problem != Some(kind) {
                        phang_log::log!("capture {label}: picked folder failed ({kind}): {e}");
                    }
                    st.problem = Some(kind);
                    st.error = Some(e);
                } else {
                    st.problem = None;
                    st.error = None;
                }
                drop(statuses);
                // Take the seller to the switch, once per run (not every 30 s during a live).
                if first_refusal
                    && !shell
                        .privacy_page_opened
                        .swap(true, std::sync::atomic::Ordering::SeqCst)
                {
                    open_privacy_settings();
                }
            }
            Err(e) => {
                phang_log::log!("capture {label}: {e}");
                st.problem = Some("write");
                st.error = Some(e);
            }
        }
    }
}

/// Puts a still of each playing `<video>` over it as an `<img>` (WebKit's snapshot leaves video
/// black: video is drawn outside the page). `ready` once every still has loaded; `novideo` or
/// `error:…` (a cross-origin video can't be read) leaves the page as it was.
pub const VIDEO_STILL_JS: &str = r#"(()=>{try{
  const old=document.getElementById('__phang_shot');if(old)old.remove();
  const lum=(v)=>{try{const c=document.createElement('canvas');c.width=32;c.height=18;const g=c.getContext('2d');g.drawImage(v,0,0,32,18);const p=g.getImageData(0,0,32,18).data;let s=0;for(let i=0;i<p.length;i+=4)s+=p[i]+p[i+1]+p[i+2];return s/(p.length/4*3);}catch(e){return -1;}};
  // A still that comes out black (WebKit could not read the frame) would only hide the page;
  // one that can't be read at all (from another site) is left out, the others still go in.
  const vs=[...document.querySelectorAll('video')].filter(v=>{const r=v.getBoundingClientRect();return r.width>40&&r.height>40&&v.videoWidth>0&&v.readyState>=2&&lum(v)>=4;});
  if(!vs.length){window.__phangShot='novideo';return 'novideo';}
  const wrap=document.createElement('div');wrap.id='__phang_shot';
  wrap.style.cssText='position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none';
  // The biggest one is the live; its place, as shares of the page.
  const big=vs.map(v=>v.getBoundingClientRect()).sort((a,b)=>b.width*b.height-a.width*a.height)[0];
  window.__phangShotArea=[big.left/innerWidth,big.top/innerHeight,big.width/innerWidth,big.height/innerHeight];
  let pending=vs.length;
  for(const v of vs){
    const r=v.getBoundingClientRect();
    const c=document.createElement('canvas');c.width=v.videoWidth;c.height=v.videoHeight;
    c.getContext('2d').drawImage(v,0,0);
    const url=c.toDataURL('image/jpeg',0.8);
    const img=new Image();
    img.style.cssText='position:fixed;left:'+r.left+'px;top:'+r.top+'px;width:'+r.width+'px;height:'+r.height+'px;object-fit:'+(getComputedStyle(v).objectFit||'contain')+';background:#000';
    img.onload=img.onerror=()=>{if(--pending===0)window.__phangShot='ready';};
    img.src=url;wrap.appendChild(img);
  }
  window.__phangShot='pending';document.documentElement.appendChild(wrap);return 'overlay';
}catch(e){window.__phangShot='error';return 'error:'+String(e&&e.message||e);}})()"#;

/// Diagnostics while the video still is being made to work on TikTok: each video's size, state
/// and how bright a frame drawn from it is (null + err when it can't be read).
pub const VIDEO_DIAG_JS: &str = r#"(()=>{return{videos:[...document.querySelectorAll('video')].map(v=>{const r=v.getBoundingClientRect();let lum=null,err='';try{const c=document.createElement('canvas');c.width=32;c.height=18;const g=c.getContext('2d');g.drawImage(v,0,0,32,18);const p=g.getImageData(0,0,32,18).data;let s=0;for(let i=0;i<p.length;i+=4)s+=p[i]+p[i+1]+p[i+2];lum=Math.round(s/(p.length/4*3));}catch(e){err=String(e&&e.message||e).slice(0,80);}return{w:Math.round(r.width),h:Math.round(r.height),vw:v.videoWidth,vh:v.videoHeight,rs:v.readyState,paused:v.paused,t:Math.round(v.currentTime),src:String(v.currentSrc||'').slice(0,30),obj:!!v.srcObject,lum,err};}),canvases:[...document.querySelectorAll('canvas')].map(c=>{const r=c.getBoundingClientRect();return Math.round(r.width)+'x'+Math.round(r.height);}).filter(s=>s!=='0x0')};})()"#;

/// Removes what [`VIDEO_STILL_JS`] added.
pub const VIDEO_STILL_CLEANUP_JS: &str = r#"(()=>{const w=document.getElementById('__phang_shot');if(w)w.remove();delete window.__phangShot;delete window.__phangShotArea;return true;})()"#;

/// A JPEG of the page with its video in it (see [`VIDEO_STILL_JS`]); without the video still
/// when it can't be had.
/// The JPEG, and where the live video is in it (`None`: no video made it in).
///
/// WebKit can take the picture before it has drawn the still, which leaves the video black: such
/// a picture is taken again, and does not count as having the video if it stays black.
pub async fn snapshot_with_video<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
) -> Result<(Vec<u8>, Option<Area>), String> {
    let mut shot = snapshot_once(webview).await?;
    for _ in 0..2 {
        let (jpeg, Some(area)) = shot else { break };
        let (jpeg, black) = tauri::async_runtime::spawn_blocking(move || {
            let black = Picture::from_jpeg(&jpeg).is_ok_and(|p| p.crop(area).is_black());
            (jpeg, black)
        })
        .await
        .map_err(|e| e.to_string())?;
        if !black {
            return Ok((jpeg, Some(area)));
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        shot = match snapshot_once(webview).await {
            Ok((again, a)) => (again, a),
            Err(_) => (jpeg, None),
        };
    }
    if let (jpeg, Some(area)) = &shot
        && Picture::from_jpeg(jpeg).is_ok_and(|p| p.crop(*area).is_black())
    {
        shot.1 = None;
    }
    Ok(shot)
}

async fn snapshot_once<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
) -> Result<(Vec<u8>, Option<Area>), String> {
    let still = phang_native::eval_json(webview, VIDEO_STILL_JS)
        .await
        .unwrap_or_default();
    let mut area = None;
    if still == "overlay" {
        for _ in 0..15 {
            let s = phang_native::eval_json(webview, "window.__phangShot||''")
                .await
                .unwrap_or_default();
            if s != "pending" {
                if s == "ready" {
                    let a = phang_native::eval_json(webview, "window.__phangShotArea||null").await;
                    area = a.ok().and_then(|a| serde_json::from_value(a).ok());
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    } else if let Some(e) = still.as_str().filter(|s| s.starts_with("error")) {
        log_once(e);
    }
    let shot = phang_native::snapshot_jpeg(webview).await;
    if still == "overlay" {
        let _ = phang_native::eval_json(webview, VIDEO_STILL_CLEANUP_JS).await;
    }
    shot.map(|j| (j, area))
}

/// The video-still error is the same every 30 s: say it once per run.
fn log_once(e: &str) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        phang_log::log!("capture: no video still ({e})");
    }
}

/// Deletes old snapshots: for each channel folder (`@…`, `live`, `live-…`), the day folders
/// (`YYYY-MM-DD`) at least `keep_days(<folder name>)` days before `today` (0 = keep all).
/// Only snapshot files (`HH-MM-SS.jpg`) are removed, then the day folder if that left it empty;
/// nothing else is touched. Returns the files removed.
pub fn prune(root: &Path, today: NaiveDate, keep_days: impl Fn(&str) -> u64) -> usize {
    let mut removed = 0;
    let Ok(channels) = std::fs::read_dir(root) else {
        return 0;
    };
    for ch in channels
        .flatten()
        .filter(|e| e.path().is_dir() && e.file_name().to_str().is_some_and(is_channel_name))
    {
        let keep = ch.file_name().to_str().map_or(0, &keep_days);
        if keep == 0 {
            continue;
        }
        let Ok(days) = std::fs::read_dir(ch.path()) else {
            continue;
        };
        for day in days.flatten() {
            let path = day.path();
            let Some(date) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| NaiveDate::parse_from_str(n, "%Y-%m-%d").ok())
            else {
                continue;
            };
            let age = (today - date).num_days();
            if !path.is_dir() || age < 0 || (age as u64) < keep {
                continue;
            }
            for f in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                let p = f.path();
                if p.is_file()
                    && f.file_name().to_str().is_some_and(is_snapshot_name)
                    && std::fs::remove_file(&p).is_ok()
                {
                    removed += 1;
                }
            }
            let _ = std::fs::remove_dir(&path);
        }
    }
    removed
}

/// How many snapshots are in one channel's folder now.
pub fn count(channel: &Path) -> usize {
    let days = std::fs::read_dir(channel).into_iter().flatten().flatten();
    days.filter(|d| {
        d.file_name()
            .to_str()
            .is_some_and(|n| NaiveDate::parse_from_str(n, "%Y-%m-%d").is_ok())
    })
    .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
    .filter(|f| f.file_name().to_str().is_some_and(is_snapshot_name))
    .count()
}

/// Prunes old snapshots now and then every hour, with the current settings.
pub async fn prune_loop(shell: Arc<Shell>) {
    loop {
        prune_now(&shell).await;
        tokio::time::sleep(Duration::from_secs(3600)).await;
        if shell.quitting.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
    }
}

pub async fn prune_now(shell: &Shell) {
    let all = lock(&shell.capture).clone();
    let data_dir = shell.data_dir.clone();
    let today = Local::now().date_naive();
    let n = tauri::async_runtime::spawn_blocking(move || {
        all.roots(&data_dir)
            .iter()
            .map(|root| prune(root, today, |name| all.keep_days(&data_dir, root, name)))
            .sum::<usize>()
    })
    .await
    .unwrap_or(0);
    if n > 0 {
        phang_log::log!("capture: removed {n} old snapshots");
    }
}

/// Width and height of a JPEG (its first frame header), if it is one.
pub fn jpeg_size(j: &[u8]) -> Option<(u16, u16)> {
    if j.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 4 <= j.len() {
        if j[i] != 0xFF {
            return None;
        }
        let marker = j[i + 1];
        let len = usize::from(u16::from_be_bytes([j[i + 2], j[i + 3]]));
        // SOF0–SOF15, except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let h = u16::from_be_bytes([*j.get(i + 5)?, *j.get(i + 6)?]);
            let w = u16::from_be_bytes([*j.get(i + 7)?, *j.get(i + 8)?]);
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

fn save(path: &Path, jpeg: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, jpeg)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_snapshot_nearest_a_time() {
        use super::*;
        let data = std::env::temp_dir().join(format!("phang-nearest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let channel = channel_dir(&data.join(DIR), "shop", "");
        let t = |h: u32, m: u32, s: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 12, 19)
                .unwrap()
                .and_hms_opt(h, m, s)
                .unwrap()
                .and_local_timezone(Local)
                .unwrap()
        };
        for at in [t(10, 0, 0), t(10, 4, 30), t(10, 6, 0), t(10, 20, 0)] {
            let p = file_path(&channel, at);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"jpg").unwrap();
        }
        std::fs::write(channel.join("2026-12-19/notes.txt"), b"x").unwrap();
        let ms = |d: DateTime<Local>| d.timestamp_millis();
        let got = nearest(&data, "shop", ms(t(10, 1, 0)), ms(t(10, 10, 0))).unwrap();
        assert!(got.ends_with("2026-12-19/10-06-00.jpg"), "{got:?}");
        assert_eq!(
            nearest(&data, "shop", ms(t(10, 7, 0)), ms(t(10, 19, 0))),
            None
        );
        assert_eq!(
            nearest(&data, "else", ms(t(10, 0, 0)), ms(t(11, 0, 0))),
            None
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    use super::*;
    use chrono::TimeZone;

    #[test]
    fn paths() {
        let data = Path::new("/d/captures");
        assert_eq!(
            channel_dir(data, "shop.th", "s1"),
            PathBuf::from("/d/captures/@shop.th")
        );
        // `..` is a valid TikTok handle pattern but must not leave the folder.
        assert_eq!(
            channel_dir(data, "..", "s1"),
            PathBuf::from("/d/captures/@..")
        );
        assert_eq!(
            channel_dir(data, "a/b", "s1"),
            PathBuf::from("/d/captures/live-s1")
        );
        assert_eq!(
            channel_dir(data, "", "../x"),
            PathBuf::from("/d/captures/live")
        );
        let at = Local.with_ymd_and_hms(2026, 12, 11, 20, 5, 9).unwrap();
        assert_eq!(
            file_path(Path::new("/d/captures/@shop"), at),
            PathBuf::from("/d/captures/@shop/2026-12-11/20-05-09.jpg")
        );
    }

    #[test]
    fn settings_rules() {
        let d = Settings::default();
        assert_eq!((d.enabled, d.every_seconds, d.keep_days), (true, 30, 0));
        assert_eq!(d.root(Path::new("/d")), PathBuf::from("/d/captures"));
        let s = d
            .clone()
            .patched(&serde_json::json!({"enabled": false, "everySeconds": 60, "keepDays": 30}));
        assert_eq!((s.enabled, s.every_seconds, s.keep_days), (false, 60, 30));
        // Outside the choices, wrong types and missing fields.
        let s = s.patched(&serde_json::json!({"everySeconds": 1, "keepDays": "7"}));
        assert_eq!((s.enabled, s.every_seconds, s.keep_days), (false, 30, 30));
        assert_eq!(s.clone().patched(&Value::Null), s);

        // The page can clear a picked folder but never set one.
        let picked = Settings {
            custom_folder: Some(PathBuf::from("/Volumes/Drive/Lives")),
            ..s.clone()
        };
        assert_eq!(
            picked.root(Path::new("/d")),
            PathBuf::from("/Volumes/Drive/Lives")
        );
        let same = picked
            .clone()
            .patched(&serde_json::json!({"customFolder": "/etc"}));
        assert_eq!(same, picked);
        assert_eq!(
            picked
                .clone()
                .patched(&serde_json::json!({"customFolder": null}))
                .custom_folder,
            None
        );
        let relative = Settings {
            custom_folder: Some(PathBuf::from("rel")),
            ..s.clone()
        };
        assert_eq!(relative.normalized().custom_folder, None);

        let dir = std::env::temp_dir().join(format!("phang-capset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(AllSettings::load(&dir), AllSettings::default());
        // A file from before each channel had its own settings: every channel keeps them.
        std::fs::write(
            dir.join(SETTINGS_FILE),
            serde_json::to_vec(&picked).unwrap(),
        )
        .unwrap();
        let all = AllSettings::load(&dir);
        assert_eq!((&all.shared, all.own.len()), (&picked, 0));
        assert_eq!(all.of("Shop.th"), &picked);
        let all = all.patched(&serde_json::json!({"for": ["Shop.th"], "everySeconds": 15}));
        all.save(&dir).unwrap();
        assert_eq!(AllSettings::load(&dir), all);
        std::fs::write(dir.join(SETTINGS_FILE), b"{oops").unwrap();
        assert_eq!(AllSettings::load(&dir), AllSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_channel_has_its_own_settings() {
        let all = AllSettings::default().patched(
            &serde_json::json!({"for": ["Shop.th", "a/b", 3], "enabled": false, "keepDays": 7}),
        );
        assert_eq!(all.own.len(), 1);
        assert_eq!(
            (all.of("shop.TH").enabled, all.of("shop.th").keep_days),
            (false, 7)
        );
        assert_eq!(all.of("other"), &Settings::default());
        assert_eq!(all.shared, Settings::default());
        // Nobody named: nothing changes, the shared settings neither.
        let same = all
            .clone()
            .patched(&serde_json::json!({"for": [], "keepDays": 30}));
        assert_eq!(same, all);

        // Like another channel, with its folder.
        let mut all = all;
        all.own.get_mut("shop.th").unwrap().custom_folder = Some(PathBuf::from("/Volumes/D"));
        let all = all.patched(&serde_json::json!({"for": ["b.th", "c.th"], "like": "Shop.th"}));
        assert_eq!(all.of("b.th"), all.of("shop.th"));
        assert_eq!(all.of("c.th"), all.of("shop.th"));

        // Each channel's days count only in the folder its snapshots go to.
        let (data, drive) = (Path::new("/d"), Path::new("/Volumes/D"));
        assert_eq!(all.roots(data).len(), 2);
        assert_eq!(all.keep_days(data, drive, "@Shop.th"), 7);
        assert_eq!(all.keep_days(data, &data.join(DIR), "@Shop.th"), 0);
        assert_eq!(all.keep_days(data, &data.join(DIR), "@other"), 0);
        assert_eq!(all.keep_days(data, drive, "live-s1"), 0);
    }

    #[test]
    fn prunes_only_old_snapshots() {
        let root = std::env::temp_dir().join(format!("phang-prune-{}", std::process::id()));
        let ch = root.join("@shop");
        for day in ["2026-12-01", "2026-12-04", "2026-12-05", "2026-12-11"] {
            std::fs::create_dir_all(ch.join(day)).unwrap();
            std::fs::write(ch.join(day).join("10-00-00.jpg"), b"j").unwrap();
        }
        std::fs::write(ch.join("2026-12-01").join("note.txt"), b"keep").unwrap();
        std::fs::write(ch.join("2026-12-01").join("IMG_0001.jpg"), b"keep").unwrap();
        std::fs::create_dir_all(ch.join("other")).unwrap();
        // The seller's own folders next to the channel folders (a picked folder) are left alone.
        let mine = root.join("Holiday").join("2026-12-01");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("10-00-00.jpg"), b"mine").unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        assert_eq!(prune(&root, today, |_| 0), 0);
        assert_eq!(prune(&root, today, |n| if n == "@shop" { 0 } else { 7 }), 0);
        // Keep 7 days: 12-05 .. 12-11 stay.
        assert_eq!(prune(&root, today, |_| 7), 2);
        assert!(ch.join("2026-12-01/note.txt").exists());
        assert!(ch.join("2026-12-01/IMG_0001.jpg").exists());
        assert!(mine.join("10-00-00.jpg").exists());
        assert!(!ch.join("2026-12-01/10-00-00.jpg").exists());
        assert!(!ch.join("2026-12-04").exists());
        assert!(ch.join("2026-12-05/10-00-00.jpg").exists());
        assert!(ch.join("2026-12-11/10-00-00.jpg").exists());
        assert!(ch.join("other").exists());
        assert_eq!(prune(&root.join("missing"), today, |_| 7), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_jpeg_size() {
        // SOI, APP0 (len 4), SOF0 (len 11: precision, h=0x0118 (280), w=0x0258 (600), ...).
        let j = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x01,
            0x18, 0x02, 0x58, 0x01, 0x01, 0x11, 0x00,
        ];
        assert_eq!(jpeg_size(&j), Some((600, 280)));
        assert_eq!(jpeg_size(b"\x89PNG"), None);
        assert_eq!(jpeg_size(&j[..10]), None);
    }

    #[test]
    fn saves_into_new_folders() {
        let dir = std::env::temp_dir().join(format!("phang-capture-{}", std::process::id()));
        let path = file_path(&channel_dir(&dir.join(DIR), "shop", "s"), Local::now());
        save(&path, b"\xff\xd8jpeg").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\xff\xd8jpeg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn falls_back_to_the_app_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("phang-fallback-{}", std::process::id()));
        let app = dir.join("app");
        let picked = dir.join("picked");
        std::fs::create_dir_all(&picked).unwrap();
        let at = Local.with_ymd_and_hms(2026, 12, 14, 20, 5, 9).unwrap();

        // The picked folder works.
        let s = save_snapshot(Some(&picked), &app, "shop", "s1", at, b"j").unwrap();
        assert_eq!(s.path, picked.join("@shop/2026-12-14/20-05-09.jpg"));
        assert_eq!(s.fallback, None);
        // No folder picked.
        let s = save_snapshot(None, &app, "shop", "s1", at, b"j").unwrap();
        assert_eq!(s.path, app.join("@shop/2026-12-14/20-05-09.jpg"));
        assert_eq!(s.fallback, None);
        // Gone (unplugged drive): the app's folder, and it is not recreated.
        let gone = dir.join("gone");
        let s = save_snapshot(Some(&gone), &app, "shop", "s1", at, b"j").unwrap();
        assert_eq!(s.path, app.join("@shop/2026-12-14/20-05-09.jpg"));
        assert_eq!(s.fallback.map(|f| f.0), Some("missing"));
        assert!(!gone.exists());
        // Refused (what macOS privacy does): the app's folder, kind "permission".
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let s = save_snapshot(Some(&locked), &app, "shop", "s1", at, b"j").unwrap();
        assert_eq!(s.fallback.map(|f| f.0), Some("permission"));
        assert!(app.join("@shop/2026-12-14/20-05-09.jpg").is_file());
        // Neither works.
        let s = save_snapshot(Some(&locked), &locked, "shop", "s1", at, b"j");
        assert!(s.is_err());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
