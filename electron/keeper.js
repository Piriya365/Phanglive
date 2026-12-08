// ผังไลฟ์ live helper. For every live account that is signed in to TikTok it keeps a hidden
// TikTok Shop window (the account's own private storage) and, like the original's oracle.js:
//   - reads the live chat and viewer count from the page's own chat frames,
//   - sends replies (keyword / AI / typed) and pins products through the page itself, so TikTok
//     sees the seller's normal web session sign the request,
//   - reads sales (GMV) from the shop's live insights page,
//   - imports the product basket from the shop's product-set page on request.
// Everything goes to and from the local engine only. Written fresh from the evidence in
// MECHANICS.md; UNVERIFIED against a real TikTok live (needs an eligible account airing).

const { app, BrowserWindow, ipcMain, session } = require('electron');
const path = require('node:path');
const zlib = require('node:zlib');

let tlc = null;
try {
  tlc = require('tiktok-live-connector');
} catch (_) {
  tlc = null;
}

const DASHBOARD_URL = 'https://shop.tiktok.com/streamer/live/product/dashboard';
const PRODUCT_SET_URL = 'https://shop.tiktok.com/streamer/live/product/set';
const POLL_MS = 3000; // estimated: how often the helper checks the engine
const MAX_FRAME = 8 * 1024 * 1024;

let api = null; // { get(path), post(path, body) }
const partitionFor = (id) => 'persist:tt-' + id;

const helpers = new Map(); // accountId -> { win, gmvWin, sessionId, base, roomId, gmvReq, gmvTimer, readChat }
const wcToAccount = new Map();
// Shared reply account: one viewer page of each chosen live, all in that one account's storage.
const hubs = new Map(); // sessionId -> { win, sessionId, handle, hubAccountId, roomId, busy }
const wcToHub = new Map();
let quitting = false;
try { app.on('before-quit', () => { quitting = true; }); } catch (_) {}
let busy = false;

// ---------- chat decoding ----------

function extractChats(messages) {
  const out = [];
  for (const m of messages || []) {
    if (!m || !m.decodedData || m.decodedData.type !== 'WebcastChatMessage') continue;
    let d;
    try {
      d = tlc.simplifyObject('WebcastChatMessage', m.decodedData.data);
    } catch (_) {
      d = m.decodedData.data || {};
    }
    const text = String(d.comment || '').trim();
    if (!text) continue;
    const user = String(d.nickname || d.uniqueId || '?').slice(0, 40);
    const who = d.user || {};
    const uniqueId = String(d.uniqueId || who.uniqueId || '');
    out.push({ id: 'm' + String(d.msgId || (d.common && d.common.msgId) || user + '|' + text), user, text: text.slice(0, 300), uniqueId });
  }
  return out;
}

function extractViewers(messages) {
  let v = null;
  for (const m of messages || []) {
    if (!m || !m.decodedData || m.decodedData.type !== 'WebcastRoomUserSeqMessage') continue;
    const d = m.decodedData.data || {};
    v = { viewerCount: Number(d.viewerCount) || 0, totalUser: Number(d.totalUser) || 0 };
  }
  return v;
}

function extractRoomId(messages) {
  for (const m of messages || []) {
    const c = m && m.decodedData && m.decodedData.data && m.decodedData.data.common;
    if (c && c.roomId && String(c.roomId) !== '0') return String(c.roomId);
  }
  return '';
}

async function onFrame(sender, raw, kind) {
  const hubSid = wcToHub.get(sender.id);
  const accountId = wcToAccount.get(sender.id);
  const h = hubSid ? hubs.get(hubSid) : accountId && helpers.get(accountId);
  if (!h || !tlc) return;
  if (!hubSid && h.readChat === false) return; // the shared reply account reads this live's chat
  const len = raw && (raw.byteLength != null ? raw.byteLength : raw.length);
  if (!len || len > MAX_FRAME) return;
  try {
    let buf = Buffer.from(raw);
    let messages = [];
    if (kind === 'ws') {
      const d = await tlc.deserializeWebSocketMessage(buf);
      messages = (d && d.protoMessageFetchResult && d.protoMessageFetchResult.messages) || [];
    } else {
      if (buf[0] === 0x1f && buf[1] === 0x8b) {
        try { buf = zlib.gunzipSync(buf); } catch (_) {}
      }
      const r = tlc.deserializeMessage('ProtoMessageFetchResult', buf);
      messages = (r && r.messages) || [];
    }
    const chats = extractChats(messages);
    const viewers = extractViewers(messages);
    const roomId = extractRoomId(messages);
    if (roomId && !h.roomId) h.roomId = roomId;
    if (chats.length || viewers || roomId) {
      await api.post('/api/keeper/chat', { sessionId: h.sessionId, via: hubSid ? 'hub' : undefined, roomId: roomId || undefined, messages: chats, viewers: viewers || undefined });
    }
  } catch (_) {}
}

let ipcReady = false;
function registerIpc() {
  if (ipcReady) return;
  ipcReady = true;
  ipcMain.on('phang:ws-frame', (e, raw) => onFrame(e.sender, raw, 'ws'));
  ipcMain.on('phang:im-fetch', (e, raw) => onFrame(e.sender, raw, 'fetch'));
}

// ---------- in-page requests (the page signs them) ----------

function inPagePost(url, body) {
  return `(async()=>{try{
    const r=await fetch(${JSON.stringify(url)},{method:'POST',headers:{'content-type':'application/json'},credentials:'include',body:${JSON.stringify(JSON.stringify(body))}});
    const t=await r.text();let j=null;try{j=JSON.parse(t);}catch(_){}
    return{ok:!!(j&&(j.code===0||j.code==='0')),code:j?j.code:null,msg:(j&&(j.message||j.msg))||'',http:r.status};
  }catch(e){return{ok:false,msg:String(e&&e.message||e)};}})()`;
}

// streamer_desktop/<anything> → streamer_desktop/<path>, keeping the page's signed query.
function swapPath(base, tail) {
  try {
    const u = new URL(base);
    u.pathname = u.pathname.replace(/streamer_desktop\/.*/, 'streamer_desktop/' + tail);
    return u.toString();
  } catch (_) {
    return null;
  }
}

function randomKey() {
  const a = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
  return Array.from({ length: 10 }, () => a[Math.floor(Math.random() * a.length)]).join('');
}

async function drainOutbox(accountId, h) {
  const out = await api.get('/api/keeper/outbox?sessionId=' + encodeURIComponent(h.sessionId));
  const items = (out && out.items) || [];
  const roomId = (out && out.roomId) || h.roomId;
  for (const it of items) {
    let res = { ok: false, msg: 'ยังไม่พบที่อยู่ส่งของหน้า TikTok Shop' };
    if (h.base && roomId && h.win && !h.win.isDestroyed()) {
      try {
        if (it.kind === 'reply') {
          const body = { content: it.text, meta: { source: 2, app_id: 253642, room_id: String(roomId), ec_streamer_key: randomKey() }, client_start_time_stamp_millisecond: String(Date.now()) };
          res = await h.win.webContents.executeJavaScript(inPagePost(swapPath(h.base, 'message/chat'), body));
        } else if (it.kind === 'pin' || it.kind === 'unpin') {
          const body = { room_id: String(roomId), product_id: String(it.productId), op: it.kind === 'unpin' ? 2 : 1 };
          res = await h.win.webContents.executeJavaScript(inPagePost(swapPath(h.base, 'live_product/pin'), body));
        }
      } catch (e) {
        res = { ok: false, msg: String((e && e.message) || e) };
      }
    }
    await api.post('/api/keeper/result', { sessionId: h.sessionId, id: it.id, kind: it.kind, productId: it.productId, ok: !!res.ok, error: res.ok ? '' : res.msg || 'code ' + res.code });
  }
}

// ---------- sales (GMV) ----------

// Finds the sales number in the insights answer: the first numeric field whose name mentions gmv.
function findGmv(obj) {
  let best = null;
  const walk = (v, depth) => {
    if (!v || depth > 8 || best) return;
    if (Array.isArray(v)) return v.forEach((x) => walk(x, depth + 1));
    if (typeof v !== 'object') return;
    for (const [k, x] of Object.entries(v)) {
      if (best) return;
      if (/gmv/i.test(k)) {
        if (typeof x === 'number') best = { value: x };
        else if (typeof x === 'string' && /^[\d.,]+$/.test(x)) best = { value: Number(x.replace(/,/g, '')) };
        else if (x && typeof x === 'object') {
          const amt = x.amount ?? x.value ?? x.val ?? x.real_value;
          if (amt != null && !isNaN(Number(amt))) best = { value: Number(amt), text: x.amount_formatted || x.format_value || x.formatted || '' };
        }
      }
    }
    for (const x of Object.values(v)) walk(x, depth + 1);
  };
  walk(obj, 0);
  return best;
}

function startGmv(accountId, h, part, pollSeconds) {
  if (h.gmvWin || !h.roomId) return;
  const w = new BrowserWindow({ show: false, webPreferences: { partition: part, contextIsolation: true, sandbox: true } });
  h.gmvWin = w;
  w.webContents.setAudioMuted(true);
  w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  const dbg = w.webContents.debugger;
  const pending = new Map();
  try {
    dbg.attach('1.3');
    dbg.sendCommand('Network.enable').catch(() => {});
    dbg.on('message', async (_e, method, p) => {
      try {
        if (method === 'Network.requestWillBeSent' && /insights\/workbench\/live\/detail\/core\/stats/.test(p.request.url)) {
          h.gmvReq = h.gmvReq || { url: p.request.url, body: p.request.postData || '' };
          pending.set(p.requestId, true);
        } else if (method === 'Network.loadingFinished' && pending.has(p.requestId)) {
          pending.delete(p.requestId);
          const b = await dbg.sendCommand('Network.getResponseBody', { requestId: p.requestId });
          const g = findGmv(JSON.parse(b.base64Encoded ? Buffer.from(b.body, 'base64').toString('utf8') : b.body));
          if (g) await api.post('/api/keeper/gmv', { sessionId: h.sessionId, gmv: g.value, text: g.text || '' });
        }
      } catch (_) {}
    });
  } catch (_) {}
  w.loadURL('https://shop.tiktok.com/workbench/live/overview?room_id=' + encodeURIComponent(h.roomId) + '&region=TH').catch(() => {});
  // Re-ask the same signed question every few seconds (gmv.(*Poller).Run: every 5 s).
  h.gmvTimer = setInterval(async () => {
    if (!h.gmvReq || w.isDestroyed()) return;
    try {
      const js = `(async()=>{try{const r=await fetch(${JSON.stringify(h.gmvReq.url)},{method:'POST',credentials:'include',headers:{'content-type':'application/json'},body:${JSON.stringify(h.gmvReq.body)}});return await r.text();}catch(e){return '';}})()`;
      const t = await w.webContents.executeJavaScript(js);
      const g = t ? findGmv(JSON.parse(t)) : null;
      if (g) await api.post('/api/keeper/gmv', { sessionId: h.sessionId, gmv: g.value, text: g.text || '' });
    } catch (_) {}
  }, (pollSeconds || 5) * 1000);
}

// ---------- window lifecycle ----------

async function applyProxy(part, proxyUrl) {
  try {
    await session.fromPartition(part).setProxy(proxyUrl ? { proxyRules: proxyUrl } : { mode: 'direct' });
  } catch (_) {}
}

async function ensureHelper(item) {
  let h = helpers.get(item.accountId);
  if (h && h.sessionId === item.sessionId && h.win && !h.win.isDestroyed()) {
    h.readChat = item.readChat !== false;
    if (item.roomId && !h.roomId) h.roomId = item.roomId;
    if (h.roomId && !h.gmvWin) startGmv(item.accountId, h, partitionFor(item.accountId), item.gmvPollSeconds);
    return h;
  }
  closeHelper(item.accountId);
  registerIpc();
  const part = partitionFor(item.accountId);
  await applyProxy(part, item.proxyUrl);
  const ses = session.fromPartition(part);
  h = { sessionId: item.sessionId, roomId: item.roomId || '', base: '', win: null, gmvWin: null, gmvTimer: null, gmvReq: null, readChat: item.readChat !== false };
  helpers.set(item.accountId, h);
  // Capture a signed streamer_desktop request so replies and pins reuse its query.
  try {
    ses.webRequest.onSendHeaders({ urls: ['*://shop.tiktok.com/api/v1/streamer_desktop/*'] }, (d) => {
      const cur = helpers.get(item.accountId);
      if (!cur) return;
      if (!cur.base || /live_product\//.test(d.url)) cur.base = d.url;
      try {
        const rid = new URL(d.url).searchParams.get('room_id');
        if (rid && /^\d+$/.test(rid) && !cur.roomId) {
          cur.roomId = rid;
          api.post('/api/keeper/room', { sessionId: cur.sessionId, roomId: rid });
        }
      } catch (_) {}
    });
  } catch (_) {}
  const w = new BrowserWindow({
    show: false,
    webPreferences: { partition: part, preload: path.join(__dirname, 'preload-webcast.js'), contextIsolation: false, sandbox: false, nodeIntegration: false },
  });
  h.win = w;
  wcToAccount.set(w.webContents.id, item.accountId);
  w.webContents.setAudioMuted(true);
  w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  w.webContents.on('render-process-gone', () => {
    try { w.destroy(); } catch (_) {}
  });
  w.loadURL(DASHBOARD_URL).catch(() => {});
  return h;
}

function closeHelper(accountId) {
  const h = helpers.get(accountId);
  if (!h) return;
  helpers.delete(accountId);
  if (h.gmvTimer) clearInterval(h.gmvTimer);
  for (const w of [h.win, h.gmvWin]) {
    if (w && !w.isDestroyed()) {
      wcToAccount.delete(w.webContents.id);
      try { w.destroy(); } catch (_) {}
    }
  }
  try { session.fromPartition(partitionFor(accountId)).webRequest.onSendHeaders(null); } catch (_) {}
}


// ---------- shared reply account (one account answering in several lives) ----------

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Finds the live page's comment box (TikTok's own page), clears it and focuses it.
// UNVERIFIED against a real live: the box is looked up by its editable role, not a fixed class.
const FOCUS_COMMENT_JS = `(()=>{try{
  const vis=(el)=>{const r=el.getBoundingClientRect();const st=getComputedStyle(el);return r.width>20&&r.height>8&&st.visibility!=='hidden'&&st.display!=='none';};
  const sel='[data-e2e*="comment"] [contenteditable="true"],[data-e2e*="comment"] [contenteditable="plaintext-only"],[data-e2e*="chat"] [contenteditable],div[contenteditable="plaintext-only"],div[contenteditable="true"][placeholder],div[contenteditable="true"],textarea';
  const list=[...document.querySelectorAll(sel)].filter(vis);
  const el=list[list.length-1];
  if(!el){const login=/login|เข้าสู่ระบบ|log in/i.test(document.body?document.body.innerText.slice(0,4000):'');return{ok:false,msg:login?'บัญชีตอบกลางยังไม่ได้เข้าสู่ระบบ TikTok ในหน้านี้':'ไม่พบช่องพิมพ์คอมเมนต์ (ไลฟ์อาจยังไม่ขึ้น หรือช่องนี้ปิดคอมเมนต์)'};}
  el.focus();
  if(el.tagName==='TEXTAREA'){el.select();}else{const r=document.createRange();r.selectNodeContents(el);const s=getSelection();s.removeAllRanges();s.addRange(r);}
  document.execCommand('delete');
  return{ok:true};
}catch(e){return{ok:false,msg:String(e&&e.message||e)};}})()`;

const COMMENT_LEFT_JS = `(()=>{const el=document.activeElement;if(!el)return'';return String(el.tagName==='TEXTAREA'?el.value:el.innerText||'').trim();})()`;

// Types one comment the way a person would: focus the box, insert the text, press Enter.
async function typeComment(win, text) {
  const wc = win.webContents;
  const f = await wc.executeJavaScript(FOCUS_COMMENT_JS);
  if (!f || !f.ok) return { ok: false, msg: (f && f.msg) || 'ไม่พบช่องพิมพ์คอมเมนต์' };
  await sleep(250);
  await wc.insertText(text);
  await sleep(400 + Math.floor(Math.random() * 500));
  wc.sendInputEvent({ type: 'keyDown', keyCode: 'Enter' });
  wc.sendInputEvent({ type: 'char', keyCode: '\r' });
  wc.sendInputEvent({ type: 'keyUp', keyCode: 'Enter' });
  await sleep(1500);
  const left = await wc.executeJavaScript(COMMENT_LEFT_JS);
  if (left && left.length) return { ok: false, msg: 'พิมพ์แล้วแต่ TikTok ไม่รับคอมเมนต์ (ช่องยังค้างข้อความ)' };
  return { ok: true };
}

async function drainHub(h) {
  if (h.busy || !h.win || h.win.isDestroyed()) return;
  h.busy = true;
  try {
    const out = await api.get('/api/keeper/outbox?via=hub&sessionId=' + encodeURIComponent(h.sessionId));
    for (const it of (out && out.items) || []) {
      let res;
      try {
        res = await typeComment(h.win, it.text);
      } catch (e) {
        res = { ok: false, msg: String((e && e.message) || e) };
      }
      await api.post('/api/keeper/result', { sessionId: h.sessionId, id: it.id, kind: 'reply', ok: !!res.ok, error: res.ok ? '' : res.msg });
    }
  } catch (_) {
  } finally {
    h.busy = false;
  }
}

async function ensureHub(item) {
  let h = hubs.get(item.sessionId);
  if (h && h.hubAccountId === item.hubAccountId && h.handle === item.handle && h.win && !h.win.isDestroyed()) return h;
  closeHub(item.sessionId);
  registerIpc();
  const part = partitionFor(item.hubAccountId);
  await applyProxy(part, item.proxyUrl);
  h = { win: null, sessionId: item.sessionId, handle: item.handle, hubAccountId: item.hubAccountId, roomId: '', busy: false };
  hubs.set(item.sessionId, h);
  const w = new BrowserWindow({
    show: false,
    width: 1100,
    height: 820,
    title: 'บัญชีตอบกลาง — @' + item.handle,
    autoHideMenuBar: true,
    webPreferences: { partition: part, preload: path.join(__dirname, 'preload-webcast.js'), contextIsolation: false, sandbox: false, nodeIntegration: false, backgroundThrottling: false },
  });
  h.win = w;
  wcToHub.set(w.webContents.id, item.sessionId);
  w.webContents.setAudioMuted(true);
  w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  w.on('close', (e) => {
    // Closing the window the seller opened to look only hides it; the live keeps being answered.
    if (!quitting && hubs.get(item.sessionId) === h) {
      e.preventDefault();
      w.hide();
    }
  });
  w.webContents.on('render-process-gone', () => {
    try { w.destroy(); } catch (_) {}
  });
  w.loadURL('https://www.tiktok.com/@' + encodeURIComponent(item.handle) + '/live').catch(() => {});
  return h;
}

function closeHub(sessionId) {
  const h = hubs.get(sessionId);
  if (!h) return;
  hubs.delete(sessionId);
  if (h.win && !h.win.isDestroyed()) {
    wcToHub.delete(h.win.webContents.id);
    try { h.win.destroy(); } catch (_) {}
  }
}

// Shows (or hides) the shared reply account's page for one live, so the seller can see it.
function showHub(sessionId) {
  const h = hubs.get(sessionId);
  if (!h || !h.win || h.win.isDestroyed()) return { ok: false, error: 'ยังไม่ได้เปิดหน้าของบัญชีตอบกลางสำหรับไลฟ์นี้' };
  if (h.win.isVisible()) h.win.hide();
  else h.win.show();
  return { ok: true, visible: h.win.isVisible() };
}

async function tick() {
  if (busy) return;
  busy = true;
  try {
    const st = await api.get('/api/keeper/state');
    const items = (st && st.items) || [];
    const live = new Set(items.map((i) => i.accountId));
    for (const id of [...helpers.keys()]) if (!live.has(id)) closeHelper(id);
    for (const it of items) {
      const h = await ensureHelper(it);
      await drainOutbox(it.accountId, h);
    }
    const hubItems = (st && st.hub) || [];
    const hubLive = new Set(hubItems.map((i) => i.sessionId));
    for (const sid of [...hubs.keys()]) if (!hubLive.has(sid)) closeHub(sid);
    for (const it of hubItems) {
      const h = await ensureHub(it);
      drainHub(h); // runs on its own; the engine spaces comments across every live
    }
  } catch (_) {
  } finally {
    busy = false;
  }
}

// ---------- product basket import ----------

function importProducts(accountId, proxyUrl) {
  const part = partitionFor(accountId);
  return new Promise(async (resolve) => {
    await applyProxy(part, proxyUrl);
    const w = new BrowserWindow({ show: false, webPreferences: { partition: part, contextIsolation: true, sandbox: true } });
    w.webContents.setAudioMuted(true);
    w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
    const found = new Map();
    let setListUrl = '';
    const harvest = (obj) => {
      const walk = (v, d) => {
        if (!v || d > 8) return;
        if (Array.isArray(v)) return v.forEach((x) => walk(x, d + 1));
        if (typeof v !== 'object') return;
        const pid = v.product_id;
        if ((typeof pid === 'string' || typeof pid === 'number') && /^\d{3,25}$/.test(String(pid))) {
          const c = v.cover;
          const image = (c && c.url_list && c.url_list[0]) || (typeof c === 'string' ? c : '') || (v.image && v.image.url_list && v.image.url_list[0]) || '';
          const title = v.title || v.product_name || v.name || '';
          if (!found.has(String(pid)) || title) found.set(String(pid), { productId: String(pid), title: String(title), price: String(v.format_price || v.price_str || v.price || ''), image: String(image) });
          return;
        }
        Object.values(v).forEach((x) => walk(x, d + 1));
      };
      walk(obj, 0);
    };
    const dbg = w.webContents.debugger;
    const pending = new Map();
    try {
      dbg.attach('1.3');
      dbg.sendCommand('Network.enable').catch(() => {});
      dbg.on('message', async (_e, method, p) => {
        try {
          if (method === 'Network.responseReceived' && /shop\.tiktok\.com\/api\//.test(p.response.url) && /json/i.test(p.response.mimeType || '')) {
            pending.set(p.requestId, p.response.url);
            if (/pc_product_set\/list/.test(p.response.url) && !setListUrl) setListUrl = p.response.url;
          } else if (method === 'Network.loadingFinished' && pending.has(p.requestId)) {
            pending.delete(p.requestId);
            const b = await dbg.sendCommand('Network.getResponseBody', { requestId: p.requestId });
            harvest(JSON.parse(b.base64Encoded ? Buffer.from(b.body, 'base64').toString('utf8') : b.body));
          }
        } catch (_) {}
      });
    } catch (_) {}
    w.loadURL(PRODUCT_SET_URL).catch(() => {});
    // Then page through every set's items with the page's own signed list address
    // (path pc_product_set/list → pc_product_set_item/list, as the original does).
    const pullSets = `(async(SLU)=>{const out=[];try{
      const fj=async(u)=>{try{const r=await fetch(u,{credentials:'include',cache:'no-store'});return await r.json();}catch(_){return null;}};
      const sets=await fj(SLU);const list=[];const walk=(v,d)=>{if(!v||d>6)return;if(Array.isArray(v))return v.forEach(x=>walk(x,d+1));if(typeof v!=='object')return;if(v.product_set_id!=null)list.push(String(v.product_set_id));Object.values(v).forEach(x=>walk(x,d+1));};walk(sets,0);
      for(const id of [...new Set(list)].slice(0,30)){let cursor=0;for(let page=0;page<20;page++){const u=new URL(SLU);u.pathname=u.pathname.replace('pc_product_set/list','pc_product_set_item/list');
        u.searchParams.set('type','2');u.searchParams.set('product_set_id',id);u.searchParams.set('count','50');u.searchParams.set('cursor',String(cursor));u.searchParams.set('request_from','1');u.searchParams.set('_ts',String(Date.now()));
        const j=await fj(u.toString());if(!j||!j.data)break;out.push(j.data);if(j.data.next_cursor==null||j.data.next_cursor===cursor||j.data.has_more===false)break;cursor=j.data.next_cursor;}}
    }catch(_){}return out;})`;
    const started = Date.now();
    const timer = setInterval(async () => {
      if (w.isDestroyed()) return;
      if (setListUrl || Date.now() - started > 25000) {
        clearInterval(timer);
        if (setListUrl) {
          try { harvest(await w.webContents.executeJavaScript(pullSets + '(' + JSON.stringify(setListUrl) + ')')); } catch (_) {}
        }
        const list = [...found.values()];
        try { dbg.detach(); } catch (_) {}
        try { w.destroy(); } catch (_) {}
        if (!list.length) return resolve({ ok: false, error: 'ไม่พบสินค้า — ตรวจว่าบัญชีนี้เข้าสู่ระบบ TikTok Shop แล้วและมีชุดสินค้า (Product set) ในหน้า LIVE' });
        try {
          const r = await api.post('/api/accounts/' + accountId + '/products/import', { products: list, replace: true });
          resolve({ ok: true, count: r && r.imported });
        } catch (e) {
          resolve({ ok: false, error: String((e && e.message) || e) });
        }
      }
    }, 1500);
  });
}

function start(engineApi) {
  api = engineApi;
  setInterval(tick, POLL_MS);
}

module.exports = { start, importProducts, applyProxy, showHub, _internal: { extractChats, extractViewers, findGmv, swapPath } };
