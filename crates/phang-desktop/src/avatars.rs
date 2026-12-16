//! Channel pictures from TikTok: the channel's own public profile page is opened once in a hidden
//! window that is signed in to nothing, the address of its picture is read from the data TikTok
//! renders into the page, and the picture is kept in `<data>/avatars/@<handle>.img`. Nothing is
//! clicked, no other address is asked, and a page that asks for a check is left alone.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use crate::app::Shell;
use crate::{ids, scripts};

/// How long the page may take to show its data.
const PAGE_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_BYTES: usize = 3 * 1024 * 1024;
/// A picture is looked up again after this long.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// After a failure the app waits this long before it tries a channel again by itself.
const RETRY: Duration = Duration::from_secs(6 * 3600);
const EVERY: Duration = Duration::from_secs(10);

/// What [`scripts::PAGE_AVATAR_JS`] answers.
#[derive(Debug, Deserialize)]
struct PageAvatar {
    /// The @name the page says it belongs to.
    handle: String,
    url: String,
}

fn file(shell: &Shell, handle: &str) -> Option<PathBuf> {
    ids::is_handle(handle).then(|| {
        shell
            .data_dir
            .join("avatars")
            .join(format!("@{}.img", handle.to_ascii_lowercase()))
    })
}

/// TikTok's picture servers, over https.
fn picture_url(s: &str) -> Option<Url> {
    const HOSTS: &[&str] = &[
        "tiktokcdn.com",
        "tiktokcdn-us.com",
        "tiktokcdn-eu.com",
        "ibyteimg.com",
    ];
    let u = Url::parse(s).ok().filter(|u| u.scheme() == "https")?;
    let host = u.host_str()?.to_ascii_lowercase();
    HOSTS
        .iter()
        .any(|h| host.strip_suffix(h).is_some_and(|r| r.ends_with('.')))
        .then_some(u)
}

/// The kind of picture, from its first bytes; anything else is not kept.
fn mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// The pictures kept for `handles`: lower-case handle → data address.
fn list(shell: &Shell, handles: &HashSet<String>) -> Value {
    use base64::Engine as _;
    let mut out = Map::new();
    for h in handles {
        let Some(b) = file(shell, h).and_then(|f| std::fs::read(f).ok()) else {
            continue;
        };
        if let Some(m) = mime(&b) {
            let data = base64::engine::general_purpose::STANDARD.encode(&b);
            out.insert(h.clone(), json!(format!("data:{m};base64,{data}")));
        }
    }
    Value::Object(out)
}

/// The @names of every channel in the app, lower case; `None` when the engine did not answer.
async fn handles(shell: &Shell) -> Option<HashSet<String>> {
    let hub = shell.api.get("/api/reply-hub").await.ok()?;
    let accounts = shell.api.get("/api/accounts").await.ok()?;
    Some(handles_in(&hub, &accounts))
}

fn handles_in(hub: &Value, accounts: &Value) -> HashSet<String> {
    let rows = |v: &Value, key: &str| -> Vec<Value> {
        v.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let of = |v: &Value| v.get("handle").and_then(Value::as_str).map(str::to_owned);
    let typed = hub.get("handles").and_then(Value::as_object);
    rows(hub, "extra")
        .iter()
        .chain(&rows(accounts, "items"))
        .filter_map(of)
        .chain(
            typed
                .into_iter()
                .flat_map(|m| m.values().filter_map(|v| v.as_str().map(str::to_owned))),
        )
        .filter(|h| ids::is_handle(h))
        .map(|h| h.to_ascii_lowercase())
        .collect()
}

/// `window.phang.avatars(handle)`: the pictures of every channel, after looking up `handle`'s
/// again when it is given.
pub async fn run(app: &AppHandle, shell: &Arc<Shell>, handle: &str) -> Result<Value, String> {
    let known = handles(shell).await.ok_or("อ่านรายชื่อช่องไม่ได้")?;
    if !handle.is_empty() {
        if !known.contains(&handle.to_ascii_lowercase()) {
            return Err("ไม่พบช่องนี้ในแอป".into());
        }
        fetch(app, shell, handle).await?;
    }
    Ok(list(shell, &known))
}

async fn fetch(app: &AppHandle, shell: &Arc<Shell>, handle: &str) -> Result<(), String> {
    let path = file(shell, handle).ok_or("ชื่อ @ ไม่ถูกต้อง")?;
    let _one = shell.avatar_gate.lock().await; // one page at a time
    let url = from_page(app, shell, handle).await?;
    let bytes = download(url).await?;
    let dir = path.parent().ok_or("ที่เก็บไม่ถูกต้อง")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| e.to_string())
}

async fn from_page(app: &AppHandle, shell: &Arc<Shell>, handle: &str) -> Result<Url, String> {
    let page = Url::parse(&format!(
        "https://www.tiktok.com/@{}",
        ids::encode_uri_component(handle)
    ))
    .map_err(|e| e.to_string())?;
    let n = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let w = WebviewWindowBuilder::new(app, format!("avatar-{n}"), WebviewUrl::External(page))
        .title("ผังไลฟ์")
        .inner_size(1100.0, 820.0)
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .incognito(true)
        .initialization_script(scripts::MUTE_JS)
        .on_navigation(|u| ids::is_tiktok_url(u) || u.scheme() == "about")
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(|e| e.to_string())?;
    let until = Instant::now() + PAGE_TIMEOUT;
    let mut found = Err("TikTok ยังไม่แสดงหน้าโปรไฟล์ของช่องนี้ ตรวจชื่อ @ หรือลองใหม่ภายหลัง".to_string());
    while Instant::now() < until && !shell.quitting.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let Ok(v) = phang_native::eval_json(w.as_ref(), scripts::PAGE_AVATAR_JS).await else {
            continue;
        };
        if let Ok(Some(p)) = serde_json::from_value::<Option<PageAvatar>>(v)
            && p.handle.eq_ignore_ascii_case(handle)
            && let Some(u) = picture_url(&p.url)
        {
            found = Ok(u);
            break;
        }
    }
    let _ = w.destroy();
    found
}

async fn download(url: Url) -> Result<Vec<u8>, String> {
    const OFFLINE: &str = "โหลดรูปจาก TikTok ไม่ได้ ลองใหม่อีกครั้ง";
    // reqwest is built without a TLS provider of its own (see `cloud.rs`).
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let mut r = http.get(url).send().await.map_err(|_| OFFLINE)?;
    if !r.status().is_success() {
        return Err(OFFLINE.into());
    }
    let mut out = Vec::new();
    while let Some(c) = r.chunk().await.map_err(|_| OFFLINE)? {
        if out.len() + c.len() > MAX_BYTES {
            return Err("รูปใหญ่เกินไป".into());
        }
        out.extend_from_slice(&c);
    }
    mime(&out).map(|_| ()).ok_or(OFFLINE)?;
    Ok(out)
}

/// Gives channels without a picture theirs, one at a time, and drops those of removed channels.
pub async fn run_loop(app: AppHandle, shell: Arc<Shell>) {
    let mut failed: HashMap<String, Instant> = HashMap::new();
    loop {
        tokio::time::sleep(EVERY).await;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        let Some(known) = handles(&shell).await else {
            continue;
        };
        sweep(&shell, &known);
        failed.retain(|h, at| known.contains(h) && at.elapsed() < RETRY);
        let next = known
            .iter()
            .find(|h| !failed.contains_key(*h) && file(&shell, h).is_some_and(|f| is_old(&f)));
        if let Some(h) = next
            && let Err(e) = fetch(&app, &shell, h).await
        {
            eprintln!("avatar: {e}");
            failed.insert(h.clone(), Instant::now());
        }
    }
}

fn is_old(f: &std::path::Path) -> bool {
    std::fs::metadata(f)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_none_or(|d| d > KEEP)
}

fn sweep(shell: &Shell, known: &HashSet<String>) {
    let Ok(dir) = std::fs::read_dir(shell.data_dir.join("avatars")) else {
        return;
    };
    for f in dir.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if let Some(h) = name.strip_prefix('@').and_then(|n| n.strip_suffix(".img"))
            && !known.contains(h)
        {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// The automatic lookup runs in the released app; a development build (tests, made-up channels)
/// only looks a picture up when asked, unless `PHANGLIVE_AVATARS` is set.
pub fn automatic() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("PHANGLIVE_AVATARS").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tiktok_picture_servers() {
        for ok in [
            "https://p16-sign-sg.tiktokcdn.com/aweme/720x720/a.jpeg?x-expires=1",
            "https://p16-common-sign.tiktokcdn-us.com/a.webp",
        ] {
            assert!(picture_url(ok).is_some(), "{ok}");
        }
        for bad in [
            "http://p16.tiktokcdn.com/a.jpeg",
            "https://eviltiktokcdn.com/a.jpeg",
            "https://tiktokcdn.com.example.com/a.jpeg",
            "https://127.0.0.1/a.jpeg",
            "file:///etc/hosts",
            "",
        ] {
            assert!(picture_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_pictures_are_kept() {
        assert_eq!(mime(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(mime(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(mime(b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(mime(b"<html>"), None);
        assert_eq!(mime(b""), None);
    }

    #[test]
    fn handles_of_every_kind_of_channel() {
        let hub =
            json!({"extra": [{"handle": "Shop_One"}], "handles": {"a": "two.shop", "b": "../x"}});
        let accounts = json!({"items": [{"handle": "three"}, {"handle": ""}]});
        let want = ["shop_one", "two.shop", "three"].map(String::from);
        assert_eq!(handles_in(&hub, &accounts), HashSet::from(want));
    }
}
