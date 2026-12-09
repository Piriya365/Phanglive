//! Live monitor (port of `electron/monitor.js` + `openMonitor` in main.js): watch the screens of
//! the lives the shared reply account answers in, through that account's own profile (so TikTok
//! shows the live without asking to sign in).
//!   - one channel: its TikTok live page in its own window (with sound);
//!   - the wall: every chosen channel side by side in one window (muted; "ฟังเสียง" per tile).
//!
//! Viewing only: nothing is typed or sent from these windows, and they get no IPC access.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::window::{Color, WindowBuilder};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Rect, Webview, WebviewUrl,
    WebviewWindowBuilder, Window, WindowEvent,
};
use url::Url;

use crate::app::{Shell, lock};
use crate::scripts::{self, TILE_HEAD};
use crate::{ids, scripts::TILE_CMD_HOST};

/// monitor.js: at most 16 tiles.
pub const MAX_TILES: usize = 16;

/// One entry of `GET /api/reply-hub` → `monitor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub name: String,
    pub handle: String,
}

pub fn channels(hub: &Value) -> Vec<Channel> {
    hub.get("monitor")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| Channel {
                    name: c
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    handle: c
                        .get("handle")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The profile key: the shared account (if it is a valid account id), else `monitor`.
pub fn profile_key(hub: &Value) -> Option<String> {
    hub.get("accountId")
        .and_then(Value::as_str)
        .filter(|a| ids::is_account_id(a))
        .map(str::to_string)
}

/// Where one tile goes (logical px), monitor.js `layout`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub head_height: f64,
    pub page_y: f64,
    pub page_height: f64,
    pub zoom: f64,
}

/// monitor.js `layout`: 1 / 2×2 / 3×3 / 4 columns, a 30 px header over each page, small tiles
/// zoomed out so the video still fits.
pub fn grid(n: usize, w: f64, h: f64) -> Vec<TileRect> {
    let cols = match n {
        0 | 1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        _ => 4,
    };
    let rows = n.div_ceil(cols).max(1);
    let tw = (w / cols as f64).floor();
    let th = (h / rows as f64).floor();
    let zoom = (tw / 1100.0).clamp(0.4, 1.0);
    (0..n)
        .map(|i| {
            let x = (i % cols) as f64 * tw;
            let y = (i / cols) as f64 * th;
            TileRect {
                x,
                y,
                width: (tw - 2.0).max(1.0),
                head_height: TILE_HEAD,
                page_y: y + TILE_HEAD,
                page_height: (th - TILE_HEAD - 2.0).max(1.0),
                zoom,
            }
        })
        .collect()
}

pub struct Tile {
    pub handle: String,
    pub name: String,
    pub sound: bool,
    pub head: Webview,
    pub page: Webview,
}

pub struct Wall {
    pub id: u64,
    pub window: Window,
    pub tiles: Vec<Tile>,
}

fn guarded(url: &Url) -> bool {
    // Stay on TikTok (its own live pages / sign-in hops); anything else is refused.
    ids::is_tiktok_url(url)
}

/// main.js `openMonitor(handle)`; `None` opens the wall.
pub async fn open_monitor(app: &AppHandle, shell: &Arc<Shell>, handle: Option<String>) -> Value {
    let Ok(hub) = shell.api.get("/api/reply-hub").await else {
        return json!({"ok": false, "error": "อ่านรายการช่องไม่ได้"});
    };
    let list = channels(&hub);
    let acct = profile_key(&hub);
    let key = acct.clone().unwrap_or_else(|| "monitor".to_string());
    let proxy = match &acct {
        Some(a) => crate::login::proxy_for(shell, a).await,
        None => None,
    };
    let Some(handle) = handle else {
        return open_wall(app, shell, &list, &key, proxy);
    };
    let Some(ch) = list.iter().find(|c| c.handle.eq_ignore_ascii_case(&handle)) else {
        return json!({"ok": false, "error": "ช่องนี้ไม่ได้อยู่ในรายการที่บัญชีกลางตอบ"});
    };
    open_one(app, ch, &key, proxy)
}

/// monitor.js `openOne`.
fn open_one(app: &AppHandle, ch: &Channel, key: &str, proxy: Option<Url>) -> Value {
    let (Some(label), Some(url)) = (ids::monitor_label(&ch.handle), ids::live_url(&ch.handle))
    else {
        return json!({"ok": false, "error": "ช่องนี้ยังไม่มีชื่อ @ บน TikTok"});
    };
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.show();
        let _ = w.set_focus();
        return json!({"ok": true});
    }
    let title = format!(
        "จอไลฟ์ — {}@{}",
        if ch.name.is_empty() {
            String::new()
        } else {
            format!("{} ", ch.name)
        },
        ch.handle
    );
    let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title(title)
        .inner_size(1100.0, 760.0)
        .profile_identifier(ids::profile_id(key))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_navigation(guarded);
    if let Some(p) = proxy {
        b = b.proxy_url(p);
    }
    match b.build() {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    }
}

/// monitor.js `openWall`.
fn open_wall(
    app: &AppHandle,
    shell: &Arc<Shell>,
    list: &[Channel],
    key: &str,
    proxy: Option<Url>,
) -> Value {
    let list: Vec<&Channel> = list
        .iter()
        .filter(|c| ids::is_handle(&c.handle))
        .take(MAX_TILES)
        .collect();
    if list.is_empty() {
        return json!({"ok": false, "error": "ยังไม่มีช่องที่รู้ชื่อ @ บน TikTok ให้ดู"});
    }
    if let Some(old) = lock(&shell.wall).take() {
        let _ = old.window.destroy();
    }
    let id = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let window = match WindowBuilder::new(app, format!("wall-{id}"))
        .title(format!("จอมอนิเตอร์รวม — {} ช่อง", list.len()))
        .inner_size(1280.0, 820.0)
        .background_color(Color(0x0b, 0x10, 0x20, 0xff))
        .build()
    {
        Ok(w) => w,
        Err(e) => return json!({"ok": false, "error": e.to_string()}),
    };
    let (w, h) = logical_size(&window).unwrap_or((1280.0, 820.0));
    let rects = grid(list.len(), w, h);
    let mut tiles = Vec::new();
    for (i, (c, r)) in list.iter().zip(rects).enumerate() {
        let Some(url) = ids::live_url(&c.handle) else {
            continue;
        };
        let mut page =
            WebviewBuilder::new(format!("wall-{id}-page-{i}"), WebviewUrl::External(url))
                .profile_identifier(ids::profile_id(key))
                .initialization_script(scripts::MUTE_JS)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_navigation(guarded);
        if let Some(p) = proxy.clone() {
            page = page.proxy_url(p);
        }
        let head_url = scripts::tile_head_url(i, &c.name, &c.handle, false);
        let Ok(head_url) = Url::parse(&head_url) else {
            continue;
        };
        let head = {
            let app = app.clone();
            let shell = Arc::clone(shell);
            WebviewBuilder::new(
                format!("wall-{id}-head-{i}"),
                WebviewUrl::External(head_url),
            )
            .on_navigation(move |url| {
                if url.scheme() == "data" {
                    return true;
                }
                if url.host_str() == Some(TILE_CMD_HOST) {
                    let cmd = url.path().trim_start_matches('/').to_string();
                    let idx = url
                        .query_pairs()
                        .find(|(k, _)| k == "i")
                        .and_then(|(_, v)| v.parse::<usize>().ok());
                    if let Some(idx) = idx {
                        let app = app.clone();
                        let shell = Arc::clone(&shell);
                        tauri::async_runtime::spawn(async move {
                            tile_command(&app, &shell, id, idx, &cmd).await
                        });
                    }
                }
                false
            })
        };
        let page = match window.add_child(
            page,
            LogicalPosition::new(r.x, r.page_y),
            LogicalSize::new(r.width, r.page_height),
        ) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("wall tile {i}: {e}");
                continue;
            }
        };
        let head = match window.add_child(
            head,
            LogicalPosition::new(r.x, r.y),
            LogicalSize::new(r.width, r.head_height),
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("wall head {i}: {e}");
                let _ = page.close();
                continue;
            }
        };
        let _ = page.set_zoom(r.zoom);
        {
            let p = page.clone();
            tauri::async_runtime::spawn(async move {
                let _ = phang_native::set_muted(&p, true).await;
            });
        }
        tiles.push(Tile {
            handle: c.handle.clone(),
            name: c.name.clone(),
            sound: false,
            head,
            page,
        });
    }
    let count = tiles.len();
    {
        let shell = Arc::clone(shell);
        window.on_window_event(move |ev| match ev {
            WindowEvent::Resized(size) => {
                let views: Option<(f64, Vec<(Webview, Webview)>)> =
                    lock(&shell.wall).as_ref().filter(|w| w.id == id).map(|w| {
                        (
                            w.window.scale_factor().unwrap_or(1.0),
                            w.tiles
                                .iter()
                                .map(|t| (t.head.clone(), t.page.clone()))
                                .collect(),
                        )
                    });
                if let Some((scale, views)) = views {
                    let l = size.to_logical::<f64>(scale);
                    place(&views, l.width, l.height);
                }
            }
            WindowEvent::Destroyed => {
                let mut wall = lock(&shell.wall);
                if wall.as_ref().is_some_and(|w| w.id == id) {
                    *wall = None;
                }
            }
            _ => {}
        });
    }
    *lock(&shell.wall) = Some(Wall { id, window, tiles });
    json!({"ok": true, "count": count})
}

fn logical_size(w: &Window) -> Option<(f64, f64)> {
    let s = w.inner_size().ok()?;
    let l = s.to_logical::<f64>(w.scale_factor().ok()?);
    Some((l.width, l.height))
}

fn place(views: &[(Webview, Webview)], w: f64, h: f64) {
    for ((head, page), r) in views.iter().zip(grid(views.len(), w, h)) {
        let _ = head.set_bounds(Rect {
            position: LogicalPosition::new(r.x, r.y).into(),
            size: LogicalSize::new(r.width, r.head_height).into(),
        });
        let _ = page.set_bounds(Rect {
            position: LogicalPosition::new(r.x, r.page_y).into(),
            size: LogicalSize::new(r.width, r.page_height).into(),
        });
        let _ = page.set_zoom(r.zoom);
    }
}

/// A tile header link: `sound` toggles that tile's sound, `reload` reloads its page.
async fn tile_command(_app: &AppHandle, shell: &Shell, wall_id: u64, idx: usize, cmd: &str) {
    let picked = {
        let mut wall = lock(&shell.wall);
        let Some(w) = wall.as_mut().filter(|w| w.id == wall_id) else {
            return;
        };
        let Some(t) = w.tiles.get_mut(idx) else {
            return;
        };
        if cmd == "sound" {
            t.sound = !t.sound;
        }
        (
            t.head.clone(),
            t.page.clone(),
            t.sound,
            t.name.clone(),
            t.handle.clone(),
        )
    };
    let (head, page, sound, name, handle) = picked;
    match cmd {
        "sound" => {
            let _ = page.eval(format!(
                "window.__phangSetMuted&&window.__phangSetMuted({})",
                !sound
            ));
            let _ = phang_native::set_muted(&page, !sound).await;
        }
        "reload" => {
            if let Some(u) = ids::live_url(&handle) {
                let _ = page.navigate(u);
            }
        }
        _ => return,
    }
    if let Ok(u) = Url::parse(&scripts::tile_head_url(idx, &name, &handle, sound)) {
        let _ = head.navigate(u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_matches_monitor_js() {
        let one = grid(1, 1280.0, 820.0);
        assert_eq!(one.len(), 1);
        assert_eq!(
            one[0],
            TileRect {
                x: 0.0,
                y: 0.0,
                width: 1278.0,
                head_height: 30.0,
                page_y: 30.0,
                page_height: 788.0,
                zoom: 1.0
            }
        );

        let four = grid(4, 1280.0, 820.0);
        assert_eq!(four[3].x, 640.0);
        assert_eq!(four[3].y, 410.0);
        assert_eq!(four[3].width, 638.0);
        assert!((four[0].zoom - 640.0 / 1100.0).abs() < 1e-9);

        let nine = grid(9, 1280.0, 820.0);
        assert_eq!(nine[8].x, 2.0 * 426.0);
        assert_eq!(nine[8].y, 2.0 * 273.0);

        let sixteen = grid(16, 1280.0, 820.0);
        assert_eq!(sixteen[15].x, 3.0 * 320.0);
        assert_eq!(sixteen[15].zoom, 0.4f64.max(320.0 / 1100.0));
        assert!(grid(0, 100.0, 100.0).is_empty());
    }

    #[test]
    fn reads_reply_hub() {
        let hub = json!({"accountId": "0123456789abcdef01234567", "monitor": [
            {"id": "a", "name": "ร้าน", "handle": "shop", "external": false, "live": true},
            {"id": "b", "handle": "x.y"}
        ]});
        assert_eq!(
            channels(&hub),
            vec![
                Channel {
                    name: "ร้าน".into(),
                    handle: "shop".into()
                },
                Channel {
                    name: String::new(),
                    handle: "x.y".into()
                },
            ]
        );
        assert_eq!(
            profile_key(&hub).as_deref(),
            Some("0123456789abcdef01234567")
        );
        assert_eq!(profile_key(&json!({"accountId": ""})), None);
        assert!(channels(&json!({})).is_empty());
    }
}
