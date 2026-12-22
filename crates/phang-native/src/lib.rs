//! Native webview helpers for ผังไลฟ์'s shared reply hub: type one comment into a TikTok live page
//! the way a person would, so the page sees trusted input.
//!
//! [`type_comment`] is a port of `typeComment` in `electron/keeper.js`, step for step:
//!
//! 1. run [`FOCUS_COMMENT_JS`] (find the comment box, clear it, focus it) and read its result;
//! 2. wait 250 ms, insert the text as real text input
//!    (Electron `webContents.insertText`);
//! 3. wait 400–900 ms, press Enter (Electron `sendInputEvent` keyDown/char/keyUp);
//! 4. wait 1.5 s and run [`COMMENT_LEFT_JS`]: text still in the box means TikTok did not take it.
//!
//! Per OS (see `native/`):
//! - **macOS** (WKWebView): `evaluateJavaScript:completionHandler:`, `insertText:replacementRange:`
//!   and `NSEvent` keyDown/keyUp keyCode 36 sent straight to the view
//!   (proven in `spikes/typing-webkit`, also with the window hidden).
//! - **Windows** (WebView2): `ExecuteScript`, CDP `Input.insertText` and `Input.dispatchKeyEvent`
//!   through `CallDevToolsProtocolMethod` (the same mechanism Electron uses). Not run yet.
//!
//! The JavaScript and the Thai error texts are the ones keeper.js uses, unchanged.

use std::time::Duration;

use serde_json::Value;
use tauri::{Runtime, Webview};

mod awake;
mod native;
pub mod speech;

pub use awake::{Awake, Keep};

/// Turns the screen on when it is asleep (macOS; elsewhere nothing). True when it was asleep.
pub fn wake_screen() -> bool {
    native::wake_screen()
}

/// Finds the live page's comment box (TikTok's own page), clears it and focuses it.
/// Verbatim from `electron/keeper.js` (`FOCUS_COMMENT_JS`).
pub const FOCUS_COMMENT_JS: &str = r#"(()=>{try{
  const vis=(el)=>{const r=el.getBoundingClientRect();const st=getComputedStyle(el);return r.width>20&&r.height>8&&st.visibility!=='hidden'&&st.display!=='none';};
  const sel='[data-e2e*="comment"] [contenteditable="true"],[data-e2e*="comment"] [contenteditable="plaintext-only"],[data-e2e*="chat"] [contenteditable],div[contenteditable="plaintext-only"],div[contenteditable="true"][placeholder],div[contenteditable="true"],textarea';
  const list=[...document.querySelectorAll(sel)].filter(vis);
  const el=list[list.length-1];
  if(!el){const login=/login|เข้าสู่ระบบ|log in/i.test(document.body?document.body.innerText.slice(0,4000):'');return{ok:false,msg:login?'บัญชีตอบกลางยังไม่ได้เข้าสู่ระบบ TikTok ในหน้านี้':'ไม่พบช่องพิมพ์คอมเมนต์ (ไลฟ์อาจยังไม่ขึ้น หรือช่องนี้ปิดคอมเมนต์)'};}
  window.__phangBox=el;
  el.focus();
  if(el.tagName==='TEXTAREA'){el.select();}else{const r=document.createRange();r.selectNodeContents(el);const s=getSelection();s.removeAllRanges();s.addRange(r);}
  document.execCommand('delete');
  const a=(n)=>String(el.getAttribute(n)||'').slice(0,40);
  return{ok:true,box:el.tagName.toLowerCase()+' e2e='+a('data-e2e')+' placeholder='+(a('placeholder')||a('aria-label'))+' of '+list.length};
}catch(e){return{ok:false,msg:String(e&&e.message||e)};}})()"#;

/// What is left in the focused box after Enter. Verbatim from `electron/keeper.js`.
pub const COMMENT_LEFT_JS: &str = r#"(()=>{const el=document.activeElement;if(!el)return'';return String(el.tagName==='TEXTAREA'?el.value:el.innerText||'').trim();})()"#;

/// keeper.js: `(f && f.msg) || 'ไม่พบช่องพิมพ์คอมเมนต์'`.
/// Text of the box FOCUS_COMMENT_JS picked (falls back to the focused element).
pub const BOX_TEXT_JS: &str = r#"(()=>{const el=(window.__phangBox&&window.__phangBox.isConnected)?window.__phangBox:document.activeElement;if(!el)return'';return String(el.tagName==='TEXTAREA'?el.value:el.innerText||'').trim();})()"#;

pub const MSG_NOT_TYPED: &str = "พิมพ์ข้อความไม่เข้าในช่องคอมเมนต์";
pub const MSG_NO_BOX: &str = "ไม่พบช่องพิมพ์คอมเมนต์";
/// keeper.js: the box still holds text after Enter.
pub const MSG_NOT_TAKEN: &str = "พิมพ์แล้วแต่ TikTok ไม่รับคอมเมนต์ (ช่องยังค้างข้อความ)";
/// New: the page did not answer a script in time (Electron would wait forever).
pub const MSG_PAGE_TIMEOUT: &str = "หน้าเว็บไม่ตอบ (หมดเวลารอ)";
/// New: this OS has no native typing.
pub const MSG_UNSUPPORTED: &str = "เครื่องนี้ยังพิมพ์คอมเมนต์อัตโนมัติไม่ได้";

/// How long one native call may take before it counts as failed.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// Wraps a script so that whatever it returns comes back as a JSON string, never `undefined`
/// (WebKit's async `evaluateJavaScript` hangs on `undefined`, see spike-typing-macos.md).
pub fn json_wrapped(js: &str) -> String {
    format!(
        "(()=>{{try{{const __v=({js});return __v===undefined?'null':JSON.stringify(__v);}}catch(e){{return JSON.stringify({{__phangError:String(e&&e.message||e)}});}}}})()"
    )
}

/// Runs a script in the page's main frame and returns its result as JSON.
///
/// The script must be an expression (an IIFE is fine). Promises are not awaited.
pub async fn eval_json<R: Runtime>(webview: &Webview<R>, js: &str) -> Result<Value, String> {
    let raw = native::eval_string(webview, &json_wrapped(js)).await?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| format!("bad script result: {e}"))?;
    if let Some(msg) = v.get("__phangError").and_then(Value::as_str) {
        return Err(msg.to_string());
    }
    Ok(v)
}

/// The `{ok, msg}` answer of [`FOCUS_COMMENT_JS`] → `Ok(())` or keeper.js's error text.
pub fn focus_outcome(v: &Value) -> Result<(), String> {
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let msg = v
        .get("msg")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(MSG_NO_BOX);
    Err(msg.to_string())
}

/// The answer of [`COMMENT_LEFT_JS`] → `Ok(())` when the box is empty.
/// After typing, the box must hold something (else the text never arrived and an empty box
/// after Enter would look like success).
pub fn typed_outcome(v: &Value) -> Result<(), String> {
    match v.as_str() {
        Some(s) if !s.is_empty() => Ok(()),
        _ => Err(MSG_NOT_TYPED.to_string()),
    }
}

pub fn left_outcome(v: &Value) -> Result<(), String> {
    match v.as_str() {
        Some(s) if !s.is_empty() => Err(MSG_NOT_TAKEN.to_string()),
        _ => Ok(()),
    }
}

/// keeper.js waits `400 + Math.floor(Math.random() * 500)` ms between the text and Enter.
pub fn think_pause() -> Duration {
    Duration::from_millis(400 + fastrand::u64(0..500))
}

/// Types one comment the way a person would: focus the box, insert the text, press Enter, and
/// check the box emptied (port of keeper.js `typeComment`).
///
/// Works with the window hidden. Must not be called on the main thread (it waits for it).
pub async fn type_comment<R: Runtime>(webview: &Webview<R>, text: &str) -> Result<(), String> {
    native::prepare_focus(webview).await?;
    let focus = eval_json(webview, FOCUS_COMMENT_JS).await?;
    focus_outcome(&focus)?;
    phang_log::log!(
        "type_comment: box {}",
        focus.get("box").and_then(Value::as_str).unwrap_or("?")
    );
    tokio::time::sleep(Duration::from_millis(250)).await;
    native::insert_text(webview, text).await?;
    tokio::time::sleep(think_pause()).await;
    let typed = typed_outcome(&eval_json(webview, BOX_TEXT_JS).await?);
    phang_log::log!("type_comment: typed {typed:?}");
    typed?;
    native::press_enter(webview).await?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let left = left_outcome(&eval_json(webview, BOX_TEXT_JS).await?);
    phang_log::log!("type_comment: after Enter {left:?}");
    left
}

/// Mutes the page's audio natively where the OS allows it (WebView2 `IsMuted`). Returns
/// `Ok(false)` where there is no native switch (WKWebView): use a page script there.
/// Hide a window from the seller without the page counting as hidden (macOS). Returns whether
/// this platform did it; elsewhere the caller parks the window off-screen.
pub async fn set_ghost<R: Runtime>(webview: &Webview<R>, on: bool) -> Result<bool, String> {
    native::set_ghost(webview, on).await
}

/// Height of the window top that the title bar covers in child-webview coordinates (macOS);
/// 0 where child webviews already start below it.
pub async fn content_top_inset<R: Runtime>(webview: &Webview<R>) -> Result<f64, String> {
    native::content_top_inset(webview).await
}

pub async fn set_muted<R: Runtime>(webview: &Webview<R>, muted: bool) -> Result<bool, String> {
    native::set_muted(webview, muted).await
}

/// JPEG quality of [`snapshot_jpeg`] (0–1): small files, comments still readable.
pub const JPEG_QUALITY: f64 = 0.6;

/// A JPEG of what the page shows right now (the whole web view, at the screen's scale).
/// Works with the window hidden from the seller (ghost or parked off-screen).
pub async fn snapshot_jpeg<R: Runtime>(webview: &Webview<R>) -> Result<Vec<u8>, String> {
    native::snapshot_jpeg(webview).await
}

/// The three CDP key events for Return, in Electron's order (keyDown, char, keyUp).
///
/// Electron's `sendInputEvent({type:'keyDown'})` is a raw key down (no text) and the `char`
/// event carries the "\r"; CDP's `keyDown` *with* text would type a second Enter, so the down
/// event is sent as `rawKeyDown`.
pub fn cdp_enter_events() -> [serde_json::Value; 3] {
    let base = |kind: &str, text: Option<&str>| {
        let mut v = serde_json::json!({
            "type": kind,
            "key": "Enter",
            "code": "Enter",
            "windowsVirtualKeyCode": 13,
            "nativeVirtualKeyCode": 13,
        });
        if let Some(t) = text {
            v["text"] = t.into();
            v["unmodifiedText"] = t.into();
        }
        v
    };
    [
        base("rawKeyDown", None),
        base("char", Some("\r")),
        base("keyUp", None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn focus_ok_and_errors() {
        assert_eq!(focus_outcome(&json!({"ok": true})), Ok(()));
        assert_eq!(
            focus_outcome(&json!({"ok": false, "msg": "บัญชีตอบกลางยังไม่ได้เข้าสู่ระบบ TikTok ในหน้านี้"})),
            Err("บัญชีตอบกลางยังไม่ได้เข้าสู่ระบบ TikTok ในหน้านี้".to_string())
        );
        assert_eq!(
            focus_outcome(&json!({"ok": false})),
            Err(MSG_NO_BOX.to_string())
        );
        assert_eq!(
            focus_outcome(&json!({"ok": false, "msg": ""})),
            Err(MSG_NO_BOX.to_string())
        );
        assert_eq!(focus_outcome(&Value::Null), Err(MSG_NO_BOX.to_string()));
    }

    #[test]
    fn typed_outcome_needs_text() {
        assert_eq!(typed_outcome(&json!("สวัสดี")), Ok(()));
        assert_eq!(typed_outcome(&json!("")), Err(MSG_NOT_TYPED.to_string()));
        assert_eq!(typed_outcome(&Value::Null), Err(MSG_NOT_TYPED.to_string()));
    }

    #[test]
    fn left_outcome_matches_keeper() {
        assert_eq!(left_outcome(&json!("")), Ok(()));
        assert_eq!(left_outcome(&Value::Null), Ok(()));
        assert_eq!(left_outcome(&json!("ค้าง")), Err(MSG_NOT_TAKEN.to_string()));
    }

    #[test]
    fn think_pause_range() {
        for _ in 0..200 {
            let d = think_pause().as_millis();
            assert!((400..900).contains(&d), "{d}");
        }
    }

    #[test]
    fn wrapped_script_is_an_expression() {
        let w = json_wrapped("1+1");
        assert!(w.starts_with("(()=>{") && w.ends_with("})()"));
        assert!(w.contains("const __v=(1+1);"));
        assert!(w.contains("'null'"));
    }

    #[test]
    fn cdp_enter_is_one_enter() {
        let [down, ch, up] = cdp_enter_events();
        assert_eq!(down["type"], "rawKeyDown");
        assert!(down.get("text").is_none());
        assert_eq!(ch["type"], "char");
        assert_eq!(ch["text"], "\r");
        assert_eq!(up["type"], "keyUp");
        for e in [&down, &ch, &up] {
            assert_eq!(e["key"], "Enter");
            assert_eq!(e["code"], "Enter");
            assert_eq!(e["windowsVirtualKeyCode"], 13);
        }
    }

    #[test]
    fn scripts_are_keepers() {
        // Spot-check that the scripts were copied, not rewritten.
        assert!(FOCUS_COMMENT_JS.contains("document.execCommand('delete');"));
        assert!(FOCUS_COMMENT_JS.contains("ไม่พบช่องพิมพ์คอมเมนต์ (ไลฟ์อาจยังไม่ขึ้น หรือช่องนี้ปิดคอมเมนต์)"));
        assert!(COMMENT_LEFT_JS.contains("document.activeElement"));
    }
}
