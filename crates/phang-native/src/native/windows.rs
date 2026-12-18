//! Windows: the WebView2 (`ICoreWebView2`) behind Tauri's webview.
//!
//! Text and Enter go through the Chrome DevTools Protocol (`CallDevToolsProtocolMethod`), the same
//! input path Electron's `insertText`/`sendInputEvent` use, so the window needs no focus.
//! NOT RUN YET: compiled only (no Windows machine here).

// COM calls into WebView2 are unsafe by nature; this file and macos.rs are the only places
// allowed to do it.
#![allow(unsafe_code)]

use tauri::webview::PlatformWebview;
use tauri::{Runtime, Webview};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG, ICoreWebView2, ICoreWebView2_8,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CapturePreviewCompletedHandler,
    ExecuteScriptCompletedHandler,
};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_core::{HSTRING, Interface};

use super::{Reply, on_main};

fn core(pw: &PlatformWebview) -> Result<ICoreWebView2, String> {
    // SAFETY: the controller is valid while the webview exists; we are on the main thread.
    unsafe { pw.controller().CoreWebView2() }.map_err(|e| e.message())
}

/// One CDP call, answered with its JSON result.
async fn cdp<R: Runtime>(
    webview: &Webview<R>,
    method: &'static str,
    params: serde_json::Value,
) -> Result<String, String> {
    let params = params.to_string();
    on_main(webview, move |pw, tx: Reply<String>| {
        let core = match core(&pw) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        // The handler is FnOnce; if the call itself fails it is dropped and `tx` with it.
        let (tx_ok, tx_err) = split(tx);
        let handler =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
                tx_ok(hr.map(|()| json).map_err(|e| e.message()));
                Ok(())
            }));
        // SAFETY: valid ICoreWebView2 on the main thread.
        let r = unsafe {
            core.CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(params),
                &handler,
            )
        };
        if let Err(e) = r {
            tx_err(e.message());
        }
    })
    .await
}

/// Lets either the completion handler or the immediate error path answer, whichever comes first.
fn split<T: Send + 'static>(
    tx: Reply<T>,
) -> (
    impl FnOnce(Result<T, String>) + 'static,
    impl FnOnce(String) + 'static,
) {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(Some(tx)));
    let slot2 = slot.clone();
    (
        move |r| {
            if let Some(tx) = slot.borrow_mut().take() {
                let _ = tx.send(r);
            }
        },
        move |e| {
            if let Some(tx) = slot2.borrow_mut().take() {
                let _ = tx.send(Err(e));
            }
        },
    )
}

/// Nothing to do: CDP input does not need the window focused.
pub async fn prepare_focus<R: Runtime>(_webview: &Webview<R>) -> Result<(), String> {
    Ok(())
}

/// `ExecuteScript`; the script must return a string. WebView2 hands back the result as JSON
/// (here a JSON string literal), which is decoded once.
pub async fn eval_string<R: Runtime>(webview: &Webview<R>, js: &str) -> Result<String, String> {
    let js = js.to_string();
    let raw = on_main(webview, move |pw, tx: Reply<String>| {
        let core = match core(&pw) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let (tx_ok, tx_err) = split(tx);
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |hr, json| {
            tx_ok(hr.map(|()| json).map_err(|e| e.message()));
            Ok(())
        }));
        // SAFETY: valid ICoreWebView2 on the main thread.
        if let Err(e) = unsafe { core.ExecuteScript(&HSTRING::from(js), &handler) } {
            tx_err(e.message());
        }
    })
    .await?;
    if raw == "null" {
        return Ok(raw);
    }
    serde_json::from_str::<String>(&raw).map_err(|e| format!("bad script result: {e}"))
}

/// CDP `Input.insertText`.
pub async fn insert_text<R: Runtime>(webview: &Webview<R>, text: &str) -> Result<(), String> {
    cdp(
        webview,
        "Input.insertText",
        serde_json::json!({ "text": text }),
    )
    .await
    .map(|_| ())
}

/// Return key through CDP `Input.dispatchKeyEvent`.
pub async fn press_enter<R: Runtime>(webview: &Webview<R>) -> Result<(), String> {
    for ev in crate::cdp_enter_events() {
        cdp(webview, "Input.dispatchKeyEvent", ev).await?;
    }
    Ok(())
}

/// `ICoreWebView2_8::SetIsMuted` (WebView2 Runtime 1.0.992+).
pub async fn set_muted<R: Runtime>(webview: &Webview<R>, muted: bool) -> Result<bool, String> {
    on_main(webview, move |pw, tx: Reply<bool>| {
        let r = core(&pw).and_then(|c| {
            let c8 = c.cast::<ICoreWebView2_8>().map_err(|e| e.message())?;
            // SAFETY: valid ICoreWebView2_8 on the main thread.
            unsafe { c8.SetIsMuted(muted) }.map_err(|e| e.message())?;
            Ok(true)
        });
        let _ = tx.send(r);
    })
    .await
}

/// macOS-only trick (see macos.rs); here hub windows are parked off-screen instead.
pub async fn set_ghost<R: Runtime>(_webview: &Webview<R>, _on: bool) -> Result<bool, String> {
    Ok(false)
}

/// Child webviews start below the title bar here: nothing to add.
pub async fn content_top_inset<R: Runtime>(_webview: &Webview<R>) -> Result<f64, String> {
    Ok(0.0)
}

/// `CapturePreview` as JPEG into a memory stream (WebView2 picks the quality; its JPEGs of a
/// page are well under 1 MB).
pub async fn snapshot_jpeg<R: Runtime>(webview: &Webview<R>) -> Result<Vec<u8>, String> {
    on_main(webview, move |pw, tx: Reply<Vec<u8>>| {
        let core = match core(&pw) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        // SAFETY: plain shlwapi call; an empty stream.
        let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
            let _ = tx.send(Err("no memory stream".to_string()));
            return;
        };
        let (tx_ok, tx_err) = split(tx);
        let out = stream.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            tx_ok(hr.map_err(|e| e.message()).and_then(|()| read_all(&out)));
            Ok(())
        }));
        // SAFETY: valid ICoreWebView2 and IStream on the main thread.
        let r = unsafe {
            core.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                &stream,
                &handler,
            )
        };
        if let Err(e) = r {
            tx_err(e.message());
        }
    })
    .await
}

/// Everything written to a memory stream, from the start.
fn read_all(stream: &IStream) -> Result<Vec<u8>, String> {
    // SAFETY: valid IStream; Read writes at most `buf.len()` bytes into `buf`.
    unsafe {
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(|e| e.message())?;
        let mut all = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            stream
                .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                .ok()
                .map_err(|e| e.message())?;
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n as usize]);
        }
        Ok(all)
    }
}

/// Shown by `powercfg /requests` under SYSTEM (and DISPLAY with `screen`). Belongs to the
/// calling thread.
pub fn begin_awake(screen: bool) -> Option<()> {
    let mut flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
    if screen {
        flags |= ES_DISPLAY_REQUIRED;
    }
    // SAFETY: plain flags, no pointers.
    let before = unsafe { SetThreadExecutionState(flags) };
    (before.0 != 0).then_some(())
}

pub fn end_awake(_held: ()) {
    // SAFETY: plain flags, no pointers.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
}

/// Not done on Windows: `ES_DISPLAY_REQUIRED` (see [`begin_awake`]) keeps the screen on.
pub fn wake_screen() -> bool {
    false
}
