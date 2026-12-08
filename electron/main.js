// ผังไลฟ์ desktop shell: starts the local Go engine, shows the UI it serves, and owns the
// desktop-only pieces (file picker, TikTok login window that collects the account's cookies).
//
//   electron .                          normal start
//   electron . --screenshot shot.png    start, let ~120 frames draw, save the window as PNG, quit

const { app, BrowserWindow, ipcMain, dialog, session, shell, powerSaveBlocker } = require('electron');
const keeper = require('./keeper');
const monitor = require('./monitor');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');

const ROOT = path.join(__dirname, '..');
const argv = process.argv;
const shotIdx = argv.indexOf('--screenshot');
const SCREENSHOT = shotIdx >= 0 ? argv[shotIdx + 1] : null;

let backend = null;
let port = 0;
let win = null;

function backendBinary() {
  const name = process.platform === 'win32' ? 'phanglive-backend.exe' : 'phanglive-backend';
  const candidates = [
    path.join(ROOT, 'bin', name),
    process.resourcesPath ? path.join(process.resourcesPath, 'bin', name) : '',
  ].filter(Boolean);
  return candidates.find((p) => fs.existsSync(p));
}

function startBackend() {
  return new Promise((resolve, reject) => {
    const bin = backendBinary();
    if (!bin) return reject(new Error('ไม่พบเครื่องยนต์ของแอป (bin/phanglive-backend) — รัน npm run build ก่อน'));
    const dataDir = process.env.PHANGLIVE_DATA || path.join(app.getPath('userData'), 'data');
    fs.mkdirSync(dataDir, { recursive: true });
    // Finder-launched apps don't inherit the shell PATH; add the usual ffmpeg homes.
    const env = { ...process.env, PATH: [process.env.PATH, '/opt/homebrew/bin', '/usr/local/bin'].filter(Boolean).join(':') };
    backend = spawn(bin, ['-data', dataDir, '-web', path.join(ROOT, 'web', 'dist')], { env, stdio: ['ignore', 'pipe', 'pipe'] });
    let buf = '';
    const timer = setTimeout(() => reject(new Error('เครื่องยนต์ของแอปไม่ตอบ')), 15000);
    backend.stdout.on('data', (d) => {
      buf += d.toString();
      const m = /LISTEN (\d+)/.exec(buf);
      if (m && !port) {
        port = Number(m[1]);
        clearTimeout(timer);
        resolve(port);
      }
    });
    backend.stderr.on('data', (d) => process.stderr.write('[engine] ' + d));
    backend.on('exit', (code) => {
      if (!port) reject(new Error('เครื่องยนต์ของแอปหยุดทำงาน (code ' + code + ')'));
      backend = null;
    });
  });
}

function postJSON(p, body) {
  return requestJSON('POST', p, body);
}

function requestJSON(method, p, body) {
  return new Promise((resolve, reject) => {
    const data = Buffer.from(body === undefined ? '' : JSON.stringify(body));
    const req = http.request(
      { host: '127.0.0.1', port, path: p, method, headers: { 'Content-Type': 'application/json', 'Content-Length': data.length } },
      (res) => {
        let out = '';
        res.on('data', (c) => (out += c));
        res.on('end', () => {
          let parsed = null;
          try {
            parsed = JSON.parse(out);
          } catch (_) {}
          if (res.statusCode >= 400) reject(new Error(parsed?.error?.message || 'HTTP ' + res.statusCode));
          else resolve(parsed);
        });
      },
    );
    req.on('error', reject);
    req.end(data);
  });
}

const engineApi = { get: (p) => requestJSON('GET', p), post: (p, b) => requestJSON('POST', p, b) };

const ACCOUNT_ID_RE = /^[a-f0-9]{24}$/;

async function proxyFor(accountId) {
  try {
    const o = await requestJSON('GET', `/api/accounts/${accountId}/options`);
    return (o && o.proxyUrl) || '';
  } catch (_) {
    return '';
  }
}

// Keep the computer awake while any account is live (electron power-guard.js: poll every 15 s,
// 'prevent-app-suspension' — the screen may still turn off).
let blockerId = -1;
let liveCount = 0;
function startPowerGuard() {
  setInterval(async () => {
    try {
      const r = await requestJSON('GET', '/api/live');
      liveCount = ((r && r.items) || []).length;
    } catch (_) {
      liveCount = 0;
    }
    if (liveCount > 0 && blockerId < 0) blockerId = powerSaveBlocker.start('prevent-app-suspension');
    if (liveCount === 0 && blockerId >= 0) {
      powerSaveBlocker.stop(blockerId);
      blockerId = -1;
    }
  }, 15000);
}
const partitionFor = (id) => 'persist:tt-' + id;

// Live monitor: the channels the shared reply account answers in, watched through that account's
// own storage (so TikTok shows the live without asking to sign in). One channel, or all of them.
async function openMonitor(handle) {
  let hub;
  try {
    hub = await requestJSON('GET', '/api/reply-hub');
  } catch (e) {
    return { ok: false, error: 'อ่านรายการช่องไม่ได้' };
  }
  const list = (hub && hub.monitor) || [];
  const acct = hub && hub.accountId && ACCOUNT_ID_RE.test(hub.accountId) ? hub.accountId : '';
  const part = acct ? partitionFor(acct) : 'persist:tt-monitor';
  if (acct) await keeper.applyProxy(part, await proxyFor(acct));
  if (handle == null) return monitor.openWall(list, part);
  const ch = list.find((c) => String(c.handle).toLowerCase() === String(handle).toLowerCase());
  if (!ch) return { ok: false, error: 'ช่องนี้ไม่ได้อยู่ในรายการที่บัญชีกลางตอบ' };
  return monitor.openOne({ handle: ch.handle, name: ch.name, partition: part });
}

// The browser identity every window sends. Electron's default carries the app's display name,
// which for us is Thai ("ผังไลฟ์/0.1.0"): non-ASCII text is not valid in a User-Agent header and
// TikTok's login does not keep a session for it. Like the original (whose name is plain ASCII,
// "Takra Rerun/0.1.47 ... Electron/33.4.11"), we keep the normal Electron form and only swap the
// name token for an ASCII one. We do NOT pretend to be plain Chrome: TikTok's checks compare the
// header with what the page itself reports, and a mismatch logs the session straight back out.
function asciiUserAgent(ua) {
  return ua.replace(/[^\x20-\x7E]+\/[0-9][^\s]*/g, 'PhangLive/' + app.getVersion()).replace(/[^\x20-\x7E]/g, '');
}
app.userAgentFallback = asciiUserAgent(app.userAgentFallback);

const CLICK_LOGIN_JS = `(function(){try{
  var sels=['[data-e2e="top-login-button"]','[data-e2e="nav-login-button"]','[data-e2e="login-button"]'];
  for(var i=0;i<sels.length;i++){var el=document.querySelector(sels[i]); if(el){el.click(); return true;}}
  return false;}catch(e){return false;}})()`;
const PROFILE_HANDLE_JS = `(function(){try{var a=document.querySelector('a[data-e2e="nav-profile"]');
  var h=a&&a.getAttribute('href'); var m=h&&h.match(/@([A-Za-z0-9._]{2,30})/); return m?m[1]:null;}catch(e){return null;}})()`;

async function clearTikTokCookies(ses) {
  try {
    const all = await ses.cookies.get({});
    await Promise.all(
      all
        .filter((c) => String(c.domain || '').replace(/^\./, '').endsWith('tiktok.com'))
        .map((c) => {
          const host = String(c.domain || '').replace(/^\./, '');
          return ses.cookies.remove((c.secure ? 'https://' : 'http://') + host + (c.path || '/'), c.name).catch(() => {});
        }),
    );
  } catch (_) {}
}

// Opens TikTok's own login page in a window with a private storage area for this account.
// Login is detected the way the original does it: the first request to *.tiktok.com whose Cookie
// header carries BOTH a non-empty sessionid and multi_sids. That exact header (plus the window's
// user agent) is handed straight to the engine, which encrypts and keeps it; it never reaches the
// UI. A cookie-jar poll is the fallback. Google/Facebook/Apple pop-ups open inside the same
// private storage so their login lands here too.
async function loginTikTok(accountId) {
  if (typeof accountId !== 'string' || !ACCOUNT_ID_RE.test(accountId)) return { ok: false, error: 'บัญชีไม่ถูกต้อง' };
  const part = partitionFor(accountId);
  const ses = session.fromPartition(part);
  const ua = app.userAgentFallback;
  ses.setUserAgent(ua);
  await keeper.applyProxy(part, await proxyFor(accountId));
  // Start from a clean slate so an old, expired login can't be picked up as "logged in".
  await ses.clearStorageData().catch(() => {});
  await clearTikTokCookies(ses);

  const childPrefs = { partition: part, contextIsolation: true, sandbox: true, nodeIntegration: false };
  const w = new BrowserWindow({
    width: 1160,
    height: 860,
    title: 'เข้าสู่ระบบ TikTok',
    autoHideMenuBar: true,
    webPreferences: childPrefs,
  });
  w.webContents.setAudioMuted(true);
  w.webContents.setWindowOpenHandler(() => ({
    action: 'allow',
    overrideBrowserWindowOptions: { width: 600, height: 720, autoHideMenuBar: true, webPreferences: childPrefs },
  }));
  w.webContents.on('did-create-window', (child) => {
    try {
      child.webContents.setAudioMuted(true);
    } catch (_) {}
  });

  let captured = null;
  const filter = { urls: ['*://*.tiktok.com/*', '*://tiktok.com/*'] };
  ses.webRequest.onSendHeaders(filter, (details) => {
    if (captured) return;
    const h = details.requestHeaders || {};
    const ck = h.Cookie || h.cookie || '';
    if (!/(^|;\s*)sessionid=[^;\s]/.test(ck) || !/(^|;\s*)multi_sids=[^;\s]/.test(ck)) return;
    captured = { cookie: ck, ua: h['User-Agent'] || h['user-agent'] || ua };
  });

  w.loadURL('https://www.tiktok.com/login').catch(() => {});

  return new Promise((resolve) => {
    let done = false;
    let clicked = false;
    const openedAt = Date.now();
    let fallbackSeen = 0;
    const finish = (r) => {
      if (done) return;
      done = true;
      clearInterval(tick);
      clearTimeout(deadline);
      try { ses.webRequest.onSendHeaders(filter, null); } catch (_) {}
      if (!w.isDestroyed()) w.close();
      resolve(r);
    };
    // Closing the window after logging in still counts: read the cookie jar one last time.
    w.on('closed', async () => {
      if (done) return;
      try {
        const saved = await saveFromJar();
        if (saved) return finish(saved);
      } catch (_) {}
      finish({ ok: false, error: 'ยังไม่พบการเข้าสู่ระบบ — ล็อกอินให้เสร็จจนเห็นหน้าฟีด แล้วค่อยปิดหน้าต่าง' });
    });
    const saveFromJar = async () => {
      const jar = await ses.cookies.get({ domain: 'tiktok.com' });
      const has = (n) => jar.some((c) => c.name === n && c.value);
      if (!has('sessionid') || !has('multi_sids')) return null;
      const byName = new Map();
      for (const c of jar) byName.set(c.name, c.value);
      const header = [...byName].map(([k, v]) => k + '=' + v).join('; ');
      await postJSON(`/api/accounts/${accountId}/cookie`, { cookie: (captured && captured.cookie) || header, userAgent: (captured && captured.ua) || ua, handle: '', verify: false });
      return { ok: true, cookieCount: byName.size };
    };
    const deadline = setTimeout(() => finish({ ok: false, error: 'หมดเวลารอเข้าสู่ระบบ (10 นาที) — ลองอีกครั้ง' }), 10 * 60 * 1000);

    const tick = setInterval(async () => {
      if (done || w.isDestroyed()) return;
      try {
        if (!clicked && !captured && Date.now() - openedAt < 20000) {
          clicked = await w.webContents.executeJavaScript(CLICK_LOGIN_JS).catch(() => false);
        }
        let header = captured && captured.cookie;
        let agent = (captured && captured.ua) || ua;
        if (!header) {
          // Fallback: read the cookie jar (covers logins whose next request we didn't see).
          const jar = await ses.cookies.get({ domain: 'tiktok.com' });
          const has = (n) => jar.some((c) => c.name === n && c.value);
          if (!has('sessionid') || !has('multi_sids')) return;
          if (!fallbackSeen) {
            fallbackSeen = Date.now();
            // Nudge the page so a real logged-in request fires and gets captured.
            w.webContents.loadURL('https://www.tiktok.com/foryou').catch(() => {});
            return;
          }
          if (Date.now() - fallbackSeen < 4000) return;
          const byName = new Map();
          for (const c of jar) byName.set(c.name, c.value);
          header = [...byName].map(([k, v]) => k + '=' + v).join('; ');
        }
        clearInterval(tick);
        // Give the landing page a moment, then read the @handle from its profile link.
        await new Promise((r) => setTimeout(r, 2500));
        const handle = w.isDestroyed() ? null : await w.webContents.executeJavaScript(PROFILE_HANDLE_JS).catch(() => null);
        await postJSON(`/api/accounts/${accountId}/cookie`, { cookie: header, userAgent: agent, handle: handle || '', verify: false });
        const count = header.split(';').filter((x) => x.includes('=')).length;
        finish({ ok: true, cookieCount: count });
      } catch (e) {
        finish({ ok: false, error: String((e && e.message) || e) });
      }
    }, 1000);
  });
}

// ---- Server URL + Stream key from TikTok's own LIVE Producer page ----
//
// TikTok hands an eligible account its Server URL and Stream key on LIVE Producer
// (livecenter.tiktok.com/producer). We open that page in the account's signed-in window and pick
// the two values up the moment TikTok shows them, two ways at once:
//   1. the page's own answers from TikTok (read through the window's debugger, JSON only), and
//   2. what's on screen (fields and text holding rtmp:// and the key).
// Then they're saved into the account (the key encrypted, like a pasted one). Nothing else is read,
// and only from this window, which the person opened.
const LIVE_PRODUCER_URL = 'https://livecenter.tiktok.com/producer';
const producerWins = new Map();

const SCAN_DOM_JS = `(function(){try{
  var out={inputs:[],text:''};
  var els=document.querySelectorAll('input,textarea');
  for(var i=0;i<els.length;i++){var e=els[i];var box=e.closest('div');var lab=(e.getAttribute('aria-label')||'')+' '+(e.placeholder||'')+' '+(e.name||'')+' '+(box&&box.parentElement?box.parentElement.innerText:'');
    out.inputs.push({v:String(e.value||''),l:lab.slice(0,160)});}
  out.text=(document.body&&document.body.innerText||'').slice(0,20000);
  return out;}catch(e){return {inputs:[],text:''};}})()`;

function unescapeJSONText(t) {
  return String(t)
    .replace(/\\u([0-9a-fA-F]{4})/g, (_m, h) => String.fromCharCode(parseInt(h, 16)))
    .replace(/\\\//g, '/');
}

// Split "rtmp://host/app/streamkey?x=y" into server "rtmp://host/app" and key "streamkey?x=y".
function splitPushURL(u) {
  const m = /^(rtmps?:\/\/[^/\s]+\/[^\s]*?)\/([^/\s]+)$/.exec(u);
  return m ? { server: m[1], key: m[2] } : null;
}

// Look through any text (a JSON answer or the page) for a push address and a stream key.
function findStreamTarget(raw) {
  const text = unescapeJSONText(raw);
  const found = {};
  const keyField = /"(?:stream_?key|streamKey|push_?key|key)"\s*:\s*"([^"\s]{8,})"/i.exec(text);
  if (keyField) found.key = keyField[1];
  const serverField = /"(?:server_?url|serverUrl|rtmp_?server|push_?server)"\s*:\s*"(rtmps?:\/\/[^"\s]+)"/i.exec(text);
  if (serverField) found.server = serverField[1].replace(/\/+$/, '');
  const urls = text.match(/rtmps?:\/\/[^\s"'<>\\]+/g) || [];
  if (!found.server && urls.length) {
    const full = urls.find((x) => splitPushURL(x) && /stream|live|push/i.test(x)) || urls[0];
    if (found.key && full.endsWith('/' + found.key)) found.server = full.slice(0, -found.key.length - 1);
    else if (found.key) found.server = full.replace(/\/+$/, '');
    else {
      const sp = splitPushURL(full);
      if (sp && sp.key.length >= 8 && /[0-9]/.test(sp.key)) Object.assign(found, sp);
      else found.server = full.replace(/\/+$/, '');
    }
  }
  return found;
}

function findInDom(scan) {
  const found = findStreamTarget(scan.text || '');
  for (const inp of scan.inputs || []) {
    const v = (inp.v || '').trim();
    if (!v) continue;
    if (/^rtmps?:\/\//i.test(v)) {
      if (!found.server) found.server = v.replace(/\/+$/, '');
    } else if (/(stream\s*key|คีย์|key)/i.test(inp.l || '') && v.length >= 8 && !/\s/.test(v)) {
      found.key = v;
    }
  }
  return found;
}

function maskKey(k) {
  return k.length <= 6 ? '••••' : k.slice(0, 3) + '•••' + k.slice(-3);
}

function fetchStreamKey(accountId) {
  if (typeof accountId !== 'string' || !ACCOUNT_ID_RE.test(accountId)) return Promise.resolve({ ok: false, error: 'บัญชีไม่ถูกต้อง' });
  const old = producerWins.get(accountId);
  if (old && !old.isDestroyed()) {
    old.focus();
    return Promise.resolve({ ok: false, error: 'หน้าต่าง LIVE Producer ของบัญชีนี้เปิดอยู่แล้ว' });
  }
  keeper.applyProxy(partitionFor(accountId), '').catch(() => {});
  proxyFor(accountId).then((p) => keeper.applyProxy(partitionFor(accountId), p));
  const w = new BrowserWindow({
    width: 1240,
    height: 880,
    title: 'TikTok LIVE Producer — กำลังรอ Server URL / Stream key',
    autoHideMenuBar: true,
    webPreferences: { partition: partitionFor(accountId), contextIsolation: true, sandbox: true },
  });
  producerWins.set(accountId, w);
  w.on('page-title-updated', (e) => e.preventDefault());
  w.webContents.setAudioMuted(true);
  w.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https:\/\/([a-z0-9-]+\.)*tiktok\.com\//i.test(url)) w.loadURL(url);
    else shell.openExternal(url);
    return { action: 'deny' };
  });

  const found = {};
  const merge = (f) => {
    if (f.server && !found.server) found.server = f.server;
    if (f.key && !found.key) found.key = f.key;
  };
  // 1) TikTok's own JSON answers to this page.
  const dbg = w.webContents.debugger;
  const jsonReqs = new Map();
  try {
    dbg.attach('1.3');
    dbg.sendCommand('Network.enable').catch(() => {});
    dbg.on('message', async (_e, method, params) => {
      try {
        if (method === 'Network.responseReceived') {
          const r = params.response || {};
          if (/tiktok\.com/i.test(r.url || '') && /json/i.test(r.mimeType || '')) jsonReqs.set(params.requestId, true);
        } else if (method === 'Network.loadingFinished' && jsonReqs.has(params.requestId)) {
          jsonReqs.delete(params.requestId);
          const b = await dbg.sendCommand('Network.getResponseBody', { requestId: params.requestId });
          const body = b.base64Encoded ? Buffer.from(b.body, 'base64').toString('utf8') : b.body;
          if (/rtmps?:\\?\/\\?\//i.test(body)) merge(findStreamTarget(body));
        }
      } catch (_) {}
    });
  } catch (_) {}

  w.loadURL(LIVE_PRODUCER_URL).catch(() => {});

  return new Promise((resolve) => {
    let done = false;
    const finish = (r) => {
      if (done) return;
      done = true;
      clearInterval(tick);
      clearTimeout(deadline);
      try { dbg.detach(); } catch (_) {}
      resolve(r);
    };
    const save = async () => {
      await requestJSON('PUT', `/api/accounts/${accountId}`, { rtmpUrl: found.server, streamKey: found.key, targetMode: 'rtmp' });
      try { if (!w.isDestroyed()) w.setTitle('TikTok LIVE Producer — บันทึก Server URL / Stream key แล้ว'); } catch (_) {}
      finish({ ok: true, server: found.server, keyHint: maskKey(found.key) });
    };
    // 2) What's on screen.
    const tick = setInterval(async () => {
      if (done || w.isDestroyed()) return;
      try {
        merge(findInDom(await w.webContents.executeJavaScript(SCAN_DOM_JS)));
        if (found.server && found.key) await save();
      } catch (e) {
        finish({ ok: false, error: String((e && e.message) || e) });
      }
    }, 1500);
    const deadline = setTimeout(() => finish({ ok: false, error: 'หมดเวลา 15 นาที — ยังไม่เห็น Server URL / Stream key บนหน้า LIVE Producer' }), 15 * 60 * 1000);
    w.on('closed', () => {
      producerWins.delete(accountId);
      if (found.server && found.key && !done) {
        save().catch((e) => finish({ ok: false, error: String(e.message || e) }));
        return;
      }
      finish({
        ok: false,
        partial: !!(found.server || found.key),
        error: found.server || found.key
          ? 'เจอค่าไม่ครบ (ได้แค่ ' + (found.server ? 'Server URL' : 'Stream key') + ') — คัดลอกส่วนที่ขาดมาวางเองได้'
          : 'ไม่พบ Server URL / Stream key บนหน้า LIVE Producer — บัญชีนี้อาจยังไม่ได้สิทธิ์ไลฟ์ผ่านโปรแกรมภายนอก',
      });
    });
  });
}

async function logoutTikTok(accountId) {
  if (typeof accountId !== 'string' || !ACCOUNT_ID_RE.test(accountId)) return;
  await session.fromPartition(partitionFor(accountId)).clearStorageData();
}

function registerIpc() {
  ipcMain.handle('phang:pickVideos', async () => {
    const r = await dialog.showOpenDialog(win, {
      title: 'เลือกวิดีโอ',
      properties: ['openFile', 'multiSelections'],
      filters: [{ name: 'วิดีโอ', extensions: ['mp4'] }],
    });
    return r.canceled ? [] : r.filePaths;
  });
  ipcMain.handle('phang:loginTikTok', (_e, id) => loginTikTok(id));
  ipcMain.handle('phang:logoutTikTok', (_e, id) => logoutTikTok(id));
  ipcMain.handle('phang:fetchStreamKey', (_e, id) => fetchStreamKey(id));
  ipcMain.handle('phang:importProducts', async (_e, id) => {
    if (typeof id !== 'string' || !ACCOUNT_ID_RE.test(id)) return { ok: false, error: 'บัญชีไม่ถูกต้อง' };
    return keeper.importProducts(id, await proxyFor(id));
  });
  ipcMain.handle('phang:showReplyHub', (_e, sid) => (typeof sid === 'string' && /^[\w-]{1,64}$/.test(sid) ? keeper.showHub(sid) : { ok: false, error: 'ไลฟ์ไม่ถูกต้อง' }));
  ipcMain.handle('phang:monitorLive', (_e, handle) => openMonitor(handle));
  ipcMain.handle('phang:monitorWall', () => openMonitor(null));
  ipcMain.handle('phang:pickImage', async () => {
    const r = await dialog.showOpenDialog(win, { title: 'เลือกรูปภาพซ้อน', properties: ['openFile'], filters: [{ name: 'รูปภาพ', extensions: ['png', 'jpg', 'jpeg', 'webp'] }] });
    return r.canceled ? '' : r.filePaths[0];
  });
  ipcMain.handle('phang:openDataFolder', () => shell.openPath(path.join(app.getPath('userData'), 'data')));
  ipcMain.handle('phang:openExternal', (_e, url) => {
    if (typeof url === 'string' && /^https:\/\//.test(url)) shell.openExternal(url);
  });
}

async function takeScreenshot(file) {
  // Let the page draw about 120 frames before capturing.
  await win.webContents.executeJavaScript(
    'new Promise(r => { let n = 0; const f = () => (++n >= 120 ? r(n) : requestAnimationFrame(f)); requestAnimationFrame(f); })',
  );
  await new Promise((r) => setTimeout(r, 300));
  const img = await win.webContents.capturePage();
  const out = path.resolve(file);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, img.toPNG());
  console.log('screenshot saved: ' + out);
}

async function createWindow() {
  win = new BrowserWindow({
    width: 1360,
    height: 860,
    minWidth: 900,
    minHeight: 600,
    title: 'ผังไลฟ์',
    backgroundColor: '#f6f7fb',
    show: !SCREENSHOT,
    paintWhenInitiallyHidden: true,
    webPreferences: { preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https:\/\//.test(url)) shell.openExternal(url);
    return { action: 'deny' };
  });
  // Ask before closing while lives are on air (the original's DesktopCloseGuard).
  win.on('close', (e) => {
    if (SCREENSHOT || quitting || liveCount === 0) return;
    const choice = dialog.showMessageBoxSync(win, {
      type: 'warning',
      buttons: ['ยกเลิก', 'ปิดแอปและหยุดไลฟ์ทั้งหมด'],
      defaultId: 0,
      cancelId: 0,
      message: `ตอนนี้มีไลฟ์อยู่ ${liveCount} ห้อง`,
      detail: 'ถ้าปิดแอป ไลฟ์ทุกห้องจะหยุด',
    });
    if (choice === 0) e.preventDefault();
  });
  try {
    await startBackend();
    keeper.start(engineApi);
    startPowerGuard();
    await win.loadURL(`http://127.0.0.1:${port}/` + (process.env.PHANGLIVE_ROUTE ? '#/' + process.env.PHANGLIVE_ROUTE : ''));
  } catch (e) {
    const msg = String((e && e.message) || e).replace(/[<>&]/g, '');
    await win.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(
      `<body style="font-family:sans-serif;padding:40px;background:#f6f7fb"><h2>ผังไลฟ์เปิดไม่สำเร็จ</h2><p>${msg}</p></body>`));
  }
  if (SCREENSHOT) {
    try {
      await takeScreenshot(SCREENSHOT);
    } catch (e) {
      console.error('screenshot failed:', e);
      process.exitCode = 1;
    }
    app.quit();
  }
}

function stopBackend() {
  if (!backend) return Promise.resolve();
  return new Promise((resolve) => {
    const b = backend;
    const t = setTimeout(() => {
      try { b.kill('SIGKILL'); } catch (_) {}
      resolve();
    }, 5000);
    b.once('exit', () => {
      clearTimeout(t);
      resolve();
    });
    try { b.kill('SIGTERM'); } catch (_) { resolve(); }
  });
}

let quitting = false;
app.on('before-quit', (e) => {
  if (quitting || !backend) return;
  e.preventDefault();
  quitting = true;
  stopBackend().then(() => app.quit());
});

app.whenReady().then(() => {
  registerIpc();
  createWindow();
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on('window-all-closed', () => app.quit());
