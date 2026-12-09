//! Page scripts (injected at document start) and small HTML.

/// `window.phang` for the main UI, matching `electron/preload.js`, backed by Tauri commands.
/// Injected into the main window only, and only defined on the engine's own origin.
pub fn phang_shim(origin: &str) -> String {
    let origin = serde_json::to_string(origin).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  if (location.origin !== {origin}) return;
  const T = window.__TAURI_INTERNALS__;
  if (!T || typeof T.invoke !== 'function') return;
  const inv = T.invoke.bind(T);
  const call = (cmd, args) => inv(cmd, args || {{}});
  const phang = Object.freeze({{
    pickVideos: () => call('phang_pick_videos'),
    loginTikTok: (accountId) => call('phang_login_tiktok', {{ accountId }}),
    logoutTikTok: (accountId) => call('phang_logout_tiktok', {{ accountId }}),
    fetchStreamKey: (accountId) => call('phang_fetch_stream_key', {{ accountId }}),
    importProducts: (accountId) => call('phang_import_products', {{ accountId }}),
    pickImage: () => call('phang_pick_image'),
    showReplyHub: (sessionId) => call('phang_show_reply_hub', {{ sessionId }}),
    monitorLive: (handle) => call('phang_monitor_live', {{ handle }}),
    monitorWall: () => call('phang_monitor_wall'),
    openDataFolder: () => call('phang_open_data_folder'),
    openExternal: (url) => call('phang_open_external', {{ url }}),
  }});
  Object.defineProperty(window, 'phang', {{ value: phang, writable: false, configurable: false, enumerable: true }});
}})();"#
    )
}

/// The shim's function names (preload.js), for tests and the self-test.
pub const SHIM_FUNCTIONS: &[&str] = &[
    "pickVideos",
    "loginTikTok",
    "logoutTikTok",
    "fetchStreamKey",
    "importProducts",
    "pickImage",
    "showReplyHub",
    "monitorLive",
    "monitorWall",
    "openDataFolder",
    "openExternal",
];

/// Port of `electron/preload-webcast.js` for hub windows: forwards TikTok's live chat frames (the
/// page's own WebSocket messages and `/webcast/im/fetch/` answers) to the app as raw bytes. The
/// only command it can reach is `phang_ingest_frame` (capability `hub-frames`), which checks size
/// and rate again. Nothing is sent anywhere else.
pub const HUB_WEBCAST_JS: &str = r#"(() => {
  if (window.__phangWebcast) return;
  window.__phangWebcast = true;
  if (!/^https:\/\/([a-z0-9-]+\.)*tiktok\.com$/i.test(location.origin)) return;
  const T = window.__TAURI_INTERNALS__;
  if (!T || typeof T.invoke !== 'function') return;
  const invoke = T.invoke.bind(T);
  const WS_RE = /webcast|im-ws|\/im\//i;
  const MAX = 8 * 1024 * 1024;
  // Diagnostics only (read by the app's hub loop, never sent anywhere): which sockets and
  // requests the page made, and how forwarding went.
  const diag = (window.__phangDiag = { ws: [], wsMsgs: 0, fetchHits: 0, xhr: [], sent: 0, err: '' });
  const short = (u) => { try { const x = new URL(String(u), location.href); return x.host + x.pathname.slice(0, 60); } catch (_) { return String(u).slice(0, 80); } };

  function forward(kind, buf) {
    try {
      if (buf && buf.byteLength > 0 && buf.byteLength <= MAX) {
        invoke('phang_ingest_frame', new Uint8Array(buf), { headers: { 'Phang-Kind': kind } })
          .then(() => { diag.sent++; }, (e) => { diag.err = String(e).slice(0, 160); });
      }
    } catch (e) { diag.err = String(e).slice(0, 160); }
  }

  try {
    const NativeWS = window.WebSocket;
    window.WebSocket = new Proxy(NativeWS, {
      construct(target, args) {
        const ws = Reflect.construct(target, args);
        if (diag.ws.length < 8) diag.ws.push(short(args[0]));
        if (WS_RE.test(String(args[0] || ''))) {
          ws.addEventListener('message', (ev) => {
            diag.wsMsgs++;
            const d = ev.data;
            if (d instanceof ArrayBuffer) forward('ws', d);
            else if (d instanceof Blob) d.arrayBuffer().then((b) => forward('ws', b)).catch(() => {});
          });
        }
        return ws;
      },
    });
  } catch (_) {}

  try {
    const nativeFetch = window.fetch;
    window.fetch = function (...a) {
      const p = nativeFetch.apply(this, a);
      try {
        const u = String((a[0] && a[0].url) || a[0] || '');
        if (/\/webcast\/im\/fetch\//i.test(u)) {
          diag.fetchHits++;
          p.then((res) => res.clone().arrayBuffer().then((b) => forward('fetch', b))).catch(() => {});
        }
      } catch (_) {}
      return p;
    };
  } catch (_) {}

  try {
    const open = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (m, u, ...rest) {
      try { if (/webcast/i.test(String(u)) && diag.xhr.length < 8) diag.xhr.push(short(u)); } catch (_) {}
      return open.call(this, m, u, ...rest);
    };
  } catch (_) {}
})();"#;

/// Stand-in for Electron's `webContents.setAudioMuted`, which WKWebView lacks: every `<video>`/
/// `<audio>` stays muted while `window.__phangSetMuted(true)` (the default). WebAudio is not
/// covered. On Windows the native WebView2 mute is used as well.
pub const MUTE_JS: &str = r#"(() => {
  if (window.__phangSetMuted) return;
  let muted = true;
  try {
    const P = HTMLMediaElement.prototype;
    const d = Object.getOwnPropertyDescriptor(P, 'muted');
    if (!d || !d.set) return;
    Object.defineProperty(P, 'muted', { configurable: true, enumerable: d.enumerable,
      get() { return d.get.call(this); },
      set(v) { d.set.call(this, muted ? true : v); } });
    const play = P.play;
    P.play = function () { if (muted) d.set.call(this, true); return play.apply(this, arguments); };
    const apply = () => { for (const m of document.querySelectorAll('video,audio')) d.set.call(m, muted); };
    setInterval(() => { if (muted) apply(); }, 1000);
    Object.defineProperty(window, '__phangSetMuted', { value: (m) => { muted = !!m; apply(); return muted; } });
  } catch (_) {}
})();"#;

/// main.js `CLICK_LOGIN_JS`, verbatim.
pub const CLICK_LOGIN_JS: &str = r#"(function(){try{
  var sels=['[data-e2e="top-login-button"]','[data-e2e="nav-login-button"]','[data-e2e="login-button"]'];
  for(var i=0;i<sels.length;i++){var el=document.querySelector(sels[i]); if(el){el.click(); return true;}}
  return false;}catch(e){return false;}})()"#;

/// main.js `PROFILE_HANDLE_JS`, verbatim.
pub const PROFILE_HANDLE_JS: &str = r#"(function(){try{var a=document.querySelector('a[data-e2e="nav-profile"]');
  var h=a&&a.getAttribute('href'); var m=h&&h.match(/@([A-Za-z0-9._]{2,30})/); return m?m[1]:null;}catch(e){return null;}})()"#;

/// The real user agent of a webview (what it sends; nothing is faked).
pub const USER_AGENT_JS: &str = "navigator.userAgent";

/// Height of a wall tile's header (monitor.js `HEAD`).
pub const TILE_HEAD: f64 = 30.0;

/// Height of the monitor panel's own header strip (title, close button).
pub const PANEL_BAR: f64 = 32.0;

/// Host the header strips' links point at; the navigation is caught and cancelled.
pub const TILE_CMD_HOST: &str = "tile.invalid";

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// A header strip as a `data:` URL: a title, a grey sub-title, then on the right the tile's
/// sound/reload links (`tile = Some((index, sound on))`) and/or the panel's close link. The links
/// go to `https://tile.invalid/<cmd>[?i=<n>]` (Electron used `#sound`/`#reload`; hash changes
/// don't reach Tauri's navigation hook), which the app catches and cancels.
fn strip_url(
    height: f64,
    title: &str,
    sub: &str,
    tile: Option<(usize, bool)>,
    close: bool,
) -> String {
    let mut links = String::new();
    if let Some((index, sound)) = tile {
        links.push_str(&format!(
            r#"<a href="https://{TILE_CMD_HOST}/sound?i={index}">{}</a><a href="https://{TILE_CMD_HOST}/reload?i={index}">↻ รีเฟรช</a>"#,
            if sound {
                "🔊 ปิดเสียง"
            } else {
                "🔇 ฟังเสียง"
            },
        ));
    }
    if close {
        links.push_str(&format!(
            r#"<a href="https://{TILE_CMD_HOST}/zoomout" title="ย่อหน้าไลฟ์">−</a><a href="https://{TILE_CMD_HOST}/zoomin" title="ขยายหน้าไลฟ์">+</a><a href="https://{TILE_CMD_HOST}/wide" title="แผงกว้าง/แคบ">⇔</a><a class="close" href="https://{TILE_CMD_HOST}/close">✕ ปิดแผง</a>"#
        ));
    }
    let html = format!(
        r#"<!doctype html><meta charset="utf-8"><style>
      body{{margin:0;height:{height}px;display:flex;align-items:center;gap:10px;padding:0 10px;background:#111827;color:#e5e7eb;font:13px -apple-system,'IBM Plex Sans Thai',sans-serif;overflow:hidden;user-select:none;-webkit-user-select:none}}
      b{{color:#fff;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}span{{color:#9ca3af;white-space:nowrap}}a{{color:#fdba74;text-decoration:none;white-space:nowrap}}a:first-of-type{{margin-left:auto}}a+a{{margin-left:12px}}a.close{{color:#fca5a5}}
    </style><b>{title}</b><span>{sub}</span>{links}"#,
        title = esc(title),
        sub = esc(sub),
    );
    format!(
        "data:text/html;charset=utf-8,{}",
        crate::ids::encode_uri_component(&html)
    )
}

fn channel_title(name: &str, handle: &str) -> String {
    if name.is_empty() {
        format!("@{handle}")
    } else {
        name.to_string()
    }
}

/// monitor.js `headHtml`: a wall tile's header (name, @handle, sound, reload).
pub fn tile_head_url(index: usize, name: &str, handle: &str, sound: bool) -> String {
    strip_url(
        TILE_HEAD,
        &channel_title(name, handle),
        &format!("@{handle}"),
        Some((index, sound)),
        false,
    )
}

/// The panel's header strip for one channel: like a tile header, plus the close link.
pub fn panel_bar_single_url(name: &str, handle: &str, sound: bool) -> String {
    strip_url(
        PANEL_BAR,
        &channel_title(name, handle),
        &format!("@{handle}"),
        Some((0, sound)),
        true,
    )
}

/// The panel's header strip for the wall: its title and the close link.
pub fn panel_bar_wall_url(count: usize) -> String {
    strip_url(
        PANEL_BAR,
        &format!("จอไลฟ์รวม — {count} ช่อง"),
        "",
        None,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_has_every_preload_function() {
        let s = phang_shim("http://127.0.0.1:5000");
        for f in SHIM_FUNCTIONS {
            assert!(s.contains(&format!("{f}: (")), "{f}");
        }
        assert!(s.contains(r#"location.origin !== "http://127.0.0.1:5000""#));
        // Electron's preload exposes exactly these 11.
        assert_eq!(SHIM_FUNCTIONS.len(), 11);
    }

    #[test]
    fn webcast_script_only_reaches_ingest() {
        let invokes: Vec<_> = HUB_WEBCAST_JS.match_indices("invoke('").collect();
        assert_eq!(invokes.len(), 1);
        assert!(HUB_WEBCAST_JS.contains("invoke('phang_ingest_frame'"));
        assert!(HUB_WEBCAST_JS.contains("8 * 1024 * 1024"));
    }

    #[test]
    fn tile_head() {
        let u = tile_head_url(2, "<ร้าน>", "shop.th", false);
        assert!(u.starts_with("data:text/html;charset=utf-8,"));
        let html = url::Url::parse(&u).is_ok();
        assert!(html);
        assert!(u.contains("tile.invalid%2Fsound%3Fi%3D2"));
        assert!(u.contains(&crate::ids::encode_uri_component("&lt;ร้าน&gt;")));
        assert!(
            tile_head_url(0, "", "a_b", true)
                .contains(&crate::ids::encode_uri_component("@a_b</b>"))
        );
        assert!(!u.contains(&crate::ids::encode_uri_component("tile.invalid/close")));
    }

    #[test]
    fn panel_bars() {
        let enc = crate::ids::encode_uri_component;
        let one = panel_bar_single_url("ร้าน", "shop", true);
        assert!(one.contains(&enc("https://tile.invalid/sound?i=0")));
        assert!(one.contains(&enc("https://tile.invalid/reload?i=0")));
        assert!(one.contains(&enc("https://tile.invalid/close")));
        assert!(one.contains(&enc("ปิดแผง")));
        assert!(one.contains(&enc("🔊 ปิดเสียง")));
        assert!(one.contains(&enc("height:32px")));
        let wall = panel_bar_wall_url(3);
        assert!(wall.contains(&enc("จอไลฟ์รวม — 3 ช่อง")));
        assert!(wall.contains(&enc("https://tile.invalid/close")));
        assert!(!wall.contains("sound"));
        assert!(url::Url::parse(&wall).is_ok());
    }
}
