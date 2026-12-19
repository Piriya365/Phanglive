//! Channel pictures from TikTok. First the page TikTok offers other sites for showing a creator's
//! profile (`/embed/@name`) is read: it answers at once for a public channel. A channel that can't be
//! embedded is looked up on its own public profile page, opened in a hidden window on a browser
//! profile of its own that is signed in to nothing; that page often comes back empty. Either way the
//! address of the picture is read from the data TikTok renders into the page, and the picture is kept
//! in `<data>/avatars/@<handle>.img`. Nothing is clicked, no other address is asked, and a page that
//! asks for a check is left alone.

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
/// The embed page's picture is 100 pixels wide and a few kB; a file over this came from the profile
/// page, which has a sharper one.
const SHARP: u64 = 10_000;
/// A sharp picture is kept until the profile page failed this often; then the small one, which may
/// be newer, takes its place.
const KEEP_SHARP: usize = 3;
/// The element with the data in TikTok's embed page.
const EMBED_DATA: &str = "id=\"__FRONTITY_CONNECT_STATE__\"";
const OFFLINE: &str = "โหลดรูปจาก TikTok ไม่ได้ ลองใหม่อีกครั้ง";
/// A picture is looked up again after this long.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long the app waits before it tries a channel again by itself, after one failure, two, …
/// TikTok now and then answers with an empty page, mostly when several profiles are opened in a
/// row; the same channel works a little later.
const RETRY: &[Duration] = &[
    Duration::from_secs(3),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(3600),
    Duration::from_secs(6 * 3600),
];
/// How often the loop looks for a channel that was just added.
const EVERY: Duration = Duration::from_secs(2);
/// Between two profile pages, and after one that came to nothing.
const GAP: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_secs(2 * 60);
/// An empty page is loaded again after this long, this many times.
const BLANK: Duration = Duration::from_secs(4);
const RELOADS: usize = 2;

/// What [`scripts::PAGE_AVATAR_JS`] answers.
#[derive(Debug, Deserialize)]
struct PageAvatar {
    /// The @name the page says it belongs to.
    handle: String,
    url: String,
}

/// What [`scripts::PAGE_AVATAR_DIAG_JS`] says about a page without a picture (the rest is for the log).
#[derive(Debug, Deserialize)]
struct PageState {
    ready: String,
    /// The page has TikTok's data in it.
    data: bool,
    /// The page asks for a check.
    check: bool,
}

impl PageState {
    /// Finished loading with nothing in it.
    fn is_blank(&self) -> bool {
        self.ready == "complete" && !self.data && !self.check
    }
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
        let _one = shell.avatar_gate.lock().await; // one at a time
        if from_embed(shell, handle).await.is_err() {
            from_page(app, shell, handle).await?;
        }
    }
    Ok(list(shell, &known))
}

/// Keeps the picture at `url` as `handle`'s.
async fn keep(shell: &Shell, handle: &str, url: Url) -> Result<(), String> {
    let path = file(shell, handle).ok_or("ชื่อ @ ไม่ถูกต้อง")?;
    let bytes = download(url, MAX_BYTES).await?;
    mime(&bytes).ok_or(OFFLINE)?;
    let dir = path.parent().ok_or("ที่เก็บไม่ถูกต้อง")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| e.to_string())
}

/// The picture by way of TikTok's embed page.
async fn from_embed(shell: &Shell, handle: &str) -> Result<(), String> {
    let page = Url::parse(&format!(
        "https://www.tiktok.com/embed/@{}",
        ids::encode_uri_component(handle)
    ))
    .map_err(|e| e.to_string())?;
    let html = download(page, MAX_BYTES).await?;
    let url = embed_picture(&String::from_utf8_lossy(&html), handle)
        .ok_or("TikTok ไม่ให้ฝังโปรไฟล์ของช่องนี้")?;
    keep(shell, handle, url).await
}

/// The address of `handle`'s picture in an embed page (`source.data["/embed/@…"].userInfo`).
fn embed_picture(html: &str, handle: &str) -> Option<Url> {
    let (_, rest) = html.split_once(EMBED_DATA)?;
    let (_, rest) = rest.split_once('>')?;
    let (data, _) = rest.split_once("</script>")?;
    let data: Value = serde_json::from_str(data).ok()?;
    data.pointer("/source/data")?
        .as_object()?
        .values()
        .filter_map(|page| page.get("userInfo"))
        .filter(|u| {
            u.get("uniqueId")
                .and_then(Value::as_str)
                .is_some_and(|id| id.eq_ignore_ascii_case(handle))
        })
        .find_map(|u| picture_url(u.get("avatarThumbUrl")?.as_str()?))
}

/// The picture by way of the channel's own profile page, in a hidden window.
async fn from_page(app: &AppHandle, shell: &Arc<Shell>, handle: &str) -> Result<(), String> {
    let url = page_picture(app, shell, handle).await?;
    keep(shell, handle, url).await
}

async fn page_picture(app: &AppHandle, shell: &Arc<Shell>, handle: &str) -> Result<Url, String> {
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
        .profile_identifier(ids::profile_id("avatars"))
        .initialization_script(scripts::MUTE_JS)
        .on_navigation(|u| ids::is_tiktok_url(u) || u.scheme() == "about")
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(|e| e.to_string())?;
    let until = Instant::now() + PAGE_TIMEOUT;
    let mut found = Err("TikTok ยังไม่แสดงหน้าโปรไฟล์ของช่องนี้ ตรวจชื่อ @ หรือลองใหม่ภายหลัง".to_string());
    let (mut loaded, mut reloads) = (Instant::now(), 0);
    while Instant::now() < until && !shell.quitting.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(250)).await;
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
        if loaded.elapsed() < BLANK {
            continue;
        }
        let state = phang_native::eval_json(w.as_ref(), scripts::PAGE_AVATAR_DIAG_JS).await;
        let Some(state) = state
            .ok()
            .and_then(|v| serde_json::from_value::<PageState>(v).ok())
        else {
            continue;
        };
        // A check is for a person to answer, and a third empty page will not be the last.
        if state.check || (state.is_blank() && reloads == RELOADS) {
            break;
        }
        if state.is_blank() {
            reloads += 1;
            let _ = w.reload();
        }
        loaded = Instant::now();
    }
    if found.is_err() {
        // What the page was instead, for the log: no names, no addresses.
        let seen = phang_native::eval_json(w.as_ref(), scripts::PAGE_AVATAR_DIAG_JS).await;
        phang_log::log!("avatar: page was {seen:?}");
    }
    let _ = w.destroy();
    found
}

async fn download(url: Url, most: usize) -> Result<Vec<u8>, String> {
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
        if out.len() + c.len() > most {
            return Err("รูปใหญ่เกินไป".into());
        }
        out.extend_from_slice(&c);
    }
    Ok(out)
}

/// Gives channels without a picture theirs, one at a time, and drops those of removed channels.
pub async fn run_loop(app: AppHandle, shell: Arc<Shell>) {
    let mut failed: HashMap<String, (usize, Instant)> = HashMap::new();
    // When the last profile page was closed, and whether it gave a picture.
    let mut last: Option<(Instant, bool)> = None;
    loop {
        tokio::time::sleep(EVERY).await;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        let Some(known) = handles(&shell).await else {
            continue;
        };
        sweep(&shell, &known);
        failed.retain(|h, _| known.contains(h));
        let wanted = known.iter().filter_map(|h| {
            let f = file(&shell, h)?;
            let failures = failed.get(h).map(|(n, at)| (*n, at.elapsed()));
            is_old(&f).then(|| Wanted {
                handle: h,
                has_picture: f.exists(),
                failures,
            })
        });
        let Some(h) = next(wanted, last.map(|(at, ok)| (at.elapsed(), ok))) else {
            continue;
        };
        let failures = failed.get(&h).map_or(0, |(n, _)| *n);
        let sharp = file(&shell, &h)
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() > SHARP);
        let mut got = if sharp && failures < KEEP_SHARP {
            Err(String::new())
        } else {
            let _one = shell.avatar_gate.lock().await;
            from_embed(&shell, &h).await
        };
        // The profile page is slow: other channels that were just added go before it.
        if got.is_err() && (sharp || failures > 0) {
            let _one = shell.avatar_gate.lock().await;
            got = from_page(&app, &shell, &h).await;
            last = Some((Instant::now(), got.is_ok()));
        }
        match got {
            Ok(()) => drop(failed.remove(&h)),
            Err(e) => {
                phang_log::log!("avatar: {e}");
                failed.insert(h, (failures + 1, Instant::now()));
            }
        }
    }
}

/// A channel whose picture is missing or old.
struct Wanted<'a> {
    handle: &'a str,
    has_picture: bool,
    /// How many times in a row it failed, and how long ago the last time was.
    failures: Option<(usize, Duration)>,
}

/// The channel to look up now: one that was just added goes first and waits for nothing, then those
/// that failed and still show no picture, then old pictures. `last`: how long ago the last profile
/// page was, and whether it gave a picture.
fn next<'a>(
    wanted: impl Iterator<Item = Wanted<'a>>,
    last: Option<(Duration, bool)>,
) -> Option<String> {
    let rank = |w: &Wanted| match (w.has_picture, w.failures) {
        (false, None) => 0,
        (false, Some(_)) => 1,
        (true, _) => 2,
    };
    let rested = |w: &Wanted| {
        last.is_none_or(|(ago, ok)| match (rank(w), ok) {
            (0, _) => true,
            (2, false) => ago >= PAUSE,
            _ => ago >= GAP,
        })
    };
    wanted
        .filter(|w| w.failures.is_none_or(|(n, ago)| ago >= wait(n)) && rested(w))
        .min_by_key(|w| (rank(w), w.failures.map_or(0, |(n, _)| n)))
        .map(|w| w.handle.to_string())
}

/// The wait after `n` failures in a row (1 = the first).
fn wait(n: usize) -> Duration {
    RETRY[n.clamp(1, RETRY.len()) - 1]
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
    fn retries_get_slower() {
        assert_eq!(wait(1), Duration::from_secs(3));
        assert_eq!(wait(2), Duration::from_secs(30));
        assert_eq!(wait(99), Duration::from_secs(6 * 3600));
    }

    #[test]
    fn a_new_channel_goes_first() {
        let s = Duration::from_secs;
        let w = |handle, has_picture, failures| Wanted {
            handle,
            has_picture,
            failures,
        };
        let pick = |v: Vec<Wanted>, last| next(v.into_iter(), last);
        let all = || {
            vec![
                w("old", true, None),
                w("failed", false, Some((1, s(40)))),
                w("new", false, None),
            ]
        };
        assert_eq!(pick(all(), None).as_deref(), Some("new"));
        assert_eq!(pick(all(), Some((s(0), false))).as_deref(), Some("new"));
        // The others leave time between profile pages, old pictures most after an empty one.
        let rest = || all().into_iter().take(2).collect::<Vec<_>>();
        assert_eq!(pick(rest(), Some((s(19), true))), None);
        assert_eq!(
            pick(rest(), Some((s(21), false))).as_deref(),
            Some("failed")
        );
        let old = || vec![w("old", true, None), w("failed", false, Some((2, s(10))))];
        assert_eq!(pick(old(), Some((s(21), false))), None);
        assert_eq!(pick(old(), Some((s(21), true))).as_deref(), Some("old"));
    }

    #[test]
    fn the_picture_in_an_embed_page() {
        let page = |user: Value| {
            let d = json!({"source": {"data": {"/embed/@shop.one": {"userInfo": user}}}});
            format!(
                "<p></p><script id=\"__FRONTITY_CONNECT_STATE__\" type=\"application/json\">{d}</script><i>"
            )
        };
        let url = "https://p16-common-sign.tiktokcdn.com/a.webp";
        let ok = page(json!({"uniqueId": "Shop.One", "avatarThumbUrl": url}));
        assert_eq!(embed_picture(&ok, "shop.one").unwrap().as_str(), url);
        assert!(embed_picture(&ok, "another").is_none());
        // Can't be embedded; a picture from elsewhere; another page.
        assert!(embed_picture(&page(json!({"uniqueId": "shop.one"})), "shop.one").is_none());
        let odd = page(json!({"uniqueId": "shop.one", "avatarThumbUrl": "https://example.com/a"}));
        assert!(embed_picture(&odd, "shop.one").is_none());
        assert!(embed_picture("<html></html>", "shop.one").is_none());
    }

    #[test]
    fn an_empty_page_is_told_from_a_check() {
        let page = |data, check, ready: &str| {
            serde_json::from_value::<PageState>(
                json!({"data": data, "check": check, "ready": ready, "title": "", "imgs": 0}),
            )
            .unwrap()
            .is_blank()
        };
        assert!(page(false, false, "complete"));
        assert!(!page(false, false, "loading"));
        assert!(!page(true, false, "complete"));
        assert!(!page(false, true, "complete"));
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
