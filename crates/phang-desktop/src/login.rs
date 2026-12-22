//! TikTok login / logout per account (port of `loginTikTok` / `logoutTikTok` in electron/main.js).
//!
//! The seller logs in themselves in TikTok's own login page, in a window on the account's own
//! browser profile. Login is detected from the profile's cookie jar (research.md row 3: WebKit
//! can't show request headers, so the jar fallback of main.js is the main path here): once
//! `sessionid` and `multi_sids` are set, the page is nudged to `/foryou`, 4 s later the jar's
//! tiktok.com cookies become the header that is handed to the engine
//! (`POST /api/accounts/{id}/cookie`), which encrypts and keeps it. It never reaches the UI.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tokio::sync::Notify;
use url::Url;

use crate::app::{Shell, lock};
use crate::{hub, ids, scripts};

pub const LOGIN_URL: &str = "https://www.tiktok.com/login";
pub const FORYOU_URL: &str = "https://www.tiktok.com/foryou";
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// `GET /api/accounts/{id}/options` → `proxyUrl`, as a webview proxy (main.js `proxyFor`).
pub async fn proxy_for(shell: &Shell, account_id: &str) -> Option<Url> {
    let o = shell
        .api
        .get(&format!("/api/accounts/{account_id}/options"))
        .await
        .ok()?;
    ids::webview_proxy(o.get("proxyUrl").and_then(Value::as_str).unwrap_or(""))
}

/// `domain: 'tiktok.com'` in Electron's cookie query: the domain itself or a subdomain.
pub fn is_tiktok_cookie_domain(domain: &str) -> bool {
    let d = domain.trim_start_matches('.').to_ascii_lowercase();
    d == "tiktok.com" || d.ends_with(".tiktok.com")
}

/// main.js `saveFromJar`: needs non-empty `sessionid` and `multi_sids`; the header is every
/// tiktok.com cookie as `name=value`, one per name (a later value wins, first position kept, like
/// a JS `Map`), joined with `; `. Returns the header and the cookie count.
pub fn cookie_header<'a>(
    jar: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> Option<(String, usize)> {
    let mut by_name: Vec<(String, String)> = Vec::new();
    for (domain, name, value) in jar {
        if !is_tiktok_cookie_domain(domain) {
            continue;
        }
        match by_name.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = value.to_string(),
            None => by_name.push((name.to_string(), value.to_string())),
        }
    }
    let has = |n: &str| by_name.iter().any(|(k, v)| k == n && !v.is_empty());
    if !has("sessionid") || !has("multi_sids") {
        return None;
    }
    let header = by_name
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Some((header, by_name.len()))
}

/// The body main.js posts to `/api/accounts/{id}/cookie`.
pub fn cookie_body(header: &str, user_agent: &str, handle: &str) -> Value {
    json!({"cookie": header, "userAgent": user_agent, "handle": handle, "verify": false})
}

fn err(msg: &str) -> Value {
    json!({"ok": false, "error": msg})
}

async fn read_jar(w: &WebviewWindow) -> Result<Option<(String, usize)>, String> {
    let w = w.clone();
    // Cookie reads wait for the main thread: never from it (Tauri docs: deadlock on Windows).
    let cookies = tauri::async_runtime::spawn_blocking(move || w.cookies())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let jar: Vec<(String, String, String)> = cookies
        .iter()
        .map(|c| {
            (
                c.domain().unwrap_or("").to_string(),
                c.name().to_string(),
                c.value().to_string(),
            )
        })
        .collect();
    Ok(cookie_header(
        jar.iter()
            .map(|(d, n, v)| (d.as_str(), n.as_str(), v.as_str())),
    ))
}

async fn eval_or_null(w: &WebviewWindow, js: &str) -> Value {
    phang_native::eval_json(w.as_ref(), js)
        .await
        .unwrap_or(Value::Null)
}

async fn save(
    shell: &Shell,
    account_id: &str,
    w: &WebviewWindow,
    header: &str,
    count: usize,
    handle: &str,
) -> Value {
    let ua = eval_or_null(w, scripts::USER_AGENT_JS).await;
    let body = cookie_body(header, ua.as_str().unwrap_or(""), handle);
    match shell
        .api
        .post(&format!("/api/accounts/{account_id}/cookie"), &body)
        .await
    {
        Ok(_) => json!({"ok": true, "cookieCount": count}),
        Err(e) => err(&e),
    }
}

/// main.js `loginTikTok`.
pub async fn login(app: &AppHandle, shell: &Arc<Shell>, account_id: &Value) -> Value {
    let Some(id) = account_id
        .as_str()
        .filter(|s| ids::is_account_id(s))
        .map(str::to_string)
    else {
        return err("บัญชีไม่ถูกต้อง");
    };
    let label = format!("login-{id}");
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.show();
        let _ = w.set_focus();
        return err("หน้าต่างเข้าสู่ระบบของบัญชีนี้เปิดอยู่แล้ว");
    }
    let proxy = proxy_for(shell, &id).await;
    let profile = ids::profile_id(&id);
    let popups = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

    let Ok(blank) = Url::parse("about:blank") else {
        return err("about:blank");
    };
    let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank))
        .title("เข้าสู่ระบบ TikTok")
        .inner_size(1160.0, 860.0)
        .profile_identifier(profile)
        .initialization_script(scripts::MUTE_JS);
    if let Some(p) = proxy.clone() {
        b = b.proxy_url(p);
    }
    // Google/Facebook/Apple pop-ups open inside the same profile so their login lands here too.
    {
        let app = app.clone();
        let shell = Arc::clone(shell);
        let popups = Arc::clone(&popups);
        let id = id.clone();
        b = b.on_new_window(move |_url, features| {
            let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
            let Ok(blank) = Url::parse("about:blank") else {
                return NewWindowResponse::Deny;
            };
            let pb = WebviewWindowBuilder::new(
                &app,
                format!("login-{id}-popup-{n}"),
                WebviewUrl::External(blank),
            )
            .window_features(features)
            .inner_size(600.0, 720.0)
            .title("เข้าสู่ระบบ TikTok");
            // macOS: window_features already carries the opener's configuration (same data store).
            #[cfg(not(target_os = "macos"))]
            let pb = pb.profile_identifier(profile);
            match pb.build() {
                Ok(window) => {
                    lock(&popups).push(window.label().to_string());
                    NewWindowResponse::Create { window }
                }
                Err(_) => NewWindowResponse::Deny,
            }
        });
    }
    let w = match b.build() {
        Ok(w) => w,
        Err(e) => return err(&e.to_string()),
    };
    lock(&shell.logins).insert(id.clone());
    let closed = Arc::new(Notify::new());
    {
        let closed = Arc::clone(&closed);
        w.on_window_event(move |ev| {
            if let WindowEvent::CloseRequested { api, .. } = ev {
                // Read the jar one last time before the window goes (see below).
                api.prevent_close();
                closed.notify_one();
            }
        });
    }
    {
        let w = w.clone();
        tauri::async_runtime::spawn(async move {
            let _ = phang_native::set_muted(w.as_ref(), true).await;
        });
    }
    // Start from a clean slate so an old, expired login can't be picked up as "logged in".
    let _ = w.clear_all_browsing_data();
    tokio::time::sleep(Duration::from_millis(500)).await;
    if let Ok(u) = Url::parse(LOGIN_URL) {
        let _ = w.navigate(u);
    }

    let result = tokio::select! {
        r = drive(shell, &id, &w) => r,
        () = closed.notified() => {
            // Closing the window after logging in still counts: read the cookie jar one last time.
            match read_jar(&w).await {
                Ok(Some((header, count))) => save(shell, &id, &w, &header, count, "").await,
                _ => err("ยังไม่พบการเข้าสู่ระบบ — ล็อกอินให้เสร็จจนเห็นหน้าฟีด แล้วค่อยปิดหน้าต่าง"),
            }
        }
        () = tokio::time::sleep(LOGIN_TIMEOUT) => err("หมดเวลารอเข้าสู่ระบบ (10 นาที) — ลองอีกครั้ง"),
    };
    for l in lock(&popups).drain(..) {
        if let Some(p) = app.get_webview_window(&l) {
            let _ = p.destroy();
        }
    }
    let _ = w.destroy();
    lock(&shell.logins).remove(&id);
    result
}

/// main.js login `tick` (every second), jar path.
async fn drive(shell: &Shell, id: &str, w: &WebviewWindow) -> Value {
    let opened = Instant::now();
    let mut clicked = false;
    let mut nudged: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if !clicked && opened.elapsed() < Duration::from_secs(20) {
            clicked = eval_or_null(w, scripts::CLICK_LOGIN_JS).await == Value::Bool(true);
        }
        let jar = match read_jar(w).await {
            Ok(j) => j,
            Err(e) => return err(&e),
        };
        let Some((header, count)) = jar else { continue };
        match nudged {
            None => {
                // Nudge the page so a real logged-in page loads (and sets its cookies).
                nudged = Some(Instant::now());
                if let Ok(u) = Url::parse(FORYOU_URL) {
                    let _ = w.navigate(u);
                }
                continue;
            }
            Some(t) if t.elapsed() < Duration::from_secs(4) => continue,
            Some(_) => {}
        }
        // Give the landing page a moment, then read the @handle from its profile link.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let (header, count) = match read_jar(w).await {
            Ok(Some(v)) => v,
            _ => (header, count),
        };
        let handle = eval_or_null(w, scripts::PROFILE_HANDLE_JS).await;
        return save(shell, id, w, &header, count, handle.as_str().unwrap_or("")).await;
    }
}

/// main.js `logoutTikTok` (which cleared the partition): close what uses the account's profile
/// and remove the profile. Hub windows that still need it are reopened by the next tick.
pub async fn logout(app: &AppHandle, shell: &Arc<Shell>, account_id: &Value) -> Value {
    let Some(id) = account_id
        .as_str()
        .filter(|s| ids::is_account_id(s))
        .map(str::to_string)
    else {
        return Value::Null;
    };
    let using: Vec<String> = lock(&shell.hubs)
        .values()
        .filter(|e| e.hub_account_id == id)
        .map(|e| e.session_id.clone())
        .collect();
    for sid in using {
        hub::close_hub(shell, &sid);
    }
    if let Some(w) = app.get_webview_window(&format!("login-{id}")) {
        let _ = w.destroy();
    }
    clear_profile(app, shell, ids::profile_id(&id)).await;
    Value::Null
}

/// Forgets everything a browser profile holds (its login too). The windows that used it are
/// closed already.
pub async fn clear_profile(app: &AppHandle, shell: &Shell, profile: [u8; 16]) {
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        if app.remove_profile(profile).await.is_ok() {
            return;
        }
    }
    // Still in use (or never created): wipe it through a hidden webview instead, like Electron's
    // clearStorageData.
    let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
    if let Ok(blank) = Url::parse("about:blank")
        && let Ok(w) =
            WebviewWindowBuilder::new(app, format!("wipe-{n}"), WebviewUrl::External(blank))
                .visible(false)
                .focused(false)
                .profile_identifier(profile)
                .build()
    {
        let _ = w.clear_all_browsing_data();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = w.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_needs_both_session_cookies() {
        assert_eq!(cookie_header([(".tiktok.com", "sessionid", "abc")]), None);
        assert_eq!(
            cookie_header([
                (".tiktok.com", "sessionid", ""),
                (".tiktok.com", "multi_sids", "1")
            ]),
            None
        );
        let jar = [
            (".tiktok.com", "ttwid", "t1"),
            ("www.tiktok.com", "sessionid", "s"),
            (".example.com", "x", "nope"),
            (".tiktok.com", "multi_sids", "m"),
            ("webcast.tiktok.com", "ttwid", "t2"),
            ("eviltiktok.com", "y", "nope"),
        ];
        assert_eq!(
            cookie_header(jar),
            Some(("ttwid=t2; sessionid=s; multi_sids=m".to_string(), 3))
        );
    }

    #[test]
    fn cookie_domains() {
        assert!(is_tiktok_cookie_domain(".tiktok.com"));
        assert!(is_tiktok_cookie_domain("TikTok.com"));
        assert!(is_tiktok_cookie_domain("www.tiktok.com"));
        assert!(!is_tiktok_cookie_domain("tiktok.com.evil"));
        assert!(!is_tiktok_cookie_domain("nottiktok.com"));
    }

    #[test]
    fn cookie_body_shape() {
        assert_eq!(
            cookie_body("a=b", "UA", "shop"),
            json!({"cookie": "a=b", "userAgent": "UA", "handle": "shop", "verify": false})
        );
    }
}
