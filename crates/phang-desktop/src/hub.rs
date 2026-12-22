//! The shared reply account (port of the hub half of `electron/keeper.js`).
//!
//! Every 3 s: `GET /api/keeper/state` → its `hub` items (one per live the shared account answers
//! in) → keep one hidden window per live on the shared account's profile, showing that channel's
//! TikTok live page. The page script forwards chat frames (see `ingest`), and the window types the
//! engine's queued replies: `GET /api/keeper/outbox?via=hub` → [`phang_native::type_comment`] →
//! `POST /api/keeper/result`. The engine spaces comments across all lives (its pacer).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::app::{Shell, lock};
use crate::{ids, scripts};

/// keeper.js `POLL_MS`.
pub const POLL: Duration = Duration::from_millis(3000);

/// One `hub` item of `GET /api/keeper/state`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HubItem {
    pub session_id: String,
    pub account_id: String,
    pub hub_account_id: String,
    pub handle: String,
    pub hub_handle: String,
    pub proxy_url: String,
}

/// `(st && st.hub) || []`; items that don't parse are skipped.
pub fn hub_items(state: &Value) -> Vec<HubItem> {
    state
        .get("hub")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// What an open hub window was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Current {
    pub session_id: String,
    pub hub_account_id: String,
    pub handle: String,
    /// The window still exists.
    pub alive: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Session ids whose window must go.
    pub close: Vec<String>,
    /// Items that need a (new) window.
    pub open: Vec<HubItem>,
}

/// keeper.js `tick` + `ensureHub`: close windows of lives no longer listed; a listed live keeps
/// its window only if it is alive and still for the same shared account and channel, otherwise
/// it is closed and opened again. Items whose session id can't be a window label are ignored.
pub fn plan(current: &[Current], wanted: &[HubItem]) -> Plan {
    let mut p = Plan::default();
    let wanted: Vec<&HubItem> = wanted
        .iter()
        .filter(|it| ids::is_session_id(&it.session_id))
        .collect();
    for c in current {
        let keep = wanted.iter().any(|it| {
            it.session_id == c.session_id
                && it.hub_account_id == c.hub_account_id
                && it.handle == c.handle
                && c.alive
        });
        if !keep {
            p.close.push(c.session_id.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    for it in wanted {
        if !seen.insert(it.session_id.clone()) {
            continue;
        }
        let kept = current.iter().any(|c| {
            c.session_id == it.session_id
                && c.hub_account_id == it.hub_account_id
                && c.handle == it.handle
                && c.alive
        });
        if !kept {
            p.open.push(it.clone());
        }
    }
    p
}

/// `/api/keeper/outbox?via=hub&sessionId=…` (keeper.js drainHub).
pub fn outbox_path(session_id: &str) -> String {
    format!(
        "/api/keeper/outbox?via=hub&sessionId={}",
        ids::encode_uri_component(session_id)
    )
}

/// keeper.js drainHub's result body.
pub fn result_body(session_id: &str, id: &Value, outcome: &Result<(), String>) -> Value {
    json!({
        "sessionId": session_id,
        "id": id,
        "kind": "reply",
        "ok": outcome.is_ok(),
        "error": outcome.as_ref().err().cloned().unwrap_or_default(),
    })
}

/// An open hub window.
#[derive(Clone)]
pub struct HubEntry {
    pub label: String,
    pub session_id: String,
    pub hub_account_id: String,
    pub handle: String,
    pub window: WebviewWindow,
    pub busy: Arc<AtomicBool>,
    /// The seller asked to see it (showHub); otherwise it is stowed.
    pub shown: Arc<AtomicBool>,
    /// When the page was last (re)loaded on the channel's live.
    pub navigated_at: Arc<Mutex<Instant>>,
}

/// Wait this long between sending a page that wandered off back to its channel.
pub const RETURN_EVERY: Duration = Duration::from_secs(60);
/// A channel added by @handle that is not live: load its page again this often, so a live that
/// starts later is found (the ended page doesn't turn into the new live by itself).
pub const RELOAD_IDLE_EVERY: Duration = Duration::from_secs(300);
/// How often the page's own data is read (see `onair.rs`).
pub const PAGE_EVERY: Duration = Duration::from_secs(15);

/// Loads the channel's live page again, at most every `gap`, never while the seller has it
/// open (they may be logging in or solving a check). The previous load's page data is dropped.
fn reload(shell: &Shell, e: &HubEntry, gap: Duration, why: &str) {
    if e.shown.load(Ordering::SeqCst) {
        return;
    }
    {
        let mut last = lock(&e.navigated_at);
        if last.elapsed() < gap {
            return;
        }
        *last = Instant::now();
    }
    let at = e.window.url().map(|u| u.to_string()).unwrap_or_default();
    phang_log::log!("hub {}: {why} ({at}), loading @{} again", e.label, e.handle);
    lock(&shell.onair).page(&e.session_id, &e.handle, None, chrono::Utc::now());
    if let Some(url) = ids::live_url(&e.handle) {
        let _ = e.window.navigate(url);
    }
}

/// [`reload`] for the hub window `label`, if it is still open.
pub fn reload_label(shell: &Shell, label: &str, gap: Duration, why: &str) {
    let e = lock(&shell.hubs)
        .values()
        .find(|e| e.label == label)
        .cloned();
    if let Some(e) = e {
        reload(shell, &e, gap, why);
    }
}

/// Every [`PAGE_EVERY`] while the window is open, for a channel added by @handle: reads the
/// page's data, and loads the page again when the channel is not live.
async fn watch_page(shell: Arc<Shell>, e: HubEntry) {
    if !crate::onair::watches_channel(&e.session_id) {
        return;
    }
    let mut said = None;
    loop {
        tokio::time::sleep(PAGE_EVERY).await;
        if shell.quitting.load(Ordering::SeqCst)
            || !lock(&shell.hubs).values().any(|x| x.label == e.label)
        {
            return;
        }
        if !on_channel(&e.window, &e.handle) {
            lock(&shell.onair).other_live(&e.session_id);
            continue; // the hub loop brings it back
        }
        let page = match phang_native::eval_json(e.window.as_ref(), scripts::PAGE_ROOM_JS).await {
            Ok(v) => serde_json::from_value::<Option<crate::onair::PageRoom>>(v)
                .ok()
                .flatten(),
            Err(err) if err == "webview closed" => return,
            Err(_) => None,
        };
        let video = phang_native::eval_json(e.window.as_ref(), scripts::PAGE_VIDEO_JS)
            .await
            .ok()
            .and_then(|v| serde_json::from_value::<Option<crate::onair::PageVideo>>(v).ok())
            .flatten();
        // The page may have moved while it was asked.
        if !on_channel(&e.window, &e.handle) {
            lock(&shell.onair).other_live(&e.session_id);
            continue;
        }
        let (on_air, no_chat) = {
            let mut onair = lock(&shell.onair);
            let now = Instant::now();
            onair.page(&e.session_id, &e.handle, page.as_ref(), chrono::Utc::now());
            onair.video(&e.session_id, video.as_ref(), now);
            (
                onair.on_air(&e.session_id, now),
                onair.no_chat(&e.session_id, now),
            )
        };
        let state = (
            on_air,
            no_chat,
            page.is_some(),
            page.as_ref().and_then(|p| p.status),
        );
        if said != Some(state) {
            said = Some(state);
            phang_log::log!(
                "hub {}: on air {on_air}, no chat {no_chat}, page data {}, status {:?}",
                e.label,
                state.2,
                state.3
            );
        }
        if !on_air {
            reload(&shell, &e, RELOAD_IDLE_EVERY, "not live");
        }
    }
}

/// The hub page still shows this channel's live. When not (TikTok took it to another channel's
/// live, or elsewhere), nothing on it is read, captured or answered.
pub fn on_channel(window: &WebviewWindow, handle: &str) -> bool {
    window
        .url()
        .is_ok_and(|u| ids::is_channel_live_page(&u, handle))
}

/// Sends a page that wandered off back to its channel's live, at most every [`RETURN_EVERY`].
fn bring_back(shell: &Shell, e: &HubEntry) {
    reload(shell, e, RETURN_EVERY, "page left the channel");
}

/// The loop keeper.js runs with `setInterval(tick, POLL_MS)`.
pub async fn run_loop(app: AppHandle, shell: Arc<Shell>) {
    let mut every = tokio::time::interval_at(tokio::time::Instant::now() + POLL, POLL);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        tick(&app, &shell).await;
    }
}

async fn tick(app: &AppHandle, shell: &Arc<Shell>) {
    // `via=hub`: this build runs no window of the seller's own account (see the crate README), so
    // the engine must not take this call as a sign of one, like it does for keeper.js.
    let Ok(st) = shell.api.get("/api/keeper/state?via=hub").await else {
        return;
    };
    let items = hub_items(&st);
    let current: Vec<Current> = lock(&shell.hubs)
        .values()
        .map(|e| Current {
            session_id: e.session_id.clone(),
            hub_account_id: e.hub_account_id.clone(),
            handle: e.handle.clone(),
            alive: app.get_webview_window(&e.label).is_some(),
        })
        .collect();
    let p = plan(&current, &items);
    for sid in &p.close {
        close_hub(shell, sid);
    }
    for it in p.open {
        if let Err(e) = ensure_hub(app, shell, &it) {
            phang_log::log!("hub {}: {e}", it.session_id);
        }
    }
    let entries: Vec<HubEntry> = lock(&shell.hubs).values().cloned().collect();
    for e in entries {
        if !on_channel(&e.window, &e.handle) {
            bring_back(shell, &e);
        }
        // Runs on its own; the engine spaces comments across every live.
        let shell = Arc::clone(shell);
        tauri::async_runtime::spawn(async move { drain_hub(&shell, &e).await });
    }
}

/// Opens the hidden window for one live (keeper.js ensureHub).
fn ensure_hub(app: &AppHandle, shell: &Arc<Shell>, it: &HubItem) -> Result<(), String> {
    let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let label = ids::hub_label(&it.session_id, n).ok_or("bad session id")?;
    let url = ids::live_url(&it.handle).ok_or("bad handle")?;
    let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title(format!("บัญชีตอบกลาง — @{}", it.handle))
        .inner_size(1100.0, 820.0)
        // Never a plain hidden window: its page is `document.hidden` and its timers are
        // throttled even with background throttling off (self-test probe: 8 of 30 ticks hidden,
        // 29 of 30 as a ghost), and TikTok then doesn't send the comment until it's shown.
        // macOS: built hidden, then `stow` makes it a ghost (ordered in, transparent, click-
        // through) without activating it. Windows: shown off-screen, never activated.
        .visible(!cfg!(target_os = "macos"))
        .focused(false)
        .skip_taskbar(true)
        .profile_identifier(ids::profile_id(&it.hub_account_id))
        .background_throttling(BackgroundThrottlingPolicy::Disabled)
        .initialization_script(scripts::MUTE_JS)
        .initialization_script(scripts::HUB_WEBCAST_JS)
        .on_new_window(|_, _| NewWindowResponse::Deny);
    if let Some(p) = ids::webview_proxy(&it.proxy_url) {
        b = b.proxy_url(p);
    }
    if !cfg!(target_os = "macos") {
        b = b.position(PARK_X, PARK_Y);
    }
    let window = b.build().map_err(|e| e.to_string())?;
    {
        let w = window.clone();
        tauri::async_runtime::spawn(async move { stow(&w).await });
    }
    // Diagnostics while chat reading is being debugged: what the TikTok page connected to.
    {
        let w = window.clone();
        let label = label.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                match phang_native::eval_json(w.as_ref(), "window.__phangDiag||null").await {
                    Ok(v) => {
                        eprintln!("hubdiag {label}: {v}");
                        if let Ok(v) =
                            phang_native::eval_json(w.as_ref(), crate::capture::VIDEO_DIAG_JS).await
                        {
                            eprintln!("hubvideo {label}: {v}");
                        }
                    }
                    Err(e) if e == "webview closed" => break,
                    Err(e) => eprintln!("hubdiag {label}: error {e}"),
                }
                if w.is_visible().is_err() {
                    break;
                }
            }
        });
    }
    // A snapshot every 30 s (viewers and comments at that moment).
    tauri::async_runtime::spawn(crate::capture::run(
        Arc::clone(shell),
        window.clone(),
        label.clone(),
        it.handle.clone(),
        it.session_id.clone(),
    ));
    tauri::async_runtime::spawn(crate::hosts::watch(
        Arc::clone(shell),
        window.clone(),
        label.clone(),
        it.handle.clone(),
        it.session_id.clone(),
    ));
    // Closing the window the seller opened to look only hides it; the live keeps being answered.
    {
        let shell = Arc::clone(shell);
        let app = app.clone();
        let label = label.clone();
        window.on_window_event(move |ev| {
            if let WindowEvent::CloseRequested { api, .. } = ev
                && !shell.quitting.load(Ordering::SeqCst)
                && lock(&shell.hubs).values().any(|e| e.label == label)
            {
                api.prevent_close();
                if let Some(e) = lock(&shell.hubs).values().find(|e| e.label == label) {
                    e.shown.store(false, Ordering::SeqCst);
                }
                if let Some(w) = app.get_webview_window(&label) {
                    tauri::async_runtime::spawn(async move { stow(&w).await });
                }
            }
        });
    }
    {
        let w = window.clone();
        tauri::async_runtime::spawn(async move {
            let _ = phang_native::set_muted(w.as_ref(), true).await;
        });
    }
    lock(&shell.hubs).insert(
        it.session_id.clone(),
        HubEntry {
            label,
            session_id: it.session_id.clone(),
            hub_account_id: it.hub_account_id.clone(),
            handle: it.handle.clone(),
            window,
            busy: Arc::new(AtomicBool::new(false)),
            shown: Arc::new(AtomicBool::new(false)),
            navigated_at: Arc::new(Mutex::new(Instant::now())),
        },
    );
    if let Some(e) = lock(&shell.hubs).get(&it.session_id).cloned() {
        tauri::async_runtime::spawn(watch_page(Arc::clone(shell), e));
    }
    Ok(())
}

/// keeper.js closeHub.
pub fn close_hub(shell: &Shell, session_id: &str) {
    let Some(e) = lock(&shell.hubs).remove(session_id) else {
        return;
    };
    lock(&shell.gate).forget(&e.label);
    let _ = e.window.destroy();
}

/// keeper.js drainHub: type every reply the engine hands this live, one at a time.
async fn drain_hub(shell: &Shell, e: &HubEntry) {
    if e.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(out) = shell.api.get(&outbox_path(&e.session_id)).await {
        for it in out
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if shell.quitting.load(Ordering::SeqCst) {
                break;
            }
            let text = it.get("text").and_then(Value::as_str).unwrap_or("");
            let id = it.get("id").cloned().unwrap_or(Value::Null);
            // Checked right before typing each one: the page may have moved since.
            let res = if !on_channel(&e.window, &e.handle) {
                Err("หน้าไลฟ์ไม่ได้อยู่ที่ช่องนี้ จึงไม่ส่ง".to_string())
            } else if !lock(&shell.onair).may_reply(&e.session_id, Instant::now()) {
                Err("ยังยืนยันไม่ได้ว่าหน้านี้เป็นไลฟ์ของช่องนี้ที่กำลังไลฟ์อยู่ จึงไม่ส่ง".to_string())
            } else {
                phang_native::type_comment(e.window.as_ref(), text).await
            };
            let _ = shell
                .api
                .post("/api/keeper/result", &result_body(&e.session_id, &id, &res))
                .await;
        }
    }
    e.busy.store(false, Ordering::SeqCst);
}

/// keeper.js showHub: show (or hide) the shared account's page for one live.
pub fn show_hub(shell: &Shell, session_id: &str) -> Value {
    let e = lock(&shell.hubs)
        .get(session_id)
        .map(|e| (e.window.clone(), Arc::clone(&e.shown)));
    let Some((w, shown)) = e else {
        return json!({"ok": false, "error": "ยังไม่ได้เปิดหน้าของบัญชีตอบกลางสำหรับไลฟ์นี้"});
    };
    let show = !shown.load(Ordering::SeqCst);
    shown.store(show, Ordering::SeqCst);
    tauri::async_runtime::spawn(async move {
        if show {
            reveal(&w).await;
        } else {
            stow(&w).await;
        }
    });
    json!({"ok": true, "visible": show})
}

/// Where hub windows wait off-screen on Windows (logical px). macOS won't keep a window there
/// (it pulls it back until a strip shows), so there it becomes a ghost instead.
pub(crate) const PARK_X: f64 = -30000.0;
pub(crate) const PARK_Y: f64 = -30000.0;

/// Out of the seller's sight but still a visible page for the browser engine.
pub(crate) async fn stow(w: &WebviewWindow) {
    if !phang_native::set_ghost(w.as_ref(), true)
        .await
        .unwrap_or(false)
    {
        let _ = w.set_position(tauri::LogicalPosition::new(PARK_X, PARK_Y));
    }
}

/// Bring it in front of the seller.
pub(crate) async fn reveal(w: &WebviewWindow) {
    let _ = phang_native::set_ghost(w.as_ref(), false).await;
    let _ = w.show();
    let _ = w.center();
    let _ = w.set_focus();
}

/// The live a hub window label belongs to (for the frame ingest command).
/// The session id and channel of a hub window label.
pub fn hub_for_label(shell: &Shell, label: &str) -> Option<(String, String)> {
    if !label.starts_with(ids::HUB_PREFIX) {
        return None;
    }
    lock(&shell.hubs)
        .values()
        .find(|e| e.label == label)
        .map(|e| (e.session_id.clone(), e.handle.clone()))
}

pub fn session_for_label(shell: &Shell, label: &str) -> Option<String> {
    if !label.starts_with(ids::HUB_PREFIX) {
        return None;
    }
    lock(&shell.hubs)
        .values()
        .find(|e| e.label == label)
        .map(|e| e.session_id.clone())
}

/// Close every hub window (app exit), without the hide-on-close.
pub fn close_all(shell: &Shell) {
    let sids: Vec<String> = lock(&shell.hubs).keys().cloned().collect();
    for sid in sids {
        close_hub(shell, &sid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(sid: &str, hub: &str, handle: &str) -> HubItem {
        HubItem {
            session_id: sid.into(),
            hub_account_id: hub.into(),
            handle: handle.into(),
            ..HubItem::default()
        }
    }

    fn cur(sid: &str, hub: &str, handle: &str, alive: bool) -> Current {
        Current {
            session_id: sid.into(),
            hub_account_id: hub.into(),
            handle: handle.into(),
            alive,
        }
    }

    #[test]
    fn parses_state() {
        let st = json!({"items": [], "hub": [
            {"sessionId": "s1", "accountId": "a", "hubAccountId": "h", "handle": "shop", "hubHandle": "hh", "proxyUrl": ""},
            {"sessionId": 5},
            {"sessionId": "s2"}
        ]});
        let items = hub_items(&st);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            HubItem {
                session_id: "s1".into(),
                account_id: "a".into(),
                hub_account_id: "h".into(),
                handle: "shop".into(),
                hub_handle: "hh".into(),
                proxy_url: String::new(),
            }
        );
        assert!(hub_items(&json!({})).is_empty());
        assert!(hub_items(&Value::Null).is_empty());
    }

    #[test]
    fn plan_opens_keeps_and_closes() {
        let current = vec![
            cur("keep", "h", "a", true),
            cur("gone", "h", "b", true),
            cur("moved", "h", "c", true),
            cur("dead", "h", "d", false),
            cur("newhub", "h", "e", true),
        ];
        let wanted = vec![
            item("keep", "h", "a"),
            item("moved", "h", "c2"),
            item("dead", "h", "d"),
            item("newhub", "h2", "e"),
            item("fresh", "h", "f"),
            item("fresh", "h", "f"),
            item("bad id!", "h", "g"),
        ];
        let p = plan(&current, &wanted);
        assert_eq!(p.close, vec!["gone", "moved", "dead", "newhub"]);
        let open: Vec<_> = p.open.iter().map(|i| i.session_id.as_str()).collect();
        assert_eq!(open, vec!["moved", "dead", "newhub", "fresh"]);
        assert_eq!(plan(&[], &[]), Plan::default());
    }

    #[test]
    fn request_shapes() {
        assert_eq!(
            outbox_path("s 1"),
            "/api/keeper/outbox?via=hub&sessionId=s%201"
        );
        assert_eq!(
            result_body("s1", &json!("r7"), &Ok(())),
            json!({"sessionId": "s1", "id": "r7", "kind": "reply", "ok": true, "error": ""})
        );
        assert_eq!(
            result_body("s1", &json!("r8"), &Err("ไม่พบช่องพิมพ์คอมเมนต์".into())),
            json!({"sessionId": "s1", "id": "r8", "kind": "reply", "ok": false, "error": "ไม่พบช่องพิมพ์คอมเมนต์"})
        );
    }
}
