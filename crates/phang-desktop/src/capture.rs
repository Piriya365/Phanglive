//! Live snapshots: every few seconds (the seller's [`Settings`], 30 s by default) the shared reply
//! account's page for each live (its hub window) is saved as a JPEG, so the seller can look back
//! at how many people were watching and what they commented at that moment.
//!
//! Files: `<root>/@<handle>/<YYYY-MM-DD>/<HH-MM-SS>.jpg` (local time), where `<root>` is the
//! folder the seller picked or `<data>/captures`. Kept for the seller's chosen number of days, or
//! until they delete them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::WebviewWindow;

use crate::app::{Shell, lock};
use crate::ids;

/// Capture intervals the seller can pick (seconds).
pub const EVERY_CHOICES: &[u64] = &[15, 30, 60, 300];
/// How many days snapshots are kept; 0 = until the seller deletes them.
pub const KEEP_CHOICES: &[u64] = &[0, 7, 30, 90];
/// The settings file in the data folder.
pub const SETTINGS_FILE: &str = "capture-settings.json";

/// The seller's snapshot settings (desktop app only, so kept next to the database rather than in
/// it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    pub every_seconds: u64,
    pub keep_days: u64,
    /// The folder the seller picked for snapshots (absolute); `None` = `<data>/captures`. Set only
    /// through the folder picker, cleared with `{"customFolder": null}`.
    pub custom_folder: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            every_seconds: 30,
            keep_days: 0,
            custom_folder: None,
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

    /// The stored settings, or the defaults when there are none (or they don't parse).
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(data_dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .unwrap_or_default()
            .normalized()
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

/// The capture loop of one hub window; ends when the window is closed or replaced.
pub async fn run(
    shell: Arc<Shell>,
    window: WebviewWindow,
    label: String,
    handle: String,
    session_id: String,
) {
    let mut failures = 0u32;
    let mut missing_logged = false;
    loop {
        let s = lock(&shell.capture).clone();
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
        let s = lock(&shell.capture).clone();
        if !s.enabled {
            continue;
        }
        // A picked folder that is gone (an unplugged drive): skip rather than recreate it.
        let root = s.root(&shell.data_dir);
        if s.custom_folder.is_some() && !root.is_dir() {
            if !missing_logged {
                eprintln!("capture {label}: folder missing: {}", root.display());
                missing_logged = true;
            }
            continue;
        }
        missing_logged = false;
        let channel = channel_dir(&root, &handle, &session_id);
        match snapshot_with_video(window.as_ref()).await {
            Ok(jpeg) => {
                let path = file_path(&channel, Local::now());
                let res = tauri::async_runtime::spawn_blocking(move || save(&path, &jpeg)).await;
                if let Ok(Err(e)) | Err(e) = res.map_err(|e| e.to_string()) {
                    eprintln!("capture {label}: {e}");
                }
                failures = 0;
            }
            Err(e) if e == "webview closed" => return,
            Err(e) => {
                failures += 1;
                // Log the first few, then now and then (a page that never loads would fill the log).
                if failures <= 3 || failures.is_multiple_of(20) {
                    eprintln!("capture {label}: {e}");
                }
            }
        }
    }
}

/// Puts a still of each playing `<video>` over it as an `<img>` (WebKit's snapshot leaves video
/// black: video is drawn outside the page). `ready` once every still has loaded; `novideo` or
/// `error:…` (a cross-origin video can't be read) leaves the page as it was.
pub const VIDEO_STILL_JS: &str = r#"(()=>{try{
  const old=document.getElementById('__phang_shot');if(old)old.remove();
  const lum=(v)=>{const c=document.createElement('canvas');c.width=32;c.height=18;const g=c.getContext('2d');g.drawImage(v,0,0,32,18);const p=g.getImageData(0,0,32,18).data;let s=0;for(let i=0;i<p.length;i+=4)s+=p[i]+p[i+1]+p[i+2];return s/(p.length/4*3);};
  // A still that comes out black (WebKit could not read the frame) would only hide the page.
  const vs=[...document.querySelectorAll('video')].filter(v=>{const r=v.getBoundingClientRect();return r.width>40&&r.height>40&&v.videoWidth>0&&v.readyState>=2&&lum(v)>=4;});
  if(!vs.length){window.__phangShot='novideo';return 'novideo';}
  const wrap=document.createElement('div');wrap.id='__phang_shot';
  wrap.style.cssText='position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none';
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
pub const VIDEO_STILL_CLEANUP_JS: &str = r#"(()=>{const w=document.getElementById('__phang_shot');if(w)w.remove();delete window.__phangShot;return true;})()"#;

/// A JPEG of the page with its video in it (see [`VIDEO_STILL_JS`]); without the video still
/// when it can't be had.
pub async fn snapshot_with_video<R: tauri::Runtime>(
    webview: &tauri::Webview<R>,
) -> Result<Vec<u8>, String> {
    let still = phang_native::eval_json(webview, VIDEO_STILL_JS)
        .await
        .unwrap_or_default();
    if still == "overlay" {
        for _ in 0..15 {
            let s = phang_native::eval_json(webview, "window.__phangShot||''")
                .await
                .unwrap_or_default();
            if s != "pending" {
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
    shot
}

/// The video-still error is the same every 30 s: say it once per run.
fn log_once(e: &str) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("capture: no video still ({e})");
    }
}

/// Deletes snapshots older than `keep_days` (0 = keep all): for each channel folder (`@…`,
/// `live`, `live-…`), the day folders (`YYYY-MM-DD`) at least `keep_days` days before `today`.
/// Only snapshot files (`HH-MM-SS.jpg`) are removed, then the day folder if that left it empty;
/// nothing else is touched. Returns the files removed.
pub fn prune(root: &Path, today: NaiveDate, keep_days: u64) -> usize {
    if keep_days == 0 {
        return 0;
    }
    let mut removed = 0;
    let Ok(channels) = std::fs::read_dir(root) else {
        return 0;
    };
    for ch in channels
        .flatten()
        .filter(|e| e.path().is_dir() && e.file_name().to_str().is_some_and(is_channel_name))
    {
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
            if !path.is_dir() || age < 0 || (age as u64) < keep_days {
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
    let (keep, root) = {
        let s = lock(&shell.capture);
        (s.keep_days, s.root(&shell.data_dir))
    };
    let today = Local::now().date_naive();
    let n = tauri::async_runtime::spawn_blocking(move || prune(&root, today, keep))
        .await
        .unwrap_or(0);
    if n > 0 {
        eprintln!("capture: removed {n} snapshots older than {keep} days");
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

fn save(path: &Path, jpeg: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, jpeg).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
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
        assert_eq!(Settings::load(&dir), d);
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        picked.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), picked);
        std::fs::write(dir.join(SETTINGS_FILE), b"{oops").unwrap();
        assert_eq!(Settings::load(&dir), d);
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(prune(&root, today, 0), 0);
        // Keep 7 days: 12-05 .. 12-11 stay.
        assert_eq!(prune(&root, today, 7), 2);
        assert!(ch.join("2026-12-01/note.txt").exists());
        assert!(ch.join("2026-12-01/IMG_0001.jpg").exists());
        assert!(mine.join("10-00-00.jpg").exists());
        assert!(!ch.join("2026-12-01/10-00-00.jpg").exists());
        assert!(!ch.join("2026-12-04").exists());
        assert!(ch.join("2026-12-05/10-00-00.jpg").exists());
        assert!(ch.join("2026-12-11/10-00-00.jpg").exists());
        assert!(ch.join("other").exists());
        assert_eq!(prune(&root.join("missing"), today, 7), 0);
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
}
