//! One file per OS behind the same four async functions:
//! `prepare_focus`, `eval_string`, `insert_text`, `press_enter` (+ `set_muted`), and `begin_awake` / `end_awake`
//! for [`crate::Awake`].

use tauri::webview::PlatformWebview;
use tauri::{Runtime, Webview};
use tokio::sync::oneshot;

use crate::{CALL_TIMEOUT, MSG_PAGE_TIMEOUT};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(not(any(target_os = "macos", windows)))]
mod other;
#[cfg(not(any(target_os = "macos", windows)))]
pub use other::*;

/// The sending half handed to a platform closure; it answers exactly once.
pub(crate) type Reply<T> = oneshot::Sender<Result<T, String>>;

/// Runs `f` on the main thread with the platform webview and waits (off the main thread) for
/// the answer it sends, at most [`CALL_TIMEOUT`].
pub(crate) async fn on_main<R, T, F>(webview: &Webview<R>, f: F) -> Result<T, String>
where
    R: Runtime,
    T: Send + 'static,
    F: FnOnce(PlatformWebview, Reply<T>) + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    webview
        .with_webview(move |pw| f(pw, tx))
        .map_err(|e| e.to_string())?;
    match tokio::time::timeout(CALL_TIMEOUT, rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("webview closed".to_string()),
        Err(_) => Err(MSG_PAGE_TIMEOUT.to_string()),
    }
}
