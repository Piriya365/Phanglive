//! Live snapshots: every [`EVERY`] the shared reply account's page for each live (its hub window)
//! is saved as a JPEG, so the seller can look back at how many people were watching and what they
//! commented at that moment.
//!
//! Files: `<data>/captures/@<handle>/<YYYY-MM-DD>/<HH-MM-SS>.jpg` (local time). Kept until the
//! seller deletes them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local};
use tauri::WebviewWindow;

use crate::app::{Shell, lock};
use crate::ids;

/// How often a live is captured.
pub const EVERY: Duration = Duration::from_secs(30);

/// The folder under the data folder that holds every capture.
pub const DIR: &str = "captures";

/// `<data>/captures`.
pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

/// One channel's folder: `@<handle>`, or `live-<session>` for a handle that isn't one (never a
/// path outside `captures`).
pub fn channel_dir(data_dir: &Path, handle: &str, session_id: &str) -> PathBuf {
    let name = if ids::is_handle(handle) {
        format!("@{handle}")
    } else if ids::is_session_id(session_id) {
        format!("live-{session_id}")
    } else {
        "live".to_string()
    };
    root(data_dir).join(name)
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
    let channel = channel_dir(&shell.data_dir, &handle, &session_id);
    let mut failures = 0u32;
    loop {
        tokio::time::sleep(EVERY).await;
        let alive = !shell.quitting.load(std::sync::atomic::Ordering::SeqCst)
            && lock(&shell.hubs).values().any(|e| e.label == label);
        if !alive {
            return;
        }
        match phang_native::snapshot_jpeg(window.as_ref()).await {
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
        let data = Path::new("/d");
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
        let path = file_path(&channel_dir(&dir, "shop", "s"), Local::now());
        save(&path, b"\xff\xd8jpeg").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"\xff\xd8jpeg");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
