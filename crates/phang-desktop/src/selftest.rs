//! `PHANGLIVE_TYPING_SELFTEST=<url>`: a hidden test hook. Needs `PHANGLIVE_DATA` (a scratch
//! folder; the app refuses otherwise). Run it with `selftest/run.sh`, which serves
//! `selftest/comment-box.html` on 127.0.0.1.
//!
//! Checks, printing one `SELFTEST …` line each, then `SELFTEST PASS` / `SELFTEST FAIL: …` and
//! exits 0 / 1 (after the normal shutdown: lives stopped, database checkpointed):
//! 1. the main window (hidden, incognito) got `window.phang` with preload.js's 11 functions (+ openCaptures, captureSettings, pickCaptureFolder, captureStatus, lastSnapshot, avatars, openPrivacySettings, saveComments, updateState, updateCheck, updateInstall), and a
//!    call goes through the ACL (`fetchStreamKey` → `ยังไม่รองรับในรุ่นนี้`);
//! 2. a page on another origin, in a window labelled like a hub window, can reach neither a main
//!    command nor the frame ingest command;
//! 3. [`phang_native::type_comment`] types a Thai + emoji comment into the page's comment box in a
//!    hidden window: the page sees the text, trusted input events and a trusted Enter;
//! 4. a box that keeps its text gives keeper.js's "not taken" error, and a page without a box
//!    gives keeper.js's "no box" error;
//! 5. the monitor panel, showing `selftest/live-page.html` (same server) instead of TikTok: one
//!    channel, then the wall, then "✕ ปิดแผง". The UI webview shrinks to the left part, the panel's
//!    header strip and pages sit on the right without overlapping it, the panel follows a window
//!    resize, its sound link mutes the page, its pages can't reach any command, and closing gives
//!    the UI the whole window back.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::{AppHandle, LogicalSize, Manager, Webview, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use crate::app::{MAIN_LABEL, Shell, lock};
use crate::monitor::{self, Area, Channel, Mode, Profile};
use crate::scripts;

/// The panel's stand-in for a TikTok live page, next to the self-test's URL.
pub const PANEL_PAGE: &str = "live-page.html";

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

async fn eval(w: &Webview, js: &str) -> Result<Value, String> {
    phang_native::eval_json(w, js).await
}

/// Polls `js` until it is truthy (not null/false) and returns it.
async fn wait_for(w: &Webview, js: &str, limit: Duration) -> Result<Value, String> {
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

async fn checks(app: &AppHandle, shell: &Arc<Shell>, url: &str) -> Result<(), String> {
    println!(
        "SELFTEST engine in-process on 127.0.0.1:{} data={}",
        shell.port,
        shell.data_dir.display()
    );

    // 1. main window shim + ACL for the engine origin.
    let main = app.get_webview(MAIN_LABEL).ok_or("no main webview")?;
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
    // Snapshot settings: a change is applied, saved, and read back.
    eval(
        &main,
        "(window.__cs=null,window.phang.captureSettings({for:['Shop.th'],everySeconds:60,keepDays:7,customFolder:'/etc'}).then(r=>window.__cs=r,e=>window.__cs={rejected:String(e)}),true)",
    )
    .await?;
    let cs = wait_for(&main, "window.__cs", Duration::from_secs(10)).await?;
    println!("SELFTEST main captureSettings -> {cs}");
    check(
        cs["enabled"] == json!(true)
            && cs["everySeconds"] == json!(60)
            && cs["keepDays"] == json!(7)
            // A folder can't be set from the page, only through the native picker.
            && cs["customFolder"].is_null()
            && cs["folder"] == json!(shell.data_dir.join("captures").to_string_lossy())
            && crate::capture::AllSettings::load(&shell.data_dir)
                .of("shop.th")
                .every_seconds
                == 60
            && lock(&shell.capture).of("other").every_seconds == 30,
        "capture settings were not saved",
    )?;
    // Snapshot status: no hub windows here, so no lives; the permission page exists on macOS.
    eval(
        &main,
        "(window.__cst=null,window.phang.captureStatus().then(r=>window.__cst=r,e=>window.__cst={rejected:String(e)}),true)",
    )
    .await?;
    let cst = wait_for(&main, "window.__cst", Duration::from_secs(10)).await?;
    println!("SELFTEST main captureStatus -> {cst}");
    check(
        cst["lives"] == json!([])
            && cst["settings"]["own"]["shop.th"]["keepDays"] == json!(7)
            && cst["settings"]["shared"]["keepDays"] == json!(0)
            && cst["canOpenSettings"] == json!(cfg!(target_os = "macos")),
        "capture status is wrong",
    )?;
    // What is in a channel's folder now: goes down when a snapshot is deleted there.
    let day = shell.data_dir.join("captures/@shop.th/2026-12-19");
    std::fs::create_dir_all(&day).map_err(|e| e.to_string())?;
    for f in ["10-00-00.jpg", "10-00-30.jpg", "notes.jpg"] {
        std::fs::write(day.join(f), b"x").map_err(|e| e.to_string())?;
    }
    for want in [2, 1] {
        eval(
            &main,
            "(window.__st=null,window.phang.stored('shop.th').then(r=>window.__st=r,e=>window.__st={rejected:String(e)}),true)",
        )
        .await?;
        let st = wait_for(&main, "window.__st", Duration::from_secs(10)).await?;
        check(
            st == json!({"snapshots": want}),
            "the snapshots here were counted wrong",
        )?;
        let _ = std::fs::remove_file(day.join("10-00-00.jpg"));
    }
    // Auto-update: a debug build says it doesn't update itself, and won't install anything.
    eval(
        &main,
        "(window.__up=null,Promise.all([window.phang.updateState(),window.phang.updateInstall()]).then(r=>window.__up=r,e=>window.__up={rejected:String(e)}),true)",
    )
    .await?;
    let up = wait_for(&main, "window.__up", Duration::from_secs(10)).await?;
    println!("SELFTEST main update -> {up}");
    check(
        up[0]["phase"] == json!("unsupported")
            && up[0]["current"] == json!(env!("CARGO_PKG_VERSION"))
            && up[1]["ok"] == json!(false),
        "auto-update state is wrong",
    )?;
    // Comments download of a live that doesn't exist: an error, no save dialog.
    eval(
        &main,
        "(window.__sc=null,window.phang.saveComments('nope','shop').then(r=>window.__sc=r,e=>window.__sc={rejected:String(e)}),true)",
    )
    .await?;
    let sc = wait_for(&main, "window.__sc", Duration::from_secs(10)).await?;
    println!("SELFTEST main saveComments -> {sc}");
    check(
        sc == json!({"ok": false, "error": "ไม่พบไลฟ์นี้"}),
        "comments download of an unknown live did not fail cleanly",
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
        w.as_ref(),
        "document.readyState==='complete'&&!!document.getElementById('box')",
        Duration::from_secs(20),
    )
    .await?;
    eval(
        w.as_ref(),
        r#"(()=>{window.__acl={};const T=window.__TAURI_INTERNALS__;
          const t=(k,p)=>p.then(r=>window.__acl[k]='allowed '+JSON.stringify(r),e=>window.__acl[k]='rejected: '+String(e));
          if(!T){window.__acl={main:'no ipc',ingest:'no ipc'};return true;}
          t('main',T.invoke('phang_fetch_stream_key',{accountId:'x'}));
          t('ingest',T.invoke('phang_ingest_frame',new Uint8Array([1,2,3]),{headers:{'Phang-Kind':'ws'}}));
          return true;})()"#,
    )
    .await?;
    let acl = wait_for(
        w.as_ref(),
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
        let _ = eval(w.as_ref(), "(window.__ticks=0,window.__frames=0,clearInterval(window.__iv),window.__iv=setInterval(()=>window.__ticks++,100),window.__raf||(window.__raf=1,(function f(){window.__frames++;requestAnimationFrame(f);})()),true)").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let v = eval(
            w.as_ref(),
            "({vis:document.visibilityState,hidden:document.hidden,ticks:window.__ticks,frames:window.__frames})",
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

        // In real use other windows would cover the ghost; macOS then reports it occluded and
        // stops drawing (live video and chat came out blank). An opaque always-on-top window over
        // it must not do that.
        let pos = w.outer_position().map_err(|e| e.to_string())?;
        let size = w.outer_size().map_err(|e| e.to_string())?;
        let cover = WebviewWindowBuilder::new(
            app,
            "selftest-cover",
            WebviewUrl::External(
                Url::parse("data:text/html,<body style=background:#888>")
                    .map_err(|e| e.to_string())?,
            ),
        )
        .title("cover")
        .decorations(false)
        .focused(false)
        .always_on_top(true)
        .incognito(true)
        .build()
        .map_err(|e| e.to_string())?;
        let _ = cover.set_position(tauri::PhysicalPosition::new(pos.x - 40, pos.y - 40));
        let _ = cover.set_size(tauri::PhysicalSize::new(size.width + 80, size.height + 80));
        tokio::time::sleep(Duration::from_millis(500)).await;
        probe("ghost-covered", w.clone()).await;
        let _ = eval(
            w.as_ref(),
            "(()=>{const v=document.getElementById('mv');if(v)v.remove();return true;})()",
        )
        .await;
        mse_check(&w).await?;
        let frames = eval(w.as_ref(), "window.__frames").await?;
        check(
            frames.as_u64().is_some_and(|f| f >= 60),
            "a covered ghost window stopped drawing",
        )?;
        // Hub windows type as ghosts: check that path too.
        let r = phang_native::type_comment(w.as_ref(), "ghost ✓").await;
        let sent = eval(
            w.as_ref(),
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
        // Live snapshots are taken from ghost windows too.
        let shot = phang_native::snapshot_jpeg(w.as_ref()).await;
        let size = shot
            .as_ref()
            .ok()
            .and_then(|j| crate::capture::jpeg_size(j));
        println!(
            "SELFTEST ghost snapshot -> {} bytes, {size:?} px",
            shot.as_ref()
                .map_or_else(|e| e.clone(), |j| j.len().to_string())
        );
        if let Ok(j) = &shot {
            let _ = std::fs::write(shell.data_dir.join("selftest-snapshot.jpg"), j);
        }
        check(
            shot.as_ref()
                .is_ok_and(|j| j.len() > 2_000 && j.len() < 1_000_000)
                && size.is_some_and(|(w, h)| w == 600 && (250..=300).contains(&h)),
            "snapshot of a ghost window failed (want a 600 px wide JPEG under 1 MB)",
        )?;
        // A playing video (fed from a canvas, like a live page's player fed by script): its
        // still goes over it for the snapshot, and is gone afterwards.
        eval(
            w.as_ref(),
            r#"(()=>{const c=document.createElement('canvas');c.width=320;c.height=180;const g=c.getContext('2d');
              const draw=()=>{g.fillStyle='#e5571a';g.fillRect(0,0,320,180);g.fillStyle='#fff';g.font='40px sans-serif';g.fillText('LIVE '+Date.now()%1000,20,100);};
              draw();setInterval(draw,100);
              const v=document.createElement('video');v.id='sv';v.muted=true;v.autoplay=true;v.playsInline=true;
              v.style.cssText='position:absolute;left:300px;top:120px;width:240px;height:135px;background:#000';
              v.srcObject=c.captureStream(10);document.body.appendChild(v);v.play().catch(()=>{});return true;})()"#,
        )
        .await?;
        let playing = wait_for(
            w.as_ref(),
            "(()=>{const v=document.getElementById('sv');return v&&v.readyState>=2&&v.videoWidth>0;})()",
            Duration::from_secs(10),
        )
        .await;
        let still = eval(w.as_ref(), crate::capture::VIDEO_STILL_JS).await?;
        let ready = wait_for(
            w.as_ref(),
            "window.__phangShot==='ready'",
            Duration::from_secs(5),
        )
        .await;
        let _ = eval(w.as_ref(), crate::capture::VIDEO_STILL_CLEANUP_JS).await;
        println!(
            "SELFTEST video still: playing {} overlay {still} ready {}",
            playing.is_ok(),
            ready.is_ok()
        );
        check(
            playing.is_ok() && still == json!("overlay") && ready.is_ok(),
            "could not put a still of the video over it",
        )?;
        let shot = crate::capture::snapshot_with_video(w.as_ref())
            .await
            .map(|(j, area)| {
                println!("SELFTEST video area = {area:?}");
                (j, area)
            });
        check(
            matches!(&shot, Ok((_, Some(a))) if a.2 > 0.0 && a.3 > 0.0),
            "the snapshot has no video in it",
        )?;
        let shot = shot.map(|(j, _)| j);
        let left = eval(w.as_ref(), "!!document.getElementById('__phang_shot')").await?;
        if let Ok(j) = &shot {
            // `PHANGLIVE_SELFTEST_OUT=<folder>` keeps it for a look (run.sh deletes its scratch).
            if let Some(dir) = std::env::var_os("PHANGLIVE_SELFTEST_OUT") {
                let _ = std::fs::write(std::path::Path::new(&dir).join("selftest-video.jpg"), j);
            }
        }
        println!(
            "SELFTEST video snapshot -> {} bytes, overlay left behind = {left}",
            shot.as_ref()
                .map_or_else(|e| e.clone(), |j| j.len().to_string())
        );
        check(
            shot.is_ok() && left == json!(false),
            "snapshot with video failed",
        )?;
        let _ = cover.destroy();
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
    let sent = eval(w.as_ref(), "window.__sent").await?;
    println!("SELFTEST page received = {sent}");
    check(r.is_ok(), "type_comment failed")?;
    check(
        sent == json!([{"text": TEXT, "trusted": true, "inputTrusted": true}]),
        "page did not receive exactly the text with trusted input + trusted Enter",
    )?;

    // 4. keeper.js's two error paths.
    eval(w.as_ref(), "(window.__noClear=true,true)").await?;
    let r = phang_native::type_comment(w.as_ref(), "ค้าง").await;
    println!("SELFTEST box keeps text -> {}", show(&r));
    check(
        r == Err(phang_native::MSG_NOT_TAKEN.to_string()),
        "expected the not-taken error",
    )?;
    eval(
        w.as_ref(),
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

    // 5. the monitor panel.
    panel_checks(app, shell).await
}

/// A webview's bounds in logical px.
fn bounds(w: &Webview, scale: f64) -> Result<Area, String> {
    let r = w.bounds().map_err(|e| e.to_string())?;
    let p = r.position.to_logical::<f64>(scale);
    let s = r.size.to_logical::<f64>(scale);
    Ok(Area {
        x: p.x,
        y: p.y,
        width: s.width,
        height: s.height,
    })
}

fn near(a: &Area, b: &Area) -> bool {
    (a.x - b.x).abs() <= 1.0
        && (a.y - b.y).abs() <= 1.0
        && (a.width - b.width).abs() <= 1.0
        && (a.height - b.height).abs() <= 1.0
}

fn fmt(a: &Area) -> String {
    format!("x={} y={} w={} h={}", a.x, a.y, a.width, a.height)
}

/// Polls until every webview has its expected bounds (they are set through the event loop).
async fn wait_bounds(views: &[(&Webview, Area)], scale: f64) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let mut wrong = None;
        for (v, want) in views {
            let got = bounds(v, scale)?;
            if !near(&got, want) {
                wrong = Some(format!(
                    "{}: got {} want {}",
                    v.label(),
                    fmt(&got),
                    fmt(want)
                ));
                break;
            }
        }
        let Some(wrong) = wrong else {
            return Ok(());
        };
        if start.elapsed() > Duration::from_secs(5) {
            return Err(format!("wrong bounds: {wrong}"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Nothing in `areas` overlaps anything else.
fn disjoint(areas: &[Area]) -> bool {
    areas
        .iter()
        .enumerate()
        .all(|(i, a)| areas[i + 1..].iter().all(|b| !a.overlaps(b)))
}

type PanelViews = (u64, Webview, Vec<(Option<Webview>, Webview)>);

fn panel_views(shell: &Shell) -> Option<PanelViews> {
    lock(&shell.panel).as_ref().map(|p| {
        (
            p.id,
            p.bar.clone(),
            p.tiles
                .iter()
                .map(|t| (t.head.clone(), t.page.clone()))
                .collect(),
        )
    })
}

/// Checks the panel's webviews are where `monitor::layout` puts them, and loaded.
async fn check_panel(
    app: &AppHandle,
    shell: &Shell,
    mode: Mode,
    handles: &[&str],
    scale: f64,
) -> Result<PanelViews, String> {
    let window = app.get_window(MAIN_LABEL).ok_or("no main window")?;
    let ui = app.get_webview(MAIN_LABEL).ok_or("no main webview")?;
    let (w, h) = monitor::logical_size(&window).ok_or("no window size")?;
    let views = panel_views(shell).ok_or("panel not open")?;
    let (_, bar, tiles) = &views;
    check(tiles.len() == handles.len(), "wrong number of panel pages")?;
    let lay = monitor::placed(w, h, mode, tiles.len());
    let mut want: Vec<(&Webview, Area)> = vec![(&ui, lay.ui), (bar, lay.bar)];
    for ((head, page), r) in tiles.iter().zip(&lay.tiles) {
        if let (Some(head), Some(hr)) = (head, r.head) {
            want.push((head, hr));
        }
        want.push((page, r.page));
    }
    wait_bounds(&want, scale).await?;
    let got: Vec<Area> = want
        .iter()
        .map(|(v, _)| bounds(v, scale))
        .collect::<Result<_, _>>()?;
    let ui_b = got[0];
    let bar_b = got[1];
    println!(
        "SELFTEST panel {mode:?} in {w}x{h}: ui {} | bar {}",
        fmt(&ui_b),
        fmt(&bar_b)
    );
    for ((v, _), b) in want.iter().zip(&got).skip(2) {
        println!("SELFTEST panel {mode:?}   {} {}", v.label(), fmt(b));
    }
    check(
        ui_b.x == 0.0 && ui_b.width < w - 1.0 && (ui_b.bottom() - h).abs() <= 1.0,
        "the UI did not shrink to the left part",
    )?;
    check(
        got[1..].iter().all(|a| a.x >= ui_b.right() - 0.5),
        "a panel webview is not right of the UI",
    )?;
    check(
        (bar_b.y - monitor::top_inset()).abs() <= 1.0 && (bar_b.right() - w).abs() <= 1.0,
        "the header strip is not at the top of the panel",
    )?;
    check(
        got[1..]
            .iter()
            .all(|a| a.y >= bar_b.bottom() - 0.5 || a == &bar_b),
        "a page overlaps the header strip",
    )?;
    check(disjoint(&got), "panel webviews overlap")?;

    let text = wait_for(
        bar,
        "(document.readyState==='complete'&&document.body&&document.body.textContent.trim())||null",
        Duration::from_secs(10),
    )
    .await?;
    let text = text.as_str().unwrap_or("").replace('\n', " ");
    println!("SELFTEST panel {mode:?} header strip: {text}");
    check(
        text.contains("ปิดแผง"),
        "no close button in the header strip",
    )?;
    for ((head, page), want_h) in tiles.iter().zip(handles) {
        let got_h = wait_for(
            page,
            "document.readyState==='complete'&&document.getElementById('h')&&document.getElementById('h').textContent",
            Duration::from_secs(10),
        )
        .await?;
        check(
            got_h.as_str() == Some(want_h),
            "a panel page shows the wrong channel",
        )?;
        if let Some(head) = head {
            let t = wait_for(
                head,
                "(document.readyState==='complete'&&document.body&&document.body.textContent.trim())||null",
                Duration::from_secs(10),
            )
            .await?;
            check(
                t.as_str()
                    .is_some_and(|t| t.contains(&format!("@{want_h}")) && t.contains("รีเฟรช")),
                "a tile header is missing",
            )?;
        }
    }
    Ok(views)
}

async fn panel_checks(app: &AppHandle, shell: &Arc<Shell>) -> Result<(), String> {
    let window = app.get_window(MAIN_LABEL).ok_or("no main window")?;
    let ui = app.get_webview(MAIN_LABEL).ok_or("no main webview")?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let (w, h) = monitor::logical_size(&window).ok_or("no window size")?;
    wait_bounds(&[(&ui, monitor::placed_full(w, h))], scale).await?;
    println!(
        "SELFTEST panel closed: window {w}x{h}, ui {}",
        fmt(&bounds(&ui, scale)?)
    );
    // Through window.phang (fresh data: no channels, so nothing opens): the answers keep their shape.
    eval(
        &ui,
        "(window.__mon=null,Promise.all([window.phang.monitorLive('nobody'),window.phang.monitorWall()]).then(r=>window.__mon=r,e=>window.__mon=String(e)),true)",
    )
    .await?;
    let mon = wait_for(&ui, "window.__mon", Duration::from_secs(10)).await?;
    println!("SELFTEST panel via window.phang (no channels) -> {mon}");
    check(
        mon == json!([
            {"ok": false, "error": "ไม่พบช่องนี้ในรายการช่องของคุณ"},
            {"ok": false, "error": "ยังไม่มีช่องที่รู้ชื่อ @ บน TikTok ให้ดู"}
        ]),
        "monitorLive/monitorWall answers changed",
    )?;
    check(
        lock(&shell.panel).is_none(),
        "a panel opened without channels",
    )?;
    let ch = |name: &str, handle: &str| Channel {
        name: name.to_string(),
        handle: handle.to_string(),
    };
    // Ignored while the self-test runs (incognito, no proxy).
    let profile = Profile {
        key: "monitor".to_string(),
        proxy: None,
    };

    // One channel.
    let n = monitor::show(
        app,
        shell,
        Mode::Single,
        &[ch("ร้านทดสอบ", "shop.one")],
        &profile,
    )?;
    check(n == 1, "single panel should show one page")?;
    let (single_id, bar, tiles) =
        check_panel(app, shell, Mode::Single, &["shop.one"], scale).await?;
    let page = tiles[0].1.clone();
    // Asking for the same channel again keeps the page (no reload).
    monitor::show(
        app,
        shell,
        Mode::Single,
        &[ch("ร้านทดสอบ", "SHOP.one")],
        &profile,
    )?;
    let again = panel_views(shell).map(|v| v.0);
    println!("SELFTEST panel same channel again: panel {single_id} -> {again:?}");
    check(again == Some(single_id), "the same channel was reopened")?;

    // Its pages are as cut off from IPC as the monitor windows were.
    eval(
        &page,
        r#"(()=>{window.__acl={};const T=window.__TAURI_INTERNALS__;
          const t=(k,p)=>p.then(r=>window.__acl[k]='allowed '+JSON.stringify(r),e=>window.__acl[k]='rejected: '+String(e));
          if(!T){window.__acl={main:'no ipc',ingest:'no ipc'};return true;}
          t('main',T.invoke('phang_monitor_wall',{}));
          t('ingest',T.invoke('phang_ingest_frame',new Uint8Array([1,2,3]),{headers:{'Phang-Kind':'ws'}}));
          return true;})()"#,
    )
    .await?;
    let acl = wait_for(
        &page,
        "window.__acl.main&&window.__acl.ingest&&window.__acl",
        Duration::from_secs(10),
    )
    .await?;
    println!(
        "SELFTEST panel page: main command {} / ingest command {}",
        acl["main"], acl["ingest"]
    );
    let blocked = |k: &str| acl[k].as_str().is_some_and(|s| !s.starts_with("allowed"));
    check(
        blocked("main") && blocked("ingest"),
        "a panel page reached a command",
    )?;

    // The sound link in the header strip mutes the page.
    let before = eval(&page, "document.getElementById('v').muted").await?;
    eval(
        &bar,
        "(document.querySelector('a[href*=\"/sound\"]').click(),true)",
    )
    .await?;
    let after = wait_for(
        &page,
        "document.getElementById('v').muted===true",
        Duration::from_secs(5),
    )
    .await;
    let label = wait_for(
        &bar,
        "document.readyState==='complete'&&document.body.textContent.includes('ฟังเสียง')&&document.body.textContent.trim()",
        Duration::from_secs(5),
    )
    .await;
    println!(
        "SELFTEST panel sound link: video muted {before} -> {}, header now {}",
        after
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(|e| e.clone()),
        label
            .as_ref()
            .map(|v| v.to_string().replace("\\n", " "))
            .unwrap_or_else(|e| e.clone())
    );
    check(
        before == json!(false) && after.is_ok() && label.is_ok(),
        "the sound link did not mute the page",
    )?;

    // The panel follows the window.
    window
        .set_size(LogicalSize::new(1000.0, 700.0))
        .map_err(|e| e.to_string())?;
    check_panel(app, shell, Mode::Single, &["shop.one"], scale).await?;

    // The wall replaces the single channel (narrow panel: one column).
    let wall = [
        ch("ร้านทดสอบ", "shop.one"),
        ch("", "shop_two"),
        ch("ร้านสาม", "shop.three"),
    ];
    let n = monitor::show(app, shell, Mode::Wall, &wall, &profile)?;
    check(n == 3, "wall should show three pages")?;
    let handles = ["shop.one", "shop_two", "shop.three"];
    let (wall_id, bar, _) = check_panel(app, shell, Mode::Wall, &handles, scale).await?;
    let start = Instant::now();
    while app
        .get_webview(&format!("panel-{single_id}-page-0"))
        .is_some()
    {
        check(
            start.elapsed() < Duration::from_secs(5),
            "the single channel's page was not closed",
        )?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("SELFTEST panel replaced: single channel's webviews closed");
    // Wider window: two columns.
    window
        .set_size(LogicalSize::new(1360.0, 860.0))
        .map_err(|e| e.to_string())?;
    let (_, _, tiles) = check_panel(app, shell, Mode::Wall, &handles, scale).await?;
    let x0 = bounds(&tiles[0].1, scale)?.x;
    let x1 = bounds(&tiles[1].1, scale)?.x;
    check(x1 > x0, "a wide panel should use two columns")?;

    // "✕ ปิดแผง".
    eval(
        &bar,
        "(document.querySelector('a[href*=\"/close\"]').click(),true)",
    )
    .await?;
    let start = Instant::now();
    while lock(&shell.panel).is_some() || app.get_webview(&format!("panel-{wall_id}-bar")).is_some()
    {
        check(
            start.elapsed() < Duration::from_secs(5),
            "the close button did not close the panel",
        )?;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (w, h) = monitor::logical_size(&window).ok_or("no window size")?;
    wait_bounds(&[(&ui, monitor::placed_full(w, h))], scale).await?;
    let left: Vec<String> = app
        .webviews()
        .keys()
        .filter(|l| l.starts_with("panel-"))
        .cloned()
        .collect();
    println!(
        "SELFTEST panel closed again: ui {}, panel webviews left = {left:?}",
        fmt(&bounds(&ui, scale)?)
    );
    check(left.is_empty(), "panel webviews left after closing")?;
    // The UI still works after all that.
    let keys = eval(&ui, "Object.keys(window.phang).length").await?;
    check(
        keys == json!(scripts::SHIM_FUNCTIONS.len()),
        "window.phang gone",
    )?;
    Ok(())
}

/// A live page's player is a `<video>` fed through Media Source Extensions. In a covered ghost
/// window its frames must still be readable (drawn to a canvas) for the snapshot's video still.
/// Needs `mse.mp4` next to the page (run.sh makes it with ffmpeg); skipped without it.
async fn mse_check(w: &tauri::WebviewWindow) -> Result<(), String> {
    let has = eval(
        w.as_ref(),
        "(window.__mse=null,fetch('mse.mp4').then(r=>r.ok?r.arrayBuffer():null).then(b=>{if(!b){window.__mse='none';return;}const ms=new MediaSource();const v=document.createElement('video');v.id='mv';v.muted=true;v.playsInline=true;v.style.cssText='position:absolute;left:20px;top:140px;width:240px;height:135px';v.src=URL.createObjectURL(ms);document.body.appendChild(v);ms.addEventListener('sourceopen',()=>{const sb=ms.addSourceBuffer('video/mp4; codecs=\"avc1.42C01E\"');sb.addEventListener('updateend',()=>{try{ms.endOfStream();}catch(e){}v.play().catch(e=>window.__mse='play: '+e);window.__mse='ok';});sb.appendBuffer(b);});}).catch(e=>window.__mse='err: '+e),true)",
    )
    .await;
    let state = wait_for(w.as_ref(), "window.__mse", Duration::from_secs(10)).await;
    if state.as_ref().ok() == Some(&json!("none")) {
        println!("SELFTEST mse: skipped (no mse.mp4)");
        return Ok(());
    }
    has?;
    let playing = wait_for(
        w.as_ref(),
        "(()=>{const v=document.getElementById('mv');return v&&v.readyState>=2&&v.currentTime>0.5&&!v.paused;})()",
        Duration::from_secs(10),
    )
    .await;
    let diag = eval(w.as_ref(), crate::capture::VIDEO_DIAG_JS).await?;
    println!(
        "SELFTEST mse: state {state:?} playing {} videos {}",
        playing.is_ok(),
        diag["videos"]
    );
    let lum = diag["videos"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["w"] == json!(240)))
        .and_then(|v| v["lum"].as_u64())
        .unwrap_or(0);
    check(
        playing.is_ok() && lum >= 4,
        "an MSE video in a covered ghost window gives black frames",
    )?;
    // What the faces are looked for in: the video's own picture.
    let grab = wait_for(w.as_ref(), scripts::FACE_FRAME_JS, Duration::from_secs(5)).await?;
    let jpeg = grab["jpeg"].as_str().unwrap_or("");
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, jpeg)
        .map_err(|e| e.to_string())?;
    let pic = phang_faces::Picture::from_jpeg(&bytes)?;
    println!(
        "SELFTEST face frame: {}x{}, {} bytes",
        pic.w,
        pic.h,
        bytes.len()
    );
    check(!pic.is_black(), "the face frame is black")
}
