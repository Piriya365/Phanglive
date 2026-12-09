//! `PHANGLIVE_TYPING_SELFTEST=<url>`: a hidden test hook. Needs `PHANGLIVE_DATA` (a scratch
//! folder; the app refuses otherwise). Run it with `selftest/run.sh`, which serves
//! `selftest/comment-box.html` on 127.0.0.1.
//!
//! Checks, printing one `SELFTEST …` line each, then `SELFTEST PASS` / `SELFTEST FAIL: …` and
//! exits 0 / 1 (after the normal shutdown: lives stopped, database checkpointed):
//! 1. the main window (hidden, incognito) got `window.phang` with preload.js's 11 functions, and a
//!    call goes through the ACL (`fetchStreamKey` → `ยังไม่รองรับในรุ่นนี้`);
//! 2. a page on another origin, in a window labelled like a hub window, can reach neither a main
//!    command nor the frame ingest command;
//! 3. [`phang_native::type_comment`] types a Thai + emoji comment into the page's comment box in a
//!    hidden window: the page sees the text, trusted input events and a trusted Enter;
//! 4. a box that keeps its text gives keeper.js's "not taken" error, and a page without a box
//!    gives keeper.js's "no box" error.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use url::Url;

use crate::app::{MAIN_LABEL, Shell};
use crate::scripts;

pub const TEXT: &str = "ราคาเท่าไหร่คะ 🔥 ส่งฟรี ok";

pub async fn run(app: AppHandle, shell: Arc<Shell>, url: String) {
    let code = match checks(&app, &shell, &url).await {
        Ok(()) => {
            println!("SELFTEST PASS");
            0
        }
        Err(e) => {
            println!("SELFTEST FAIL: {e}");
            1
        }
    };
    shell.exit_code.store(code, Ordering::SeqCst);
    app.exit(code);
}

async fn eval(w: &WebviewWindow, js: &str) -> Result<Value, String> {
    phang_native::eval_json(w.as_ref(), js).await
}

/// Polls `js` until it is truthy (not null/false) and returns it.
async fn wait_for(w: &WebviewWindow, js: &str, limit: Duration) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        if let Ok(v) = eval(w, js).await
            && !v.is_null()
            && v != Value::Bool(false)
        {
            return Ok(v);
        }
        if start.elapsed() > limit {
            return Err(format!("timed out waiting for {js}"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// `Ok` / `Err(<text>)` with the Thai text as is (Debug would escape the tone marks).
fn show(r: &Result<(), String>) -> String {
    match r {
        Ok(()) => "Ok".to_string(),
        Err(e) => format!("Err({e})"),
    }
}

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

async fn checks(app: &AppHandle, shell: &Shell, url: &str) -> Result<(), String> {
    println!(
        "SELFTEST engine in-process on 127.0.0.1:{} data={}",
        shell.port,
        shell.data_dir.display()
    );

    // 1. main window shim + ACL for the engine origin.
    let main = app.get_webview_window(MAIN_LABEL).ok_or("no main window")?;
    wait_for(
        &main,
        "document.readyState==='complete'&&!!window.phang",
        Duration::from_secs(20),
    )
    .await?;
    let keys = eval(&main, "Object.keys(window.phang)").await?;
    println!("SELFTEST main window.phang = {keys}");
    check(
        keys == json!(scripts::SHIM_FUNCTIONS),
        "window.phang functions differ from preload.js",
    )?;
    eval(
        &main,
        "(window.__st=null,window.phang.fetchStreamKey('x').then(r=>window.__st={resolved:r},e=>window.__st={rejected:String(e)}),true)",
    )
    .await?;
    let st = wait_for(&main, "window.__st", Duration::from_secs(10)).await?;
    println!("SELFTEST main fetchStreamKey -> {st}");
    check(
        st == json!({"resolved": {"ok": false, "error": "ยังไม่รองรับในรุ่นนี้"}}),
        "main window command did not go through",
    )?;

    // 2. the test page: another origin, hidden, labelled like a hub window.
    let page_url = Url::parse(url).map_err(|e| format!("bad url: {e}"))?;
    let w = WebviewWindowBuilder::new(app, "hub-0-selftest", WebviewUrl::External(page_url))
        .title("selftest")
        .inner_size(600.0, 300.0)
        .visible(false)
        .focused(false)
        .incognito(true)
        .build()
        .map_err(|e| e.to_string())?;
    wait_for(
        &w,
        "document.readyState==='complete'&&!!document.getElementById('box')",
        Duration::from_secs(20),
    )
    .await?;
    eval(
        &w,
        r#"(()=>{window.__acl={};const T=window.__TAURI_INTERNALS__;
          const t=(k,p)=>p.then(r=>window.__acl[k]='allowed '+JSON.stringify(r),e=>window.__acl[k]='rejected: '+String(e));
          if(!T){window.__acl={main:'no ipc',ingest:'no ipc'};return true;}
          t('main',T.invoke('phang_fetch_stream_key',{accountId:'x'}));
          t('ingest',T.invoke('phang_ingest_frame',new Uint8Array([1,2,3]),{headers:{'Phang-Kind':'ws'}}));
          return true;})()"#,
    )
    .await?;
    let acl = wait_for(
        &w,
        "window.__acl.main&&window.__acl.ingest&&window.__acl",
        Duration::from_secs(10),
    )
    .await?;
    println!("SELFTEST other-origin page: main command {}", acl["main"]);
    println!(
        "SELFTEST other-origin page: ingest command {}",
        acl["ingest"]
    );
    let blocked = |k: &str| acl[k].as_str().is_some_and(|s| !s.starts_with("allowed"));
    check(
        blocked("main") && blocked("ingest"),
        "a page on another origin reached a command",
    )?;

    // 2b. what the page sees while hidden: visibility and timer rate (TikTok may pause when hidden).
    let probe = |label: &'static str, w: tauri::WebviewWindow| async move {
        let _ = eval(&w, "(window.__ticks=0,clearInterval(window.__iv),window.__iv=setInterval(()=>window.__ticks++,100),true)").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let v = eval(
            &w,
            "({vis:document.visibilityState,hidden:document.hidden,ticks:window.__ticks})",
        )
        .await;
        println!(
            "SELFTEST probe {label}: {}",
            v.map(|v| v.to_string()).unwrap_or_else(|e| e)
        );
    };
    probe("hidden", w.clone()).await;
    if cfg!(target_os = "macos") {
        let _ = w.show();
        let ghost = phang_native::set_ghost(w.as_ref(), true).await;
        println!("SELFTEST ghost = {ghost:?}");
        probe("ghost-shown", w.clone()).await;
        // Hub windows type as ghosts: check that path too.
        let r = phang_native::type_comment(w.as_ref(), "ghost ✓").await;
        let sent = eval(
            &w,
            "(()=>{const s=window.__sent;window.__sent=[];return s;})()",
        )
        .await?;
        println!(
            "SELFTEST ghost type_comment -> {} page received = {sent}",
            show(&r)
        );
        check(
            r.is_ok()
                && sent == json!([{"text": "ghost ✓", "trusted": true, "inputTrusted": true}]),
            "typing into a ghost window failed",
        )?;
        let _ = phang_native::set_ghost(w.as_ref(), false).await;
        let _ = w.hide();
    }

    // 3. type a comment in the hidden window.
    println!(
        "SELFTEST window visible = {}",
        w.is_visible().unwrap_or(true)
    );
    let t0 = Instant::now();
    let r = phang_native::type_comment(w.as_ref(), TEXT).await;
    println!(
        "SELFTEST type_comment(\"{TEXT}\") -> {} in {} ms",
        show(&r),
        t0.elapsed().as_millis()
    );
    let sent = eval(&w, "window.__sent").await?;
    println!("SELFTEST page received = {sent}");
    check(r.is_ok(), "type_comment failed")?;
    check(
        sent == json!([{"text": TEXT, "trusted": true, "inputTrusted": true}]),
        "page did not receive exactly the text with trusted input + trusted Enter",
    )?;

    // 4. keeper.js's two error paths.
    eval(&w, "(window.__noClear=true,true)").await?;
    let r = phang_native::type_comment(w.as_ref(), "ค้าง").await;
    println!("SELFTEST box keeps text -> {}", show(&r));
    check(
        r == Err(phang_native::MSG_NOT_TAKEN.to_string()),
        "expected the not-taken error",
    )?;
    eval(
        &w,
        "(document.getElementById('box').parentElement.remove(),true)",
    )
    .await?;
    let r = phang_native::type_comment(w.as_ref(), "ไม่มีช่อง").await;
    println!("SELFTEST no comment box -> {}", show(&r));
    check(
        r == Err("ไม่พบช่องพิมพ์คอมเมนต์ (ไลฟ์อาจยังไม่ขึ้น หรือช่องนี้ปิดคอมเมนต์)".to_string()),
        "expected the no-box error",
    )?;
    println!(
        "SELFTEST window still hidden = {}",
        !w.is_visible().unwrap_or(true)
    );
    let _ = w.destroy();
    Ok(())
}
