//! Linux and the rest: no native typing (the app ships for macOS and Windows).

use tauri::{Runtime, Webview};

use crate::MSG_UNSUPPORTED;

pub async fn prepare_focus<R: Runtime>(_webview: &Webview<R>) -> Result<(), String> {
    Err(MSG_UNSUPPORTED.to_string())
}

pub async fn eval_string<R: Runtime>(_webview: &Webview<R>, _js: &str) -> Result<String, String> {
    Err(MSG_UNSUPPORTED.to_string())
}

pub async fn insert_text<R: Runtime>(_webview: &Webview<R>, _text: &str) -> Result<(), String> {
    Err(MSG_UNSUPPORTED.to_string())
}

pub async fn press_enter<R: Runtime>(_webview: &Webview<R>) -> Result<(), String> {
    Err(MSG_UNSUPPORTED.to_string())
}

pub async fn set_muted<R: Runtime>(_webview: &Webview<R>, _muted: bool) -> Result<bool, String> {
    Ok(false)
}

/// macOS-only trick (see macos.rs); here hub windows are parked off-screen instead.
pub async fn set_ghost<R: Runtime>(_webview: &Webview<R>, _on: bool) -> Result<bool, String> {
    Ok(false)
}

/// Child webviews start below the title bar here: nothing to add.
pub async fn content_top_inset<R: Runtime>(_webview: &Webview<R>) -> Result<f64, String> {
    Ok(0.0)
}

pub async fn snapshot_jpeg<R: Runtime>(_webview: &Webview<R>) -> Result<Vec<u8>, String> {
    Err(MSG_UNSUPPORTED.to_string())
}

pub fn begin_awake(_screen: bool) -> Option<()> {
    None
}

pub fn end_awake(_held: ()) {}

pub fn wake_screen() -> bool {
    false
}
