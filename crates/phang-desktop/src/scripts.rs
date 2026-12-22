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
    openDataFolder: (logs) => call('phang_open_data_folder', {{ logs: logs === true }}),
    openExternal: (url) => call('phang_open_external', {{ url }}),
    openCaptures: (handle) => call('phang_open_captures', {{ handle }}),
    captureSettings: (patch) => call('phang_capture_settings', {{ patch }}),
    pickCaptureFolder: (handle) => call('phang_pick_capture_folder', {{ handle }}),
    captureStatus: () => call('phang_capture_status', {{}}),
    stored: (handle, server) => call('phang_stored', {{ handle, server: server === true }}),
    lastSnapshot: (sessionId) => call('phang_last_snapshot', {{ sessionId }}),
    avatars: (handle) => call('phang_avatars', {{ handle }}),
    openPrivacySettings: () => call('phang_open_privacy_settings', {{}}),
    saveComments: (sessionId, handle) => call('phang_save_comments', {{ sessionId, handle }}),
    hosts: (request) => call('phang_hosts', {{ request }}),
    sales: (request) => call('phang_sales', {{ request }}),
    updateState: () => call('phang_update_state', {{}}),
    updateCheck: () => call('phang_update_check', {{}}),
    updateInstall: () => call('phang_update_install', {{}}),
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
    "openCaptures",
    "captureSettings",
    "pickCaptureFolder",
    "captureStatus",
    "stored",
    "lastSnapshot",
    "avatars",
    "openPrivacySettings",
    "saveComments",
    "hosts",
    "sales",
    "updateState",
    "updateCheck",
    "updateInstall",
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

/// Whose profile page this is and the address of its picture (`avatars::PageAvatar`), or `null`,
/// from the JSON TikTok renders into the page (`__UNIVERSAL_DATA_FOR_REHYDRATION__`:
/// `webapp.user-detail` → `userInfo.user`; `SIGI_STATE` on older pages).
pub const PAGE_AVATAR_JS: &str = r#"(()=>{try{const read=(id)=>{const el=document.getElementById(id);return el?JSON.parse(el.textContent||'null'):null;};let u=null;const d=read('__UNIVERSAL_DATA_FOR_REHYDRATION__');const s=d&&d.__DEFAULT_SCOPE__&&d.__DEFAULT_SCOPE__['webapp.user-detail'];u=s&&s.userInfo&&s.userInfo.user;if(!u){const o=read('SIGI_STATE');const m=o&&o.UserModule&&o.UserModule.users;u=m&&Object.values(m)[0];}if(!u)return null;const url=u.avatarMedium||u.avatarLarger||u.avatarThumb;return url?{handle:String(u.uniqueId||''),url:String(url)}:null;}catch(e){return null;}})()"#;

/// What a profile page without a picture looked like, for the log.
pub const PAGE_AVATAR_DIAG_JS: &str = r#"(()=>{const el=document.getElementById('__UNIVERSAL_DATA_FOR_REHYDRATION__');let scope=[],code=null;try{const s=JSON.parse(el.textContent).__DEFAULT_SCOPE__;scope=Object.keys(s).slice(0,12);code=(s['webapp.user-detail']||{}).statusCode;}catch(e){}return{title:document.title.slice(0,60),ready:document.readyState,path:location.pathname.split('/').length,size:document.documentElement.outerHTML.length,data:!!el,scope,code,check:!!document.querySelector('[class*=captcha],[id*=captcha]'),imgs:document.images.length};})()"#;

/// What the hub page's own data says about the room it loaded (`onair::PageRoom`), or `null`.
/// `SIGI_STATE` is the JSON TikTok renders into the live page (`LiveRoom.liveRoomUserInfo`:
/// `user.uniqueId`, `user.roomId`, `liveRoom.status` or `user.status`, 2 live / 4 ended; as
/// parsed by TikTok-Live-Connector and TikTokLive). It is not updated when the page moves on by
/// itself. A room id that is not a string of digits (a JSON number would lose digits) = `null`.
pub const PAGE_ROOM_JS: &str = r#"(()=>{try{const el=document.getElementById('SIGI_STATE');if(!el)return null;const s=JSON.parse(el.textContent||'null');const info=s&&s.LiveRoom&&s.LiveRoom.liveRoomUserInfo;if(!info||!info.user)return null;const u=info.user,r=info.liveRoom||{};const room=u.roomId!=null?u.roomId:r.roomId;if(typeof room!=='string'||!/^\d{1,20}$/.test(room))return null;const st=typeof r.status==='number'?r.status:(typeof u.status==='number'?u.status:null);return{host:String(u.uniqueId||''),room:room,status:st};}catch(e){return null;}})()"#;

/// `pick()`: the page's live video. A video that plays wins over a bigger one that doesn't (the
/// page may hold more than one); among equals, the biggest on screen. `null` when there is none.
macro_rules! pick_js {
    () => {
        "const pick=()=>{let best=null,score=-1;for(const v of document.querySelectorAll('video')){const r=v.getBoundingClientRect(),a=r.width*r.height;if(a<1600)continue;const s=a+(!v.paused&&!v.ended&&v.readyState>=2&&v.videoWidth?1e9:0);if(s>score){score=s;best=v;}}return best;};"
    };
}

/// The live video's picture now, at most 720 pixels on the shorter side, for `hosts.rs`
/// (`hosts::Grab`), or `null`. Nothing is added to the page.
pub const FACE_FRAME_JS: &str = concat!(
    "(()=>{try{",
    pick_js!(),
    "const best=pick();if(!best||best.paused||best.ended||best.readyState<2||!best.videoWidth)return null;const w=best.videoWidth,h=best.videoHeight,k=Math.min(1,720/Math.min(w,h));const c=document.createElement('canvas');c.width=Math.round(w*k);c.height=Math.round(h*k);c.getContext('2d').drawImage(best,0,0,c.width,c.height);const jpeg=c.toDataURL('image/jpeg',0.9).split(',')[1];c.width=c.height=0;return{src:String(best.currentSrc||''),t:best.currentTime,jpeg};}catch(e){return null;}})()"
);

/// Starts the live video again when it stopped (it stops while the screen is off, and TikTok
/// does not start it again). The page mutes it (`MUTE_JS`), so the browser allows it.
/// `"none"`, `"ended"`, `"playing"` or `"started"`.
pub const RESUME_VIDEO_JS: &str = concat!(
    "(()=>{try{",
    pick_js!(),
    "const best=pick();if(!best)return 'none';if(best.ended)return 'ended';if(!best.paused)return 'playing';const p=best.play();if(p&&p.catch)p.catch(()=>{});return 'started';}catch(e){return 'none';}})()"
);

/// Why the live video gives no picture, shown after "วิดีโอยังไม่เล่น": a word (`novideo`,
/// `ended`, `paused`, `loading`, `locked`: the browser won't let its pixels be read, `dark`, or
/// `ok`), then what the video is: how many videos, where it comes from (`stream`, `blob`, `url`),
/// its size, ready state, and how many big canvases the page has.
pub const VIDEO_WHY_JS: &str = concat!(
    "(()=>{try{",
    pick_js!(),
    "const n=document.querySelectorAll('video').length,cv=[...document.querySelectorAll('canvas')].filter(c=>{const r=c.getBoundingClientRect();return r.width*r.height>40000;}).length;const v=pick();if(!v)return 'novideo '+n+'v '+cv+'cv';const k=v.srcObject?'stream':/^blob:/.test(v.currentSrc)?'blob':v.currentSrc?'url':'none';const d=n+'v '+k+' '+v.videoWidth+'x'+v.videoHeight+' rs'+v.readyState+' '+cv+'cv';if(v.ended)return 'ended '+d;if(v.paused)return 'paused '+d;if(v.readyState<2||!v.videoWidth)return 'loading '+d;let l;try{const c=document.createElement('canvas');c.width=32;c.height=18;const g=c.getContext('2d');g.drawImage(v,0,0,32,18);const p=g.getImageData(0,0,32,18).data;let s=0;for(let i=0;i<p.length;i+=4)s+=p[i]+p[i+1]+p[i+2];l=Math.round(s/(p.length/4*3));}catch(e){return 'locked '+d+' '+String(e&&e.name||'');}return (l<4?'dark ':'ok ')+d+' lum'+l;}catch(e){return 'error';}})()"
);

/// When the live video comes straight from another site, the browser won't let its pixels be
/// read unless it was loaded asking that site's permission (CORS). Loads it once more that way;
/// if the video then fails, it goes back to loading as before and is not tried again on this page.
/// `"tried"`, `"skip"` or `"done"` (tried before).
pub const VIDEO_CORS_JS: &str = concat!(
    "(()=>{try{if(window.__phangCors)return 'done';",
    pick_js!(),
    "const v=pick();if(!v||v.srcObject||!/^https?:/.test(v.currentSrc||'')||v.crossOrigin)return 'skip';window.__phangCors=1;const src=v.currentSrc;const bad=()=>{clearTimeout(t);window.__phangCors=2;v.removeAttribute('crossorigin');v.src=src;const p=v.play();if(p&&p.catch)p.catch(()=>{});};const t=setTimeout(()=>v.removeEventListener('error',bad),20000);v.addEventListener('error',bad,{once:true});v.crossOrigin='anonymous';v.src=src;const p=v.play();if(p&&p.catch)p.catch(()=>{});return 'tried';}catch(e){return 'skip';}})()"
);

/// The hub page's live video while it plays (`onair::PageVideo`), or `null`.
pub const PAGE_VIDEO_JS: &str = concat!(
    "(()=>{try{",
    pick_js!(),
    "const best=pick();if(!best||best.paused||best.ended||best.readyState<2)return null;return{src:String(best.currentSrc||''),t:best.currentTime};}catch(e){return null;}})()"
);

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

/// Line icons (Lucide, ISC licence) for the header strips: 16 px, drawn in the text colour.
fn icon(paths: &str) -> String {
    format!(
        r#"<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{paths}</svg>"#
    )
}

const ICON_SOUND_ON: &str = r#"<path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>"#;
const ICON_SOUND_OFF: &str =
    r#"<path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="m22 9-6 6"/><path d="m16 9 6 6"/>"#;
const ICON_RELOAD: &str =
    r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#;
const ICON_MINUS: &str = r#"<path d="M5 12h14"/>"#;
const ICON_PLUS: &str = r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#;
const ICON_WIDEN: &str =
    r#"<path d="M15 3h6v6"/><path d="M9 21H3v-6"/><path d="M21 3l-7 7"/><path d="M3 21l7-7"/>"#;
const ICON_NARROW: &str =
    r#"<path d="M4 14h6v6"/><path d="M20 10h-6V4"/><path d="M14 10l7-7"/><path d="M3 21l7-7"/>"#;
const ICON_CLOSE: &str = r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#;

/// One toolbar button: an icon link to `https://tile.invalid/<cmd>`, with a tooltip and a
/// hidden text label (screen readers, and the self-test reads the strip's text).
fn tool(cmd: &str, label: &str, icon_paths: &str, class: &str) -> String {
    format!(
        r#"<a class="{class}" href="https://{TILE_CMD_HOST}/{cmd}" title="{label}">{}<span class="sr">{label}</span></a>"#,
        icon(icon_paths)
    )
}

/// The panel-level controls in its own strip: zoom percentage and whether the panel is wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelControls {
    pub zoom_percent: u32,
    pub wide: bool,
}

/// A header strip as a `data:` URL: a title and a grey sub-title on the left, a toolbar on the
/// right: the tile's sound/reload buttons (`tile = Some((index, sound on))`) and, for the panel's
/// own strip, zoom −/%/+, wide/narrow and close. The links go to `https://tile.invalid/<cmd>[?i=n]`
/// (hash changes don't reach Tauri's navigation hook), which the app catches and cancels.
fn strip_url(
    height: f64,
    title: &str,
    sub: &str,
    tile: Option<(usize, bool)>,
    panel: Option<PanelControls>,
) -> String {
    let mut tools = String::new();
    if let Some((index, sound)) = tile {
        tools.push_str(&if sound {
            tool(&format!("sound?i={index}"), "ปิดเสียง", ICON_SOUND_ON, "on")
        } else {
            tool(&format!("sound?i={index}"), "ฟังเสียง", ICON_SOUND_OFF, "")
        });
        tools.push_str(&tool(
            &format!("reload?i={index}"),
            "รีเฟรช",
            ICON_RELOAD,
            "",
        ));
    }
    if let Some(p) = panel {
        if !tools.is_empty() {
            tools.push_str(r#"<span class="sep"></span>"#);
        }
        tools.push_str(&format!(
            r#"<span class="seg">{}<span class="pct" title="ขนาดหน้าไลฟ์">{}%</span>{}</span>"#,
            tool("zoomout", "ย่อ", ICON_MINUS, ""),
            p.zoom_percent,
            tool("zoomin", "ขยาย", ICON_PLUS, ""),
        ));
        tools.push_str(&if p.wide {
            tool("wide", "แผงแคบลง", ICON_NARROW, "")
        } else {
            tool("wide", "แผงกว้างขึ้น", ICON_WIDEN, "")
        });
        tools.push_str(r#"<span class="sep"></span>"#);
        tools.push_str(&tool("close", "ปิดแผง", ICON_CLOSE, "close"));
    }
    let sub = if sub.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="sub">{}</span>"#, esc(sub))
    };
    let html = format!(
        r#"<!doctype html><meta charset="utf-8"><style>
      *{{box-sizing:border-box}}
      body{{margin:0;height:{height}px;display:flex;align-items:center;justify-content:space-between;gap:8px;padding:0 6px 0 12px;background:#fff;border-bottom:1px solid #e3e8f0;color:#0f172a;font:500 13px -apple-system,BlinkMacSystemFont,"Segoe UI","IBM Plex Sans Thai",Thonburi,sans-serif;overflow:hidden;user-select:none;-webkit-user-select:none;cursor:default}}
      .t{{display:flex;align-items:baseline;gap:6px;min-width:0}}
      b{{font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
      .sub{{color:#64748b;font-weight:400;font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
      .tools{{display:flex;align-items:center;gap:2px;flex:none}}
      a{{display:inline-grid;place-items:center;width:26px;height:26px;border-radius:6px;color:#64748b;text-decoration:none;cursor:pointer}}
      a:hover{{background:#f1f5f9;color:#0f172a}}
      a.on{{color:#e5571a}}
      a.close:hover{{background:#fdecec;color:#dc2626}}
      .sep{{width:1px;height:16px;background:#e3e8f0;margin:0 6px}}
      .seg{{display:inline-flex;align-items:center;height:26px;border:1px solid #e3e8f0;border-radius:7px;margin-right:2px}}
      .seg a{{width:24px;height:24px;border-radius:5px}}
      .pct{{min-width:40px;text-align:center;font-size:12px;color:#334155;font-variant-numeric:tabular-nums}}
      .sr{{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap}}
    </style><div class="t"><b>{title}</b>{sub}</div><div class="tools">{tools}</div>"#,
        title = esc(title),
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
        None,
    )
}

/// The panel's header strip for one channel: like a tile header, plus the panel controls.
pub fn panel_bar_single_url(name: &str, handle: &str, sound: bool, c: PanelControls) -> String {
    strip_url(
        PANEL_BAR,
        &channel_title(name, handle),
        &format!("@{handle}"),
        Some((0, sound)),
        Some(c),
    )
}

/// The panel's header strip for the wall: its title and the panel controls.
pub fn panel_bar_wall_url(count: usize, c: PanelControls) -> String {
    strip_url(
        PANEL_BAR,
        "จอไลฟ์รวม",
        &format!("{count} ช่อง"),
        None,
        Some(c),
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
        // Electron's preload exposed these 11; `openCaptures`, `captureSettings`,
        // `pickCaptureFolder`, `captureStatus`, `stored`, `openPrivacySettings`, `saveComments`, `hosts`,
        // `sales` and the three `update*` are new.
        assert_eq!(SHIM_FUNCTIONS.len(), 25);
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
        let c = PanelControls {
            zoom_percent: 100,
            wide: false,
        };
        let one = panel_bar_single_url("ร้าน", "shop", true, c);
        assert!(one.contains(&enc("https://tile.invalid/sound?i=0")));
        assert!(one.contains(&enc("https://tile.invalid/reload?i=0")));
        assert!(one.contains(&enc("https://tile.invalid/close")));
        assert!(one.contains(&enc("ปิดแผง")));
        assert!(one.contains(&enc("ปิดเสียง")));
        assert!(one.contains(&enc("height:32px")));
        assert!(one.contains(&enc("100%")));
        assert!(one.contains(&enc("https://tile.invalid/zoomin")));
        assert!(one.contains(&enc("https://tile.invalid/zoomout")));
        assert!(one.contains(&enc("แผงกว้างขึ้น")));
        // No emoji in the strips any more: line icons only.
        assert!(!one.contains(&enc("🔊")) && !one.contains(&enc("✕")));
        let wide = panel_bar_single_url(
            "ร้าน",
            "shop",
            false,
            PanelControls {
                zoom_percent: 80,
                wide: true,
            },
        );
        assert!(
            wide.contains(&enc("80%"))
                && wide.contains(&enc("แผงแคบลง"))
                && wide.contains(&enc("ฟังเสียง"))
        );
        let wall = panel_bar_wall_url(3, c);
        assert!(wall.contains(&enc("จอไลฟ์รวม")) && wall.contains(&enc("3 ช่อง")));
        assert!(wall.contains(&enc("https://tile.invalid/close")));
        assert!(!wall.contains("sound"));
        assert!(url::Url::parse(&wall).is_ok());
    }
}
