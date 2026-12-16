//! Live monitor panel (port of `electron/monitor.js` + `openMonitor` in main.js): watch the screens
//! of the lives the shared reply account answers in, through that account's own profile (so TikTok
//! shows the live without asking to sign in). The lives show in a panel docked on the right of the
//! main window, next to the UI (which keeps working: send comments while watching):
//!   - one channel: its TikTok live page fills the panel (with sound);
//!   - the wall: every chosen channel in a grid inside the panel (muted; "ฟังเสียง" per tile).
//!
//! The panel is a set of child webviews of the main window: a header strip (`data:` page: title,
//! sound/reload, "✕ ปิดแผง"), then the live page(s). Opening again replaces the content; closing
//! destroys them and gives the UI the whole window. Viewing only: nothing is typed or sent from
//! these pages, and they get no IPC access (the `main-ui` capability is for the UI webview's label
//! and origin only).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Webview, WebviewUrl, Window};
use url::Url;

use crate::app::{MAIN_LABEL, Shell, lock};
use crate::ids;
use crate::scripts::{self, PANEL_BAR, TILE_CMD_HOST, TILE_HEAD};

/// monitor.js: at most 16 tiles.
pub const MAX_TILES: usize = 16;
/// Default panel width: this share of the window…
pub const PANEL_FRACTION: f64 = 0.4;
/// Share of the window the panel gets after "⇔" (the UI still keeps [`UI_MIN`]).
pub const PANEL_WIDE_FRACTION: f64 = 0.6;
/// Zoom limits for the "−"/"+" links, and their step.
pub const ZOOM_MIN: f64 = 0.3;
pub const ZOOM_MAX: f64 = 1.5;
pub const ZOOM_STEP: f64 = 0.1;
/// …but at least this wide (logical px)…
pub const PANEL_MIN: f64 = 360.0;
/// …while the UI keeps at least this much.
pub const UI_MIN: f64 = 560.0;
/// The wall uses two columns once the panel is this wide (each column ≥ 260 px).
pub const TWO_COLUMNS_MIN: f64 = 520.0;
/// Space between wall tiles.
const GAP: f64 = 2.0;

/// One entry of `GET /api/reply-hub` → `monitor` (the channels the assistant joins) or `known`
/// (every channel of the seller).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub name: String,
    pub handle: String,
}

pub fn channels(hub: &Value, list: &str) -> Vec<Channel> {
    hub.get(list)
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

// ---------------------------------------------------------------------------------------------
// Layout (pure, logical px)

/// A rectangle in the main window's content area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn overlaps(&self, o: &Area) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    fn rect(&self) -> tauri::Rect {
        tauri::Rect {
            position: LogicalPosition::new(self.x, self.y).into(),
            size: LogicalSize::new(self.width, self.height).into(),
        }
    }
}

/// `(ui width, panel width)` for a window `width` wide: the panel gets 40 %, at least
/// [`PANEL_MIN`], while the UI keeps at least [`UI_MIN`]. A window too narrow for both shares the
/// width in proportion to the two minimums.
pub fn split(width: f64) -> (f64, f64) {
    split_frac(width, PANEL_FRACTION)
}

/// [`split`] with the panel taking `frac` of the window instead of 40 %.
pub fn split_frac(width: f64, frac: f64) -> (f64, f64) {
    let w = width.max(0.0).floor();
    let panel = if w >= PANEL_MIN + UI_MIN {
        (w * frac).floor().clamp(PANEL_MIN, w - UI_MIN)
    } else {
        (w * PANEL_MIN / (PANEL_MIN + UI_MIN)).floor()
    };
    (w - panel, panel)
}

/// Base zoom of a wall tile `width` wide: small tiles are zoomed out a little so TikTok's page
/// still fits, but far less than Electron's `width/1100` (which made the panel unreadable). A
/// single channel uses 1.0 and lets TikTok's own narrow layout fit the panel.
pub fn zoom_for(width: f64) -> f64 {
    (width / 800.0).clamp(0.5, 1.0)
}

/// The seller's panel settings for this run: wide panel ("⇔") and the "−"/"+" zoom factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub wide: bool,
    pub zoom: f64,
}

impl View {
    pub const DEFAULT: View = View {
        wide: false,
        zoom: 1.0,
    };

    /// Apply a header link (`zoomin`, `zoomout`, `wide`); false if `cmd` isn't one of them.
    pub fn apply(&mut self, cmd: &str) -> bool {
        match cmd {
            "zoomin" => self.zoom = ((self.zoom + ZOOM_STEP) * 10.0).round() / 10.0,
            "zoomout" => self.zoom = ((self.zoom - ZOOM_STEP) * 10.0).round() / 10.0,
            "wide" => self.wide = !self.wide,
            _ => return false,
        }
        self.zoom = self.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        true
    }
}

static VIEW: std::sync::Mutex<View> = std::sync::Mutex::new(View::DEFAULT);

/// Title bar height to keep clear at the top (macOS lays child webviews out from the top of the
/// frame), as f64 bits; measured by [`measure_top_inset`].
static TOP_INSET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The panel strip's controls as the seller last set them.
fn controls() -> scripts::PanelControls {
    let v = view();
    scripts::PanelControls {
        zoom_percent: (v.zoom * 100.0).round() as u32,
        wide: v.wide,
    }
}

pub fn top_inset() -> f64 {
    f64::from_bits(TOP_INSET.load(std::sync::atomic::Ordering::Relaxed))
}

/// Measure the title bar inset through the UI webview and lay out again if it changed (at start,
/// and after resizes such as entering or leaving full screen, where it changes).
pub async fn measure_top_inset(app: &AppHandle, shell: &Shell) {
    let Some(ui) = app.get_webview(MAIN_LABEL) else {
        return;
    };
    if let Ok(v) = phang_native::content_top_inset(&ui).await {
        let old = TOP_INSET.swap(v.to_bits(), std::sync::atomic::Ordering::Relaxed);
        if f64::from_bits(old) != v {
            relayout(app, shell);
        }
    }
}

/// The UI alone, below the title bar inset.
pub fn placed_full(width: f64, height: f64) -> Area {
    let dy = top_inset();
    let mut a = full(width, (height - dy).max(1.0));
    a.y = dy;
    a
}

/// [`layout_with`] for the window's usable area: below the title bar inset.
pub fn placed(width: f64, height: f64, mode: Mode, n: usize) -> Layout {
    let dy = top_inset();
    let mut l = layout_with(width, (height - dy).max(1.0), mode, n, view());
    l.ui.y += dy;
    l.bar.y += dy;
    for t in &mut l.tiles {
        if let Some(h) = t.head.as_mut() {
            h.y += dy;
        }
        t.page.y += dy;
    }
    l
}

pub fn view() -> View {
    *VIEW.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One channel; the panel's header strip carries its sound/reload links.
    Single,
    /// Several channels, each tile with its own header strip.
    Wall,
}

/// Where one live page (and, on the wall, its header) goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileArea {
    pub head: Option<Area>,
    pub page: Area,
    pub zoom: f64,
}

/// The main window with the panel open.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub ui: Area,
    pub bar: Area,
    pub tiles: Vec<TileArea>,
}

/// The UI alone (no panel).
pub fn full(width: f64, height: f64) -> Area {
    Area {
        x: 0.0,
        y: 0.0,
        width: width.max(1.0),
        height: height.max(1.0),
    }
}

pub fn layout(width: f64, height: f64, mode: Mode, n: usize) -> Layout {
    layout_with(width, height, mode, n, View::DEFAULT)
}

/// [`layout`] with the seller's panel settings.
pub fn layout_with(width: f64, height: f64, mode: Mode, n: usize, v: View) -> Layout {
    let h = height.max(0.0).floor();
    let frac = if v.wide {
        PANEL_WIDE_FRACTION
    } else {
        PANEL_FRACTION
    };
    let (ui_w, panel_w) = split_frac(width, frac);
    let bar_h = PANEL_BAR.min(h);
    let body = Area {
        x: ui_w,
        y: bar_h,
        width: panel_w,
        height: h - bar_h,
    };
    let tiles = match mode {
        Mode::Single => vec![TileArea {
            head: None,
            page: Area {
                width: body.width.max(1.0),
                height: body.height.max(1.0),
                ..body
            },
            zoom: 1.0,
        }],
        Mode::Wall => grid(body, n),
    };
    let tiles = tiles
        .into_iter()
        .map(|t| TileArea {
            zoom: (t.zoom * v.zoom).clamp(ZOOM_MIN, ZOOM_MAX),
            ..t
        })
        .collect();
    Layout {
        ui: Area {
            x: 0.0,
            y: 0.0,
            width: ui_w.max(1.0),
            height: h.max(1.0),
        },
        bar: Area {
            x: ui_w,
            y: 0.0,
            width: panel_w.max(1.0),
            height: bar_h.max(1.0),
        },
        tiles,
    }
}

/// The wall inside `area`: one column, or two once the panel is [`TWO_COLUMNS_MIN`] wide; a
/// [`TILE_HEAD`] header over each page; pages zoomed like monitor.js.
pub fn grid(area: Area, n: usize) -> Vec<TileArea> {
    let cols = if n >= 2 && area.width >= TWO_COLUMNS_MIN {
        2
    } else {
        1
    };
    let rows = n.div_ceil(cols).max(1);
    let tw = (area.width / cols as f64).floor();
    let th = (area.height / rows as f64).floor();
    let width = (tw - if cols > 1 { GAP } else { 0.0 }).max(1.0);
    let zoom = zoom_for(width);
    (0..n)
        .map(|i| {
            let x = area.x + (i % cols) as f64 * tw;
            let y = area.y + (i / cols) as f64 * th;
            let head_h = TILE_HEAD.min(th).max(1.0);
            TileArea {
                head: Some(Area {
                    x,
                    y,
                    width,
                    height: head_h,
                }),
                page: Area {
                    x,
                    y: y + head_h,
                    width,
                    height: (th - head_h - GAP).max(1.0),
                },
                zoom,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The panel

pub struct Tile {
    pub handle: String,
    pub name: String,
    pub sound: bool,
    /// Wall tiles only; a single channel's links are in the panel bar.
    pub head: Option<Webview>,
    pub page: Webview,
}

pub struct Panel {
    pub id: u64,
    pub mode: Mode,
    pub bar: Webview,
    pub tiles: Vec<Tile>,
}

impl Panel {
    pub fn webviews(&self) -> Vec<Webview> {
        let mut v = vec![self.bar.clone()];
        for t in &self.tiles {
            v.extend(t.head.clone());
            v.push(t.page.clone());
        }
        v
    }

    fn close(&self) {
        for w in self.webviews() {
            let _ = w.close();
        }
    }
}

/// Whose browser profile (and proxy) the live pages use.
pub struct Profile {
    pub key: String,
    pub proxy: Option<Url>,
}

/// Where a channel's page is: its TikTok live page. Only while the self-test runs
/// (`Shell::panel_test_page`), a local test page `?h=<handle>` instead.
fn page_url(shell: &Shell, handle: &str) -> Option<Url> {
    match &shell.panel_test_page {
        Some(base) => {
            let mut u = base.clone();
            u.query_pairs_mut().clear().append_pair("h", handle);
            Some(u)
        }
        None => ids::live_url(handle),
    }
}

/// Live pages stay on TikTok (its own live pages / sign-in hops); anything else is refused.
fn page_allowed(test_page: Option<&Url>, url: &Url) -> bool {
    ids::is_tiktok_url(url) || test_page.is_some_and(|t| t.origin() == url.origin())
}

/// main.js `openMonitor(handle)`; `None` opens the wall.
pub async fn open_monitor(app: &AppHandle, shell: &Arc<Shell>, handle: Option<String>) -> Value {
    let Ok(hub) = shell.api.get("/api/reply-hub").await else {
        return json!({"ok": false, "error": "อ่านรายการช่องไม่ได้"});
    };
    let acct = profile_key(&hub);
    let profile = Profile {
        key: acct.clone().unwrap_or_else(|| "monitor".to_string()),
        proxy: match &acct {
            Some(a) => crate::login::proxy_for(shell, a).await,
            None => None,
        },
    };
    let Some(handle) = handle else {
        // monitor.js `openWall`.
        let list: Vec<Channel> = channels(&hub, "monitor")
            .into_iter()
            .filter(|c| ids::is_handle(&c.handle))
            .take(MAX_TILES)
            .collect();
        if list.is_empty() {
            return json!({"ok": false, "error": "ยังไม่มีช่องที่รู้ชื่อ @ บน TikTok ให้ดู"});
        }
        return match show(app, shell, Mode::Wall, &list, &profile) {
            Ok(count) => json!({"ok": true, "count": count}),
            Err(e) => json!({"ok": false, "error": e}),
        };
    };
    let list = channels(&hub, "known");
    let Some(ch) = list.iter().find(|c| c.handle.eq_ignore_ascii_case(&handle)) else {
        return json!({"ok": false, "error": "ไม่พบช่องนี้ในรายการช่องของคุณ"});
    };
    // monitor.js `openOne`.
    if !ids::is_handle(&ch.handle) {
        return json!({"ok": false, "error": "ช่องนี้ยังไม่มีชื่อ @ บน TikTok"});
    }
    match show(app, shell, Mode::Single, std::slice::from_ref(ch), &profile) {
        Ok(_) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

pub fn logical_size(w: &Window) -> Option<(f64, f64)> {
    let s = w.inner_size().ok()?;
    let l = s.to_logical::<f64>(w.scale_factor().ok()?);
    Some((l.width, l.height))
}

fn bar_url(mode: Mode, tiles: &[Tile]) -> String {
    match (mode, tiles.first()) {
        (Mode::Single, Some(t)) => {
            scripts::panel_bar_single_url(&t.name, &t.handle, t.sound, controls())
        }
        _ => scripts::panel_bar_wall_url(tiles.len(), controls()),
    }
}

/// A header strip webview: shows its `data:` page; its links (`https://tile.invalid/…`) become
/// panel commands and never load.
fn strip_builder(
    app: &AppHandle,
    shell: &Arc<Shell>,
    label: String,
    url: &str,
    panel_id: u64,
) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let url = Url::parse(url).map_err(|e| e.to_string())?;
    let app = app.clone();
    let shell2 = Arc::clone(shell);
    Ok(WebviewBuilder::new(label, WebviewUrl::External(url))
        .focused(false)
        .incognito(shell.panel_test_page.is_some())
        .on_new_window(|_, _| NewWindowResponse::Deny)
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
                let app = app.clone();
                let shell = Arc::clone(&shell2);
                tauri::async_runtime::spawn(async move {
                    panel_command(&app, &shell, panel_id, &cmd, idx).await
                });
            }
            false
        }))
}

/// Open the panel (or replace what it shows) with `list` (already checked: valid handles, at most
/// [`MAX_TILES`]). Returns how many live pages it shows.
pub fn show(
    app: &AppHandle,
    shell: &Arc<Shell>,
    mode: Mode,
    list: &[Channel],
    profile: &Profile,
) -> Result<usize, String> {
    let window = app
        .get_window(MAIN_LABEL)
        .ok_or("ไม่พบหน้าต่างหลัก".to_string())?;
    let (w, h) = logical_size(&window).ok_or("อ่านขนาดหน้าต่างไม่ได้".to_string())?;
    if let [c] = list
        && mode == Mode::Single
        && lock(&shell.panel).as_ref().is_some_and(|p| {
            p.mode == Mode::Single
                && p.tiles
                    .iter()
                    .all(|t| t.handle.eq_ignore_ascii_case(&c.handle))
        })
    {
        // Already showing this channel (its window used to just come to the front): keep it.
        return Ok(1);
    }
    let id = shell.next_label.fetch_add(1, Ordering::SeqCst);
    let lay = placed(w, h, mode, list.len());
    let test_page = shell.panel_test_page.clone();
    // One channel plays with sound (like its own window did); the wall starts muted.
    let sound = mode == Mode::Single;

    let mut tiles: Vec<Tile> = Vec::new();
    for (i, (c, r)) in list.iter().zip(&lay.tiles).enumerate() {
        let Some(url) = page_url(shell, &c.handle) else {
            continue;
        };
        let guard_page = test_page.clone();
        let mut page =
            WebviewBuilder::new(format!("panel-{id}-page-{i}"), WebviewUrl::External(url))
                .focused(false)
                .initialization_script(scripts::MUTE_JS)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_navigation(move |u| page_allowed(guard_page.as_ref(), u));
        if sound {
            // MUTE_JS starts muted; a single channel starts with sound, so turn it off again
            // before the page's own scripts run (the setter then leaves TikTok's own choice alone).
            page =
                page.initialization_script("window.__phangSetMuted&&window.__phangSetMuted(false)");
        }
        if test_page.is_some() {
            // Self-test: nothing on disk, no account profile, no proxy.
            page = page.incognito(true);
        } else {
            page = page.profile_identifier(ids::profile_id(&profile.key));
            if let Some(p) = profile.proxy.clone() {
                page = page.proxy_url(p);
            }
        }
        let page = match window.add_child(
            page,
            LogicalPosition::new(r.page.x, r.page.y),
            LogicalSize::new(r.page.width, r.page.height),
        ) {
            Ok(p) => p,
            Err(e) => return fail(&tiles, e.to_string()),
        };
        let head = match (mode, r.head) {
            (Mode::Wall, Some(hr)) => {
                let b = match strip_builder(
                    app,
                    shell,
                    format!("panel-{id}-head-{i}"),
                    &scripts::tile_head_url(i, &c.name, &c.handle, sound),
                    id,
                ) {
                    Ok(b) => b,
                    Err(e) => {
                        let _ = page.close();
                        return fail(&tiles, e);
                    }
                };
                match window.add_child(
                    b,
                    LogicalPosition::new(hr.x, hr.y),
                    LogicalSize::new(hr.width, hr.height),
                ) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        let _ = page.close();
                        return fail(&tiles, e.to_string());
                    }
                }
            }
            _ => None,
        };
        let _ = page.set_zoom(r.zoom);
        if !sound {
            let p = page.clone();
            tauri::async_runtime::spawn(async move {
                let _ = phang_native::set_muted(&p, true).await;
            });
        }
        tiles.push(Tile {
            handle: c.handle.clone(),
            name: c.name.clone(),
            sound,
            head,
            page,
        });
    }
    if tiles.is_empty() {
        return Err("ยังไม่มีช่องที่รู้ชื่อ @ บน TikTok ให้ดู".to_string());
    }
    let bar = strip_builder(
        app,
        shell,
        format!("panel-{id}-bar"),
        &bar_url(mode, &tiles),
        id,
    )
    .and_then(|b| {
        window
            .add_child(
                b,
                LogicalPosition::new(lay.bar.x, lay.bar.y),
                LogicalSize::new(lay.bar.width, lay.bar.height),
            )
            .map_err(|e| e.to_string())
    });
    let bar = match bar {
        Ok(b) => b,
        Err(e) => return fail(&tiles, e),
    };
    let count = tiles.len();
    let old = lock(&shell.panel).replace(Panel {
        id,
        mode,
        bar,
        tiles,
    });
    if let Some(old) = old {
        old.close();
    }
    relayout(app, shell);
    Ok(count)
}

/// Building a panel failed half-way: drop what was built.
fn fail(tiles: &[Tile], e: String) -> Result<usize, String> {
    for t in tiles {
        if let Some(h) = &t.head {
            let _ = h.close();
        }
        let _ = t.page.close();
    }
    Err(e)
}

/// Close the panel `id` (if it is still the open one); the UI gets the whole window back.
fn close_panel(app: &AppHandle, shell: &Shell, id: u64) {
    let old = {
        let mut p = lock(&shell.panel);
        if p.as_ref().is_some_and(|p| p.id == id) {
            p.take()
        } else {
            None
        }
    };
    if let Some(old) = old {
        old.close();
        relayout(app, shell);
    }
}

/// Lay the UI and the panel out again for the main window's current size.
pub fn relayout(app: &AppHandle, shell: &Shell) {
    if let Some((w, h)) = app.get_window(MAIN_LABEL).and_then(|w| logical_size(&w)) {
        place(app, shell, w, h);
    }
}

/// Lay the UI and the panel out for a `w`×`h` (logical) main window.
pub fn place(app: &AppHandle, shell: &Shell, w: f64, h: f64) {
    type Views = (Mode, Webview, Vec<(Option<Webview>, Webview)>);
    let views: Option<Views> = lock(&shell.panel).as_ref().map(|p| {
        (
            p.mode,
            p.bar.clone(),
            p.tiles
                .iter()
                .map(|t| (t.head.clone(), t.page.clone()))
                .collect(),
        )
    });
    let ui = app.get_webview(MAIN_LABEL);
    let Some((mode, bar, tiles)) = views else {
        if let Some(ui) = ui {
            let _ = ui.set_bounds(placed_full(w, h).rect());
        }
        return;
    };
    let lay = placed(w, h, mode, tiles.len());
    if let Some(ui) = ui {
        let _ = ui.set_bounds(lay.ui.rect());
    }
    let _ = bar.set_bounds(lay.bar.rect());
    for ((head, page), r) in tiles.iter().zip(&lay.tiles) {
        if let (Some(head), Some(hr)) = (head, r.head) {
            let _ = head.set_bounds(hr.rect());
        }
        let _ = page.set_bounds(r.page.rect());
        let _ = page.set_zoom(r.zoom);
    }
}

/// A header strip link: `close` closes the panel, `sound` toggles a tile's sound, `reload` reloads
/// its page (which also puts its sound back to how the panel opened it).
async fn panel_command(
    app: &AppHandle,
    shell: &Shell,
    panel_id: u64,
    cmd: &str,
    idx: Option<usize>,
) {
    if cmd == "close" {
        close_panel(app, shell, panel_id);
        return;
    }
    if VIEW.lock().unwrap_or_else(|e| e.into_inner()).apply(cmd) {
        relayout(app, shell);
        let bar = lock(&shell.panel)
            .as_ref()
            .filter(|p| p.id == panel_id)
            .map(|p| (p.bar.clone(), bar_url(p.mode, &p.tiles)));
        if let Some((bar, u)) = bar
            && let Ok(u) = Url::parse(&u)
        {
            let _ = bar.navigate(u);
        }
        return;
    }
    let Some(idx) = idx else {
        return;
    };
    let picked = {
        let mut panel = lock(&shell.panel);
        panel.as_mut().filter(|p| p.id == panel_id).and_then(|p| {
            let initial = p.mode == Mode::Single;
            let t = p.tiles.get_mut(idx)?;
            match cmd {
                "sound" => t.sound = !t.sound,
                "reload" => t.sound = initial,
                _ => return None,
            }
            let t = &p.tiles[idx];
            let (strip, url) = match &t.head {
                Some(head) => (
                    head.clone(),
                    scripts::tile_head_url(idx, &t.name, &t.handle, t.sound),
                ),
                None => (p.bar.clone(), bar_url(p.mode, &p.tiles)),
            };
            Some((strip, url, t.page.clone(), t.sound, t.handle.clone()))
        })
    };
    let Some((strip, strip_url, page, sound, handle)) = picked else {
        return;
    };
    match cmd {
        "sound" => {
            let _ = page.eval(format!(
                "window.__phangSetMuted&&window.__phangSetMuted({})",
                !sound
            ));
        }
        _ => {
            if let Some(u) = page_url(shell, &handle) {
                let _ = page.navigate(u);
            }
        }
    }
    let _ = phang_native::set_muted(&page, !sound).await;
    if let Ok(u) = Url::parse(&strip_url) {
        let _ = strip.navigate(u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_overlap(areas: &[Area]) {
        for (i, a) in areas.iter().enumerate() {
            for b in &areas[i + 1..] {
                assert!(!a.overlaps(b), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn split_widths() {
        // Default window: 40 %.
        assert_eq!(split(1360.0), (816.0, 544.0));
        assert_eq!(split(1000.0), (600.0, 400.0));
        // The UI's minimum wins over 40 % (at 920 both minimums are met exactly).
        assert_eq!(split(930.0), (560.0, 370.0));
        assert_eq!(split(920.0), (560.0, 360.0));
        // Wide: 40 % (the UI keeps far more than its minimum).
        assert_eq!(split(3000.0), (1800.0, 1200.0));
        // Too narrow for both minimums: shared in proportion 360 : 560.
        assert_eq!(split(900.0), (548.0, 352.0));
        assert_eq!(split(460.0), (280.0, 180.0));
        assert_eq!(split(0.0), (0.0, 0.0));
        assert_eq!(split(-5.0), (0.0, 0.0));
        // Never more than the window, and the two minimums hold whenever they can.
        for w in (0..4000).step_by(7) {
            let w = w as f64;
            let (ui, panel) = split(w);
            assert_eq!(ui + panel, w.floor());
            assert!(ui >= 0.0 && panel >= 0.0);
            if w >= PANEL_MIN + UI_MIN {
                assert!(panel >= PANEL_MIN && ui >= UI_MIN, "{w}");
            }
        }
    }

    #[test]
    fn single_layout() {
        let l = layout(1360.0, 860.0, Mode::Single, 1);
        assert_eq!(
            l.ui,
            Area {
                x: 0.0,
                y: 0.0,
                width: 816.0,
                height: 860.0
            }
        );
        assert_eq!(
            l.bar,
            Area {
                x: 816.0,
                y: 0.0,
                width: 544.0,
                height: PANEL_BAR
            }
        );
        assert_eq!(l.tiles.len(), 1);
        let t = l.tiles[0];
        assert_eq!(t.head, None);
        assert_eq!(
            t.page,
            Area {
                x: 816.0,
                y: PANEL_BAR,
                width: 544.0,
                height: 860.0 - PANEL_BAR
            }
        );
        // A single channel isn't zoomed: TikTok's own narrow layout fits the panel.
        assert_eq!(t.zoom, 1.0);
        no_overlap(&[l.ui, l.bar, t.page]);
        assert_eq!(t.page.right(), 1360.0);
        assert_eq!(t.page.bottom(), 860.0);
    }

    #[test]
    fn wall_layout_columns() {
        // Default window: the panel (544) is wide enough for two columns.
        let l = layout(1360.0, 860.0, Mode::Wall, 3);
        assert_eq!(l.tiles.len(), 3);
        let t = &l.tiles;
        assert_eq!(t[0].head.unwrap().x, 816.0);
        assert_eq!(t[1].head.unwrap().x, 816.0 + 272.0);
        assert_eq!(t[2].head.unwrap().x, 816.0);
        assert_eq!(t[0].head.unwrap().y, PANEL_BAR);
        assert_eq!(t[2].head.unwrap().y, PANEL_BAR + 414.0);
        assert_eq!(t[0].page.width, 270.0);
        assert_eq!(t[0].page.y, PANEL_BAR + TILE_HEAD);
        // 270 px tiles: 270/800 is below the floor, so 0.5.
        assert_eq!(t[0].zoom, 0.5);
        // Narrow panel: one column.
        let l = layout(1000.0, 700.0, Mode::Wall, 3);
        let xs: Vec<f64> = l.tiles.iter().map(|t| t.page.x).collect();
        assert_eq!(xs, vec![600.0, 600.0, 600.0]);
        assert_eq!(l.tiles[0].page.width, 400.0);
        // One channel on the wall: one tile filling the panel body.
        let l = layout(3000.0, 1000.0, Mode::Wall, 1);
        assert_eq!(l.tiles[0].page.width, 1200.0);
        assert_eq!(l.tiles[0].zoom, 1.0);
        assert!(layout(1360.0, 860.0, Mode::Wall, 0).tiles.is_empty());
    }

    #[test]
    fn view_links_zoom_and_widen() {
        let mut v = View::DEFAULT;
        assert!(v.apply("zoomout"));
        assert_eq!(v.zoom, 0.9);
        for _ in 0..20 {
            v.apply("zoomout");
        }
        assert_eq!(v.zoom, ZOOM_MIN);
        for _ in 0..30 {
            v.apply("zoomin");
        }
        assert_eq!(v.zoom, ZOOM_MAX);
        assert!(!v.wide);
        assert!(v.apply("wide"));
        assert!(v.wide);
        assert!(!v.apply("sound"));
        // Wide: 60 % of 1360 is 816, the UI keeps its 560 minimum: 800 for the panel.
        let l = layout_with(
            1360.0,
            860.0,
            Mode::Single,
            1,
            View {
                wide: true,
                zoom: 0.8,
            },
        );
        assert_eq!((l.ui.width, l.bar.width), (560.0, 800.0));
        assert!((l.tiles[0].zoom - 0.8).abs() < 1e-9);
        let l = layout_with(
            2000.0,
            900.0,
            Mode::Single,
            1,
            View {
                wide: true,
                zoom: 1.0,
            },
        );
        assert_eq!((l.ui.width, l.bar.width), (800.0, 1200.0));
        // The wall's base zoom is scaled too, within the limits.
        let l = layout_with(
            1360.0,
            860.0,
            Mode::Wall,
            3,
            View {
                wide: false,
                zoom: 0.5,
            },
        );
        assert!((l.tiles[0].zoom - ZOOM_MIN).abs() < 1e-9);
    }

    #[test]
    fn wall_tiles_stay_in_the_panel() {
        for (w, h) in [
            (1360.0, 860.0),
            (900.0, 600.0),
            (920.0, 600.0),
            (2560.0, 1400.0),
            (400.0, 300.0),
        ] {
            for n in 1..=MAX_TILES {
                let l = layout(w, h, Mode::Wall, n);
                assert_eq!(l.tiles.len(), n);
                let mut all = vec![l.ui, l.bar];
                for t in &l.tiles {
                    let head = t.head.unwrap();
                    assert_eq!(head.bottom(), t.page.y);
                    assert!(head.x >= l.bar.x && t.page.right() <= l.bar.right() + 1e-9);
                    assert!(t.page.bottom() <= h.floor().max(PANEL_BAR + TILE_HEAD + 1.0));
                    assert!(t.page.width >= 1.0 && t.page.height >= 1.0);
                    assert!((0.5..=1.0).contains(&t.zoom));
                    all.push(head);
                    all.push(t.page);
                }
                if h >= PANEL_BAR + n as f64 * (TILE_HEAD + GAP + 1.0) {
                    no_overlap(&all);
                }
            }
        }
    }

    #[test]
    fn full_and_degenerate() {
        assert_eq!(
            full(1360.0, 860.0),
            Area {
                x: 0.0,
                y: 0.0,
                width: 1360.0,
                height: 860.0
            }
        );
        // A collapsed window never gives a zero-sized webview.
        let l = layout(0.0, 0.0, Mode::Single, 1);
        assert!(l.ui.width >= 1.0 && l.bar.width >= 1.0 && l.tiles[0].page.height >= 1.0);
        let a = Area {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        let b = Area { x: 10.0, ..a };
        assert!(!a.overlaps(&b));
        assert!(a.overlaps(&Area { x: 9.0, ..a }));
    }

    #[test]
    fn page_guard() {
        let tt = Url::parse("https://www.tiktok.com/@x/live").unwrap();
        let local = Url::parse("http://127.0.0.1:4000/live-page.html?h=x").unwrap();
        assert!(page_allowed(None, &tt));
        assert!(!page_allowed(None, &local));
        let test = Url::parse("http://127.0.0.1:4000/live-page.html").unwrap();
        assert!(page_allowed(Some(&test), &local));
        assert!(!page_allowed(
            Some(&test),
            &Url::parse("http://127.0.0.1:4001/").unwrap()
        ));
    }

    #[test]
    fn reads_reply_hub() {
        let hub = json!({"accountId": "0123456789abcdef01234567", "monitor": [
            {"id": "a", "name": "ร้าน", "handle": "shop", "external": false, "live": true},
            {"id": "b", "handle": "x.y"}
        ]});
        assert_eq!(
            channels(&hub, "monitor"),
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
        assert!(channels(&json!({}), "monitor").is_empty());
    }
}
