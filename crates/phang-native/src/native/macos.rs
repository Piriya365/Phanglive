//! macOS: the WKWebView that Tauri (wry) puts in the window.
//!
//! Same calls as `spikes/typing-webkit/main.swift` method B, which gave trusted text and a
//! trusted Enter in every window state, hidden included.

// Calling Objective-C (WKWebView / NSWindow / NSEvent) through raw pointers that Tauri hands out
// is unsafe by nature; this file and windows.rs are the only places allowed to do it.
#![allow(unsafe_code)]

use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{msg_send, sel};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSImage,
    NSImageCompressionFactor, NSWindow,
};
use objc2_foundation::{
    NSActivityOptions, NSDictionary, NSError, NSNumber, NSObjectProtocol, NSPoint, NSProcessInfo,
    NSRange, NSString,
};
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
use tauri::webview::PlatformWebview;
use tauri::{Runtime, Webview};

use super::{Reply, on_main};

/// macOS virtual key code of Return (kVK_Return).
const KEY_RETURN: u16 = 36;

/// The WKWebView and its NSWindow. Only valid inside a `with_webview` closure (main thread).
fn parts(pw: &PlatformWebview) -> Result<(&WKWebView, Option<&NSWindow>), String> {
    let wk = pw.inner() as *const WKWebView;
    if wk.is_null() {
        return Err("no WKWebView".to_string());
    }
    let win = pw.ns_window() as *const NSWindow;
    // SAFETY: wry keeps the WKWebView and its NSWindow alive while the webview exists, and the
    // closure that calls this runs on the main thread during that time.
    unsafe { Ok((&*wk, win.as_ref())) }
}

/// Make the web view the window's first responder, so text input and key events reach the
/// focused element (the spike does this before `box.focus()`). Does not activate the app or
/// show the window.
pub async fn prepare_focus<R: Runtime>(webview: &Webview<R>) -> Result<(), String> {
    on_main(webview, |pw, tx: Reply<()>| {
        let r = parts(&pw).map(|(wk, win)| {
            if let Some(win) = win {
                // SAFETY: valid NSWindow/WKWebView on the main thread (see `parts`).
                let _: Bool = unsafe { msg_send![win, makeFirstResponder: wk] };
            }
        });
        let _ = tx.send(r);
    })
    .await
}

/// `evaluateJavaScript:completionHandler:`; the script must return a string.
pub async fn eval_string<R: Runtime>(webview: &Webview<R>, js: &str) -> Result<String, String> {
    let js = js.to_string();
    on_main(webview, move |pw, tx: Reply<String>| {
        let (wk, _) = match parts(&pw) {
            Ok(p) => p,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        // The block is `Fn`; the reply is sent once.
        let slot = Arc::new(Mutex::new(Some(tx)));
        let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let r = if !error.is_null() {
                // SAFETY: WebKit passes a valid NSError or nil.
                Err(unsafe { &*error }.localizedDescription().to_string())
            } else if result.is_null() {
                Ok("null".to_string())
            } else {
                // SAFETY: WebKit passes a valid object or nil.
                let obj: &AnyObject = unsafe { &*result };
                match obj.downcast_ref::<NSString>() {
                    Some(s) => Ok(s.to_string()),
                    None => Err("script result is not a string".to_string()),
                }
            };
            if let Some(tx) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(r);
            }
        });
        let source = NSString::from_str(&js);
        // SAFETY: valid WKWebView on the main thread; the block lives as long as WebKit needs it
        // (WebKit copies it).
        unsafe { wk.evaluateJavaScript_completionHandler(&source, Some(&block)) };
    })
    .await
}

/// `insertText:replacementRange:` (NSTextInputClient) with no replacement range: the text goes
/// in at the caret of the focused element as real text input.
pub async fn insert_text<R: Runtime>(webview: &Webview<R>, text: &str) -> Result<(), String> {
    let text = text.to_string();
    on_main(webview, move |pw, tx: Reply<()>| {
        let r = parts(&pw).and_then(|(wk, _)| {
            let selector = sel!(insertText:replacementRange:);
            // SAFETY: valid WKWebView on the main thread; `respondsToSelector:` is always safe.
            let responds: Bool = unsafe { msg_send![wk, respondsToSelector: selector] };
            if !responds.as_bool() {
                return Err("WKWebView has no insertText:replacementRange:".to_string());
            }
            let s: Retained<NSString> = NSString::from_str(&text);
            // NSNotFound = NSIntegerMax: "no replacement range, insert at the selection".
            let none = NSRange::new(isize::MAX as usize, 0);
            // SAFETY: the selector exists (checked) and takes (id, NSRange) → void.
            let _: () = unsafe { msg_send![wk, insertText: &*s, replacementRange: none] };
            Ok(())
        });
        let _ = tx.send(r);
    })
    .await
}

fn send_key<R: Runtime>(
    webview: &Webview<R>,
    kind: NSEventType,
) -> impl std::future::Future<Output = Result<(), String>> + '_ {
    on_main(webview, move |pw, tx: Reply<()>| {
        let r = parts(&pw).and_then(|(wk, win)| {
            let number = win.map_or(0, |w| w.windowNumber());
            let time = NSProcessInfo::processInfo().systemUptime();
            let cr = NSString::from_str("\r");
            let ev = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind,
                NSPoint::new(0.0, 0.0),
                NSEventModifierFlags::empty(),
                time,
                number,
                None,
                &cr,
                &cr,
                false,
                KEY_RETURN,
            )
            .ok_or_else(|| "NSEvent keyEvent failed".to_string())?;
            // SAFETY: valid WKWebView on the main thread; keyDown:/keyUp: take an NSEvent.
            unsafe {
                if kind == NSEventType::KeyDown {
                    let _: () = msg_send![wk, keyDown: &*ev];
                } else {
                    let _: () = msg_send![wk, keyUp: &*ev];
                }
            }
            Ok(())
        });
        let _ = tx.send(r);
    })
}

/// Return key: `keyDown:` then `keyUp:` with keyCode 36, sent straight to the web view.
pub async fn press_enter<R: Runtime>(webview: &Webview<R>) -> Result<(), String> {
    send_key(webview, NSEventType::KeyDown).await?;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    send_key(webview, NSEventType::KeyUp).await
}

/// WKWebView has no public mute switch: the page script mutes instead.
pub async fn set_muted<R: Runtime>(_webview: &Webview<R>, _muted: bool) -> Result<bool, String> {
    Ok(false)
}

/// Make the window invisible to the seller but still "on screen" for WebKit: fully transparent,
/// clicks pass through, left out of window cycling and Mission Control. A hidden (ordered-out)
/// window's page is `document.hidden` and throttled; a ghost window's page is not.
///
/// It floats above other windows (status-bar level, on every Space, also over full-screen apps):
/// once another window covers it, macOS stops drawing its video (a live's player gave only black
/// frames) even with occlusion detection off. Being fully transparent and click-through, it
/// covers nothing for the seller.
pub async fn set_ghost<R: Runtime>(webview: &Webview<R>, on: bool) -> Result<bool, String> {
    on_main(webview, move |pw, tx: Reply<bool>| {
        let r = parts(&pw).map(|(wk, win)| {
            let Some(win) = win else {
                return false;
            };
            // A ghost sits behind other windows, so macOS reports it occluded and WebKit then
            // treats the page as hidden: timers throttled, no frames drawn (live video and chat
            // came out blank in snapshots). WKWebView's `_setWindowOcclusionDetectionEnabled:`
            // (WebKit SPI, checked before use) makes it ignore occlusion while a ghost.
            let spi = sel!(_setWindowOcclusionDetectionEnabled:);
            // SAFETY: valid WKWebView on the main thread; `respondsToSelector:` is always safe,
            // and the selector takes a BOOL and returns void.
            unsafe {
                let has: Bool = msg_send![wk, respondsToSelector: spi];
                if has.as_bool() {
                    let _: () = msg_send![wk, _setWindowOcclusionDetectionEnabled: Bool::new(!on)];
                }
            }
            let alpha: f64 = if on { 0.0 } else { 1.0 };
            // NSWindowCollectionBehavior CanJoinAllSpaces (1 << 0) | Transient (1 << 3) |
            // IgnoresCycle (1 << 6) | FullScreenAuxiliary (1 << 8).
            let behavior: usize = if on {
                (1 << 0) | (1 << 3) | (1 << 6) | (1 << 8)
            } else {
                0
            };
            // NSStatusWindowLevel (25) while a ghost, NSNormalWindowLevel (0) otherwise.
            let level: isize = if on { 25 } else { 0 };
            // SAFETY: valid NSWindow on the main thread (see `parts`); these setters take plain
            // values and return void.
            unsafe {
                let _: () = msg_send![win, setAlphaValue: alpha];
                let _: () = msg_send![win, setIgnoresMouseEvents: Bool::new(on)];
                let _: () = msg_send![win, setCollectionBehavior: behavior];
                let _: () = msg_send![win, setLevel: level];
                if on {
                    let _: () = msg_send![win, orderFrontRegardless];
                }
            }
            true
        });
        let _ = tx.send(r);
    })
    .await
}

/// How much of the window's top the title bar covers in the coordinates child webviews are
/// placed in (frame height minus `contentLayoutRect` height). Tauri lays child webviews out from
/// the top of the frame on macOS, so without this the title bar hides their top ~28 px.
pub async fn content_top_inset<R: Runtime>(webview: &Webview<R>) -> Result<f64, String> {
    on_main(webview, move |pw, tx: Reply<f64>| {
        let r = parts(&pw).map(|(_, win)| {
            win.map_or(0.0, |w| {
                let frame = w.frame();
                let content = w.contentLayoutRect();
                (frame.size.height - content.size.height).max(0.0)
            })
        });
        let _ = tx.send(r);
    })
    .await
}

/// `takeSnapshotWithConfiguration:completionHandler:` at one pixel per point (a Retina screen
/// would double each side), then JPEG at [`crate::JPEG_QUALITY`].
pub async fn snapshot_jpeg<R: Runtime>(webview: &Webview<R>) -> Result<Vec<u8>, String> {
    on_main(webview, move |pw, tx: Reply<Vec<u8>>| {
        let (wk, win) = match parts(&pw) {
            Ok(p) => p,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.send(Err("not on the main thread".to_string()));
            return;
        };
        // SAFETY: plain object creation and setters on the main thread.
        let config = unsafe { WKSnapshotConfiguration::new(mtm) };
        // `snapshotWidth` is in points and WebKit renders it at the screen's scale, so ask for
        // width / scale points to get one pixel per point.
        // SAFETY: valid WKWebView on the main thread; `bounds` returns a plain NSRect.
        let b: objc2_foundation::NSRect = unsafe { msg_send![wk, bounds] };
        let scale = win.map_or(1.0, |w| w.backingScaleFactor()).max(1.0);
        if b.size.width >= 1.0 {
            let w = NSNumber::new_f64(b.size.width / scale);
            // SAFETY: as above.
            unsafe { config.setSnapshotWidth(Some(&w)) };
        }
        let slot = Arc::new(Mutex::new(Some(tx)));
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let r = if !error.is_null() {
                // SAFETY: WebKit passes a valid NSError or nil.
                Err(unsafe { &*error }.localizedDescription().to_string())
            } else if image.is_null() {
                Err("no snapshot".to_string())
            } else {
                // SAFETY: WebKit passes a valid NSImage or nil.
                jpeg(unsafe { &*image })
            };
            if let Some(tx) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(r);
            }
        });
        // SAFETY: valid WKWebView on the main thread; WebKit copies the block.
        unsafe { wk.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block) };
    })
    .await
}

/// NSImage → JPEG bytes. The snapshot holds one bitmap at the size asked for.
fn jpeg(image: &NSImage) -> Result<Vec<u8>, String> {
    let tiff = image
        .TIFFRepresentation()
        .ok_or_else(|| "snapshot has no bitmap".to_string())?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)
        .ok_or_else(|| "snapshot bitmap unreadable".to_string())?;
    let quality = NSNumber::new_f64(crate::JPEG_QUALITY);
    // SAFETY: NSImageCompressionFactor is an AppKit constant string.
    let key = unsafe { NSImageCompressionFactor };
    let props = NSDictionary::from_slices(&[key], &[&*quality as &AnyObject]);
    // SAFETY: the properties are an NSDictionary<NSBitmapImageRepPropertyKey, id> as required.
    let data =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::JPEG, &props) }
            .ok_or_else(|| "JPEG encoding failed".to_string())?;
    Ok(data.to_vec())
}

/// What `beginActivity` gives back; ending it lets the computer sleep again.
pub type AwakeToken = Retained<ProtocolObject<dyn NSObjectProtocol>>;

/// "PreventUserIdleSystemSleep" in `pmset -g assertions`; also keeps App Nap away. With
/// `screen`, also "PreventUserIdleDisplaySleep": the screen stays on.
pub fn begin_awake(screen: bool) -> Option<AwakeToken> {
    let (options, why) = if screen {
        (
            NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled,
            "TikTok live in progress, watching who is on camera",
        )
    } else {
        (NSActivityOptions::UserInitiated, "TikTok live in progress")
    };
    Some(
        NSProcessInfo::processInfo()
            .beginActivityWithOptions_reason(options, &NSString::from_str(why)),
    )
}

pub fn end_awake(held: AwakeToken) {
    // SAFETY: the token came from beginActivity of the same (only) NSProcessInfo.
    unsafe { NSProcessInfo::processInfo().endActivity(&held) };
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionDeclareUserActivity(
        name: *const std::ffi::c_void,
        kind: u32,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// Turns the screen on when it is asleep, as a touch of the mouse would (`kIOPMUserActiveLocal`).
/// True when it was asleep.
pub fn wake_screen() -> bool {
    // SAFETY: plain calls without pointers.
    if unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } == 0 {
        return false;
    }
    let name = NSString::from_str("TikTok live in progress, watching who is on camera");
    let mut id = 0u32;
    // SAFETY: an NSString is a CFStringRef (toll-free bridged) and lives through the call; `id`
    // is a valid out pointer. kIOPMUserActiveLocal = 0. The screen is on once this returns; the
    // assertion itself is not needed after that.
    unsafe {
        let name: *const NSString = &*name;
        if IOPMAssertionDeclareUserActivity(name.cast(), 0, &mut id) == 0 {
            IOPMAssertionRelease(id);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turns the real screen off for a few seconds: run by hand only,
    /// `cargo test -p phang-native wakes_the_screen -- --ignored`.
    #[test]
    #[ignore]
    fn wakes_the_screen() {
        let asleep = || unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } != 0;
        assert!(!wake_screen(), "the screen was on: nothing to do");
        std::process::Command::new("pmset")
            .arg("displaysleepnow")
            .status()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert!(asleep(), "pmset did not turn the screen off");
        assert!(wake_screen());
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(!asleep(), "the screen is still off");
    }
}
