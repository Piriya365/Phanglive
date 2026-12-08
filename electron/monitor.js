// Live monitor: watch the screen of the lives the shared reply account answers in.
//   - openOne: one channel's TikTok live page in its own window (with sound);
//   - openWall: every chosen channel side by side in one window (muted; tap “ฟังเสียง” on a tile).
// Pages are TikTok's own public live pages, opened in the shared account's storage so TikTok
// doesn't ask to sign in. Viewing only: nothing is typed or sent from these windows.

const { BaseWindow, BrowserWindow, WebContentsView } = require('electron');

const HANDLE_RE = /^[A-Za-z0-9_.]{2,30}$/;
const HEAD = 30; // tile header height (px)

const singles = new Map(); // handle -> BrowserWindow
let wall = null; // { win, tiles: [{ handle, name, head, page, sound }] }

const liveUrl = (handle) => 'https://www.tiktok.com/@' + encodeURIComponent(handle) + '/live';

function guard(wc) {
  wc.setWindowOpenHandler(() => ({ action: 'deny' }));
  wc.on('will-navigate', (e, url) => {
    // Stay on TikTok (its own live pages / sign-in hops); anything else is refused.
    if (!/^https:\/\/([a-z0-9-]+\.)*tiktok\.com\//i.test(url)) e.preventDefault();
  });
}

function openOne({ handle, name, partition }) {
  if (!HANDLE_RE.test(handle || '')) return { ok: false, error: 'ช่องนี้ยังไม่มีชื่อ @ บน TikTok' };
  const have = singles.get(handle);
  if (have && !have.isDestroyed()) {
    have.show();
    have.focus();
    return { ok: true };
  }
  const w = new BrowserWindow({
    width: 1100,
    height: 760,
    title: 'จอไลฟ์ — ' + (name ? name + ' ' : '') + '@' + handle,
    autoHideMenuBar: true,
    webPreferences: { partition, contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  guard(w.webContents);
  w.on('page-title-updated', (e) => e.preventDefault()); // keep our title: which channel this is
  w.on('closed', () => singles.delete(handle));
  singles.set(handle, w);
  w.loadURL(liveUrl(handle)).catch(() => {});
  return { ok: true };
}

function headHtml(t) {
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  return (
    'data:text/html;charset=utf-8,' +
    encodeURIComponent(`<!doctype html><meta charset="utf-8"><style>
      body{margin:0;height:${HEAD}px;display:flex;align-items:center;gap:10px;padding:0 10px;background:#111827;color:#e5e7eb;font:13px -apple-system,'IBM Plex Sans Thai',sans-serif;overflow:hidden}
      b{color:#fff;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}span{color:#9ca3af}a{margin-left:auto;color:#fdba74;text-decoration:none;white-space:nowrap}a+a{margin-left:12px}
    </style><b>${esc(t.name || '@' + t.handle)}</b><span>@${esc(t.handle)}</span>
    <a href="#sound">${t.sound ? '🔊 ปิดเสียง' : '🔇 ฟังเสียง'}</a><a href="#reload">↻ รีเฟรช</a>`)
  );
}

function layout() {
  if (!wall || wall.win.isDestroyed()) return;
  const n = wall.tiles.length;
  const [W, H] = wall.win.getContentSize();
  const cols = n <= 1 ? 1 : n <= 4 ? 2 : n <= 9 ? 3 : 4;
  const rows = Math.max(1, Math.ceil(n / cols));
  const tw = Math.floor(W / cols);
  const th = Math.floor(H / rows);
  wall.tiles.forEach((t, i) => {
    const x = (i % cols) * tw;
    const y = Math.floor(i / cols) * th;
    t.head.setBounds({ x, y, width: tw - 2, height: HEAD });
    t.page.setBounds({ x, y: y + HEAD, width: tw - 2, height: th - HEAD - 2 });
    // Small tiles: zoom the page out so the video still fits.
    const z = Math.max(0.4, Math.min(1, tw / 1100));
    try { t.page.webContents.setZoomFactor(z); } catch (_) {}
  });
}

function openWall(channels, partition) {
  const list = (channels || []).filter((c) => c && HANDLE_RE.test(c.handle || '')).slice(0, 16);
  if (!list.length) return { ok: false, error: 'ยังไม่มีช่องที่รู้ชื่อ @ บน TikTok ให้ดู' };
  if (wall && !wall.win.isDestroyed()) wall.win.close();
  const win = new BaseWindow({ width: 1280, height: 820, title: 'จอมอนิเตอร์รวม — ' + list.length + ' ช่อง', backgroundColor: '#0b1020' });
  wall = { win, tiles: [] };
  for (const c of list) {
    const t = { handle: c.handle, name: c.name || '', sound: false, head: null, page: null };
    t.head = new WebContentsView({ webPreferences: { contextIsolation: true, sandbox: true, javascript: false } });
    t.page = new WebContentsView({ webPreferences: { partition, contextIsolation: true, sandbox: true, nodeIntegration: false } });
    win.contentView.addChildView(t.page);
    win.contentView.addChildView(t.head);
    guard(t.page.webContents);
    t.page.webContents.setAudioMuted(true);
    t.head.webContents.on('did-navigate-in-page', (_e, url) => {
      const cmd = (url.split('#')[1] || '').toLowerCase();
      if (cmd === 'sound') {
        t.sound = !t.sound;
        t.page.webContents.setAudioMuted(!t.sound);
      } else if (cmd === 'reload') {
        t.page.webContents.loadURL(liveUrl(t.handle)).catch(() => {});
      }
      t.head.webContents.loadURL(headHtml(t)).catch(() => {});
    });
    t.head.webContents.loadURL(headHtml(t)).catch(() => {});
    t.page.webContents.loadURL(liveUrl(t.handle)).catch(() => {});
    wall.tiles.push(t);
  }
  layout();
  win.on('resize', layout);
  win.on('closed', () => {
    for (const t of wall ? wall.tiles : []) {
      for (const v of [t.head, t.page]) {
        try { v.webContents.close(); } catch (_) {}
      }
    }
    wall = null;
  });
  return { ok: true, count: list.length };
}

module.exports = { openOne, openWall, _internal: { HANDLE_RE } };
