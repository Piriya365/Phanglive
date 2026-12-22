//! Tauri commands. `phang_*` (except ingest) back `window.phang` in the main UI webview
//! (preload.js); each checks it is called from that webview (label `main`; the monitor panel's
//! webviews in the same window have other labels), on top of the ACL (capability `main-ui`, added
//! for that webview and the engine's own origin only). `phang_ingest_frame` is the one command
//! TikTok pages in hub windows may call.

use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use tauri::ipc::Request;
use tauri::{AppHandle, Manager, State, Webview};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::oneshot;

use crate::app::{MAIN_LABEL, Shell, lock};
use crate::{avatars, capture, cloud, comments, hosts, hub, ids, ingest, login, monitor, update};

type Shared<'a> = State<'a, Arc<Shell>>;

const NOT_YET: &str = "ยังไม่รองรับในรุ่นนี้";

fn main_only(webview: &Webview) -> Result<(), String> {
    if webview.label() == MAIN_LABEL {
        Ok(())
    } else {
        Err("forbidden".into())
    }
}

#[tauri::command]
pub async fn phang_ingest_frame(
    webview: Webview,
    request: Request<'_>,
    shell: Shared<'_>,
) -> Result<(), String> {
    let label = webview.label().to_string();
    let n = INGEST_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some((sid, handle)) = hub::hub_for_label(&shell, &label) else {
        if n < 5 {
            eprintln!("ingest: forbidden for {label}");
        }
        return Err("forbidden".into());
    };
    // Another channel's live (TikTok moved the page): its chat is not this channel's.
    if !webview
        .url()
        .is_ok_and(|u| ids::is_channel_live_page(&u, &handle))
    {
        return Ok(());
    }
    let kind = ingest::frame_kind(
        request
            .headers()
            .get(ingest::KIND_HEADER)
            .and_then(|v| v.to_str().ok()),
    )
    .ok_or("bad kind")?;
    let bytes = ingest::frame_bytes(request.body()).ok_or("bad frame")?;
    if !lock(&shell.gate).admit(&label, bytes.len(), Instant::now()) {
        return Err("dropped".into());
    }
    let sid2 = sid.clone();
    let frame =
        tauri::async_runtime::spawn_blocking(move || ingest::chat_frame(&sid2, &bytes, kind))
            .await
            .map_err(|e| e.to_string())?;
    if let Some(f) = &frame {
        let mut onair = lock(&shell.onair);
        // Another room than the one the page's data named: not this channel's chat.
        if !onair.accept(&sid, &f.rooms) {
            onair.other_live(&sid);
            return Ok(());
        }
        onair.frame(&sid, &f.rooms, f.ended, Instant::now(), chrono::Utc::now());
    }
    let body = frame.map(|f| f.body);
    let chats = body
        .as_ref()
        .and_then(|b| b.get("messages"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if n < 5 || n.is_multiple_of(100) {
        eprintln!("ingest: call #{n} {kind:?} from {label}, chats={chats}");
    }
    if let Some(body) = body {
        let _ = shell.api.post("/api/keeper/chat", &body).await;
    }
    Ok(())
}

/// Frames received so far (diagnostic log lines only).
static INGEST_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[tauri::command]
pub async fn phang_pick_videos(app: AppHandle, webview: Webview) -> Result<Value, String> {
    main_only(&webview)?;
    let (tx, rx) = oneshot::channel();
    let mut d = app
        .dialog()
        .file()
        .set_title("เลือกวิดีโอ")
        .add_filter("วิดีโอ", &["mp4"]);
    if let Some(w) = app.get_window(MAIN_LABEL) {
        d = d.set_parent(&w);
    }
    d.pick_files(move |r| {
        let _ = tx.send(r);
    });
    let paths: Vec<String> = rx
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    Ok(json!(paths))
}

#[tauri::command]
pub async fn phang_pick_image(app: AppHandle, webview: Webview) -> Result<Value, String> {
    main_only(&webview)?;
    let (tx, rx) = oneshot::channel();
    let mut d = app
        .dialog()
        .file()
        .set_title("เลือกรูปภาพซ้อน")
        .add_filter("รูปภาพ", &["png", "jpg", "jpeg", "webp"]);
    if let Some(w) = app.get_window(MAIN_LABEL) {
        d = d.set_parent(&w);
    }
    d.pick_file(move |r| {
        let _ = tx.send(r);
    });
    let path = rx
        .await
        .ok()
        .flatten()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(json!(path))
}

#[tauri::command]
pub async fn phang_login_tiktok(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    account_id: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let shell = Arc::clone(&shell);
    Ok(login::login(&app, &shell, &account_id.unwrap_or(Value::Null)).await)
}

#[tauri::command]
pub async fn phang_logout_tiktok(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    account_id: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let shell = Arc::clone(&shell);
    Ok(login::logout(&app, &shell, &account_id.unwrap_or(Value::Null)).await)
}

#[tauri::command]
pub async fn phang_fetch_stream_key(
    webview: Webview,
    account_id: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let _ = account_id;
    Ok(json!({"ok": false, "error": NOT_YET}))
}

#[tauri::command]
pub async fn phang_import_products(
    webview: Webview,
    account_id: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let _ = account_id;
    Ok(json!({"ok": false, "error": NOT_YET}))
}

#[tauri::command]
pub async fn phang_show_reply_hub(
    webview: Webview,
    shell: Shared<'_>,
    session_id: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    Ok(
        match session_id
            .as_ref()
            .and_then(Value::as_str)
            .filter(|s| ids::is_session_id(s))
        {
            Some(sid) => hub::show_hub(&shell, sid),
            None => json!({"ok": false, "error": "ไลฟ์ไม่ถูกต้อง"}),
        },
    )
}

#[tauri::command]
pub async fn phang_monitor_live(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    handle: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let shell = Arc::clone(&shell);
    // main.js: `handle == null` opens the wall; anything else is looked up as a string.
    let handle = match handle {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(v) => Some(v.to_string()),
    };
    Ok(monitor::open_monitor(&app, &shell, handle).await)
}

#[tauri::command]
pub async fn phang_monitor_wall(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let shell = Arc::clone(&shell);
    Ok(monitor::open_monitor(&app, &shell, None).await)
}

#[tauri::command]
pub async fn phang_open_data_folder(
    webview: Webview,
    shell: Shared<'_>,
    logs: Option<bool>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let mut folder = shell.data_dir.clone();
    if logs == Some(true) {
        folder.push(phang_log::DIR);
    }
    // Electron returned shell.openPath's answer: "" or an error text.
    Ok(
        match tauri_plugin_opener::open_path(&folder, None::<&str>) {
            Ok(()) => json!(""),
            Err(e) => json!(e.to_string()),
        },
    )
}

#[tauri::command]
pub async fn phang_open_external(webview: Webview, url: Option<Value>) -> Result<Value, String> {
    main_only(&webview)?;
    if let Some(u) = url
        .as_ref()
        .and_then(Value::as_str)
        .and_then(ids::external_url)
    {
        let _ = tauri_plugin_opener::open_url(u.as_str(), None::<&str>);
    }
    Ok(Value::Null)
}

/// Opens the live snapshots folder: one channel's (`@handle`) when it has any, else all of them.
#[tauri::command]
pub async fn phang_open_captures(
    webview: Webview,
    shell: Shared<'_>,
    handle: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let handle = handle_of(handle.as_ref());
    let root = lock(&shell.capture)
        .of(handle.unwrap_or(""))
        .root(&shell.data_dir);
    let dir = handle
        .map(|h| capture::channel_dir(&root, h, ""))
        .filter(|d| d.is_dir())
        .unwrap_or(root);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Ok(json!(e.to_string()));
    }
    Ok(match tauri_plugin_opener::open_path(&dir, None::<&str>) {
        Ok(()) => json!(""),
        Err(e) => json!(e.to_string()),
    })
}

/// A valid @name (without the @) sent by the page.
fn handle_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|h| ids::is_handle(h))
}

/// Live snapshot settings: `patch` (any of `enabled`, `everySeconds`, `keepDays`, `keepLocal`, or
/// `customFolder: null` to go back to the app's folder) is applied to the channels in `for` and
/// saved, see [`capture::AllSettings::patched`]. The answer is the first one's settings now in
/// force (the shared ones without `for`), plus the folder its snapshots go to.
#[tauri::command]
pub async fn phang_capture_settings(
    webview: Webview,
    shell: Shared<'_>,
    patch: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let patch = patch.unwrap_or(Value::Null);
    let next = lock(&shell.capture).clone().patched(&patch);
    let first = handle_of(patch.pointer("/for/0")).unwrap_or("");
    apply_capture_settings(&shell, next, first).await
}

/// Lets the seller pick the folder a channel's snapshots go to (a native folder dialog). The answer is like
/// [`phang_capture_settings`]'s, plus `cancelled: true` when they closed the dialog, or an
/// `error` when the folder can't be written to (nothing is changed then).
#[tauri::command]
pub async fn phang_pick_capture_folder(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    handle: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let Some(handle) = handle_of(handle.as_ref()) else {
        return Err("ใส่ชื่อ @ ของช่องก่อน".into());
    };
    let cur = lock(&shell.capture).of(handle).clone();
    let (tx, rx) = oneshot::channel();
    let mut d = app
        .dialog()
        .file()
        .set_title("เลือกโฟลเดอร์เก็บภาพบันทึก")
        .set_directory(cur.root(&shell.data_dir));
    if let Some(w) = app.get_window(MAIN_LABEL) {
        d = d.set_parent(&w);
    }
    d.pick_folder(move |r| {
        let _ = tx.send(r);
    });
    let Some(dir) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        let mut v = capture_settings_json(&shell, &cur)?;
        v["cancelled"] = json!(true);
        return Ok(v);
    };
    let probe = dir.clone();
    let writable = tauri::async_runtime::spawn_blocking(move || writable(&probe))
        .await
        .map_err(|e| e.to_string())?;
    if let Err((denied, e)) = writable {
        let mut v = capture_settings_json(&shell, &cur)?;
        // Refused by the system (macOS privacy): take the seller to the switch.
        v["error"] = json!(if denied && capture::open_privacy_settings() {
            "macOS ยังไม่อนุญาตให้ผังไลฟ์ใช้โฟลเดอร์นี้ เปิดหน้าตั้งค่าให้แล้ว: เปิดสวิตช์ของ ผังไลฟ์ แล้วเลือกโฟลเดอร์อีกครั้ง"
                .to_string()
        } else {
            format!("โฟลเดอร์นี้บันทึกไฟล์ไม่ได้: {e}")
        });
        v["permission"] = json!(denied);
        return Ok(v);
    }
    // The app's own folder picked again = back to the default.
    let default = cur.clone().patched(&json!({"customFolder": null}));
    let custom = (dir != default.root(&shell.data_dir)).then_some(dir);
    let mut next = lock(&shell.capture).clone();
    let s = capture::Settings {
        custom_folder: custom,
        ..next.of(handle).clone()
    };
    next.own.insert(handle.to_lowercase(), s);
    apply_capture_settings(&shell, next, handle).await
}

/// Whether a file can be created in `dir` (a test file, removed again). On macOS this is also
/// what asks the seller for Desktop / Documents / Downloads / external drive access. The error
/// says whether the system refused it.
fn writable(dir: &std::path::Path) -> Result<(), (bool, String)> {
    if !dir.is_absolute() || !dir.is_dir() {
        return Err((false, "ไม่พบโฟลเดอร์".into()));
    }
    let probe = dir.join(format!(".phanglive-write-test-{}", std::process::id()));
    std::fs::write(&probe, b"").map_err(|e| {
        (
            e.kind() == std::io::ErrorKind::PermissionDenied,
            e.to_string(),
        )
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// How each live's snapshots are going, and how they are set:
/// `{lives: [LiveStatus], canOpenSettings, cloud, settings: {shared, own: {<@name>: …}}}`.
#[tauri::command]
pub async fn phang_capture_status(webview: Webview, shell: Shared<'_>) -> Result<Value, String> {
    main_only(&webview)?;
    let mut lives: Vec<capture::LiveStatus> =
        lock(&shell.capture_status).values().cloned().collect();
    lives.sort_by(|a, b| a.handle.cmp(&b.handle));
    {
        let onair = lock(&shell.onair);
        for l in &mut lives {
            let now = Instant::now();
            l.no_chat = onair.no_chat(&l.session_id, now);
            l.on_air = onair.on_air(&l.session_id, now);
            l.started_at = onair.live(&l.session_id).started_at.filter(|_| l.on_air);
        }
    }
    let all = lock(&shell.capture).clone();
    let mut own = serde_json::Map::new();
    for (h, s) in &all.own {
        own.insert(h.clone(), capture_settings_json(&shell, s)?);
    }
    Ok(json!({
        "settings": {"shared": capture_settings_json(&shell, &all.shared)?, "own": own},
        "lives": lives,
        "canOpenSettings": capture::privacy_settings_url().is_some(),
        "cloud": lock(&shell.cloud).clone(),
    }))
}

/// What there is of a channel now, so that what was deleted is not counted: `{snapshots}` in its
/// folder here, or with `server` `{snapshots, comments}` there. Null when it can't be told.
#[tauri::command]
pub async fn phang_stored(
    webview: Webview,
    shell: Shared<'_>,
    handle: String,
    server: bool,
) -> Result<Value, String> {
    main_only(&webview)?;
    if !ids::is_handle(&handle) {
        return Ok(Value::Null);
    }
    if !server {
        let root = lock(&shell.capture).of(&handle).root(&shell.data_dir);
        let dir = capture::channel_dir(&root, &handle, "");
        let n = tauri::async_runtime::spawn_blocking(move || capture::count(&dir)).await;
        return Ok(n.map_or(Value::Null, |n| json!({"snapshots": n})));
    }
    let Some(url) = cloud::endpoint() else {
        return Ok(Value::Null);
    };
    let device = cloud::Device::load_or_create(&shell.data_dir.join(cloud::DIR))
        .map_err(|e| e.to_string())?;
    Ok(
        match cloud::Client::new(url, device).stored(&handle).await {
            Ok(v) => v,
            // It has had nothing from this computer yet.
            Err(cloud::SendError::Unknown) => json!({"snapshots": 0, "comments": 0}),
            Err(_) => Value::Null,
        },
    )
}

/// The last snapshot of a live: `{jpeg (base64), area, at}`, or null before the first one.
#[tauri::command]
pub async fn phang_last_snapshot(
    webview: Webview,
    shell: Shared<'_>,
    session_id: String,
) -> Result<Value, String> {
    use base64::Engine as _;
    main_only(&webview)?;
    let shot = lock(&shell.last_shots)
        .values()
        .find(|s| s.session_id == session_id)
        .cloned();
    Ok(shot.map_or(Value::Null, |s| {
        json!({
            "jpeg": base64::engine::general_purpose::STANDARD.encode(s.jpeg.as_slice()),
            "area": s.area,
            "at": s.at,
        })
    }))
}

/// The channels' TikTok pictures; `handle` ("" = none) is looked up again first.
#[tauri::command]
pub async fn phang_avatars(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    handle: String,
) -> Result<Value, String> {
    main_only(&webview)?;
    avatars::run(&app, &shell, &handle).await
}

/// Opens the system page where the seller lets the app use a folder (macOS); whether it could.
#[tauri::command]
pub async fn phang_open_privacy_settings(webview: Webview) -> Result<Value, String> {
    main_only(&webview)?;
    Ok(json!(capture::open_privacy_settings()))
}

/// Puts `next` in force and saves it (pruning with the new rules) when it differs; answers with
/// the settings of `handle`.
async fn apply_capture_settings(
    shell: &Shell,
    next: capture::AllSettings,
    handle: &str,
) -> Result<Value, String> {
    let changed = {
        let mut cur = lock(&shell.capture);
        let changed = next != *cur;
        *cur = next.clone();
        changed
    };
    if changed {
        if let Err(e) = next.save(&shell.data_dir) {
            return Err(format!("บันทึกการตั้งค่าไม่ได้: {e}"));
        }
        crate::capture::prune_now(shell).await;
    }
    capture_settings_json(shell, next.of(handle))
}

fn capture_settings_json(shell: &Shell, s: &capture::Settings) -> Result<Value, String> {
    let mut v = serde_json::to_value(s).map_err(|e| e.to_string())?;
    v["folder"] = json!(s.root(&shell.data_dir).to_string_lossy());
    Ok(v)
}

/// Saves every comment of a live as a CSV file where the seller picks: `{ok, path, count}`,
/// `{ok:false, cancelled:true}` or `{ok:false, error}`.
#[tauri::command]
pub async fn phang_save_comments(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
    session_id: Option<Value>,
    handle: Option<Value>,
) -> Result<Value, String> {
    main_only(&webview)?;
    let Some(sid) = session_id
        .as_ref()
        .and_then(Value::as_str)
        .filter(|s| ids::is_session_id(s))
    else {
        return Ok(json!({"ok": false, "error": "ไลฟ์ไม่ถูกต้อง"}));
    };
    let resp = match shell.api.get(&format!("/api/live/{sid}/comments")).await {
        Ok(v) => v,
        Err(e) => return Ok(json!({"ok": false, "error": e})),
    };
    let n = comments::count(&resp);
    if n == 0 {
        return Ok(json!({"ok": false, "error": "ยังไม่มีคอมเมนต์ในไลฟ์นี้"}));
    }
    let handle = resp
        .get("handle")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
        .or_else(|| handle.as_ref().and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let local = chrono::Local;
    let name = comments::file_name(&resp, &handle, &local, chrono::Local::now());
    let text = comments::csv(&resp, &local);
    let (tx, rx) = oneshot::channel();
    let mut d = app
        .dialog()
        .file()
        .set_title("บันทึกคอมเมนต์")
        .set_file_name(&name)
        .add_filter("CSV (Excel / Google Sheets)", &["csv"]);
    if let Some(w) = app.get_window(MAIN_LABEL) {
        d = d.set_parent(&w);
    }
    d.save_file(move |r| {
        let _ = tx.send(r);
    });
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(json!({"ok": false, "cancelled": true}));
    };
    let p2 = path.clone();
    let wrote = tauri::async_runtime::spawn_blocking(move || std::fs::write(&p2, text))
        .await
        .map_err(|e| e.to_string())?;
    Ok(match wrote {
        Ok(()) => json!({"ok": true, "path": path.to_string_lossy(), "count": n}),
        Err(e) => json!({"ok": false, "error": format!("บันทึกไฟล์ไม่ได้: {e}")}),
    })
}

/// Who is on camera: everything its card on the "ผู้ช่วยไลฟ์" page does (see `hosts.rs`).
#[tauri::command]
pub async fn phang_hosts(
    webview: Webview,
    shell: Shared<'_>,
    request: Value,
) -> Result<Value, String> {
    main_only(&webview)?;
    let op: hosts::Op = serde_json::from_value(request).map_err(|e| e.to_string())?;
    hosts::run(Arc::clone(&shell), op).await
}

/// What sold when in a followed live, and following a channel (see `sales/`).
#[tauri::command]
pub async fn phang_sales(
    webview: Webview,
    shell: Shared<'_>,
    request: Value,
) -> Result<Value, String> {
    main_only(&webview)?;
    let op: crate::sales::Op = serde_json::from_value(request).map_err(|e| e.to_string())?;
    // Reads files (lives, faces' times): off the async workers.
    let shell = Arc::clone(&shell);
    tauri::async_runtime::spawn_blocking(move || crate::sales::run_op(&shell, op))
        .await
        .map_err(|e| e.to_string())?
}

/// Auto-update: what the sidebar shows (see `update.rs`).
#[tauri::command]
pub async fn phang_update_state(webview: Webview, shell: Shared<'_>) -> Result<Value, String> {
    main_only(&webview)?;
    serde_json::to_value(update::state(&shell)).map_err(|e| e.to_string())
}

/// Auto-update: check the feed now.
#[tauri::command]
pub async fn phang_update_check(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
) -> Result<Value, String> {
    main_only(&webview)?;
    serde_json::to_value(update::check(&app, &shell).await).map_err(|e| e.to_string())
}

/// Auto-update: install the version on offer (refused while lives are on): `{ok:true}` once
/// the download has started, else `{ok:false, error}`.
#[tauri::command]
pub async fn phang_update_install(
    app: AppHandle,
    webview: Webview,
    shell: Shared<'_>,
) -> Result<Value, String> {
    main_only(&webview)?;
    Ok(match update::install(&app, &shell).await {
        Ok(()) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e}),
    })
}
