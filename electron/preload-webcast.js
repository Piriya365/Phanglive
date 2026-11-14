// Runs inside the hidden live-helper window (a TikTok Shop page signed in as the account).
// Forwards TikTok's live chat frames (the page's own WebSocket and /webcast/im/fetch answers) to
// the main process as raw bytes, where they are decoded. Same approach as the original's
// preload-webcast.js; written fresh here. Nothing is sent anywhere else.
const { ipcRenderer } = require('electron');

const WS_RE = /webcast|im-ws|\/im\//i;
const MAX = 8 * 1024 * 1024;

function forward(channel, buf) {
  try {
    if (buf && buf.byteLength > 0 && buf.byteLength <= MAX) ipcRenderer.send(channel, buf);
  } catch (_) {}
}

try {
  const NativeWS = window.WebSocket;
  window.WebSocket = new Proxy(NativeWS, {
    construct(target, args) {
      const ws = Reflect.construct(target, args);
      if (WS_RE.test(String(args[0] || ''))) {
        ws.addEventListener('message', (ev) => {
          const d = ev.data;
          if (d instanceof ArrayBuffer) forward('phang:ws-frame', d);
          else if (d instanceof Blob) d.arrayBuffer().then((b) => forward('phang:ws-frame', b)).catch(() => {});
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
        p.then((res) => res.clone().arrayBuffer().then((b) => forward('phang:im-fetch', b))).catch(() => {});
      }
    } catch (_) {}
    return p;
  };
} catch (_) {}
