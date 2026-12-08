#!/usr/bin/env node
// Generates the golden fixtures for crates/phang-webcast.
//
//   node crates/phang-webcast/tests/js/gen-fixtures.js
//
// - ENCODES synthetic frames with the installed npm package tiktok-live-connector
//   (node_modules/tiktok-live-connector, 2.1.1-beta1, MIT License).
// - DECODES them by running the real decode code of electron/keeper.js (the section from
//   "// ---------- chat decoding ----------" up to "let ipcReady": extractChats, extractViewers,
//   extractRoomId, onFrame) with stubbed Electron state, and records what keeper.js would POST to
//   /api/keeper/chat.
// - Writes tests/fixtures/cases.json. The Rust tests only read that file; Node is needed only to
//   regenerate it.
//
// All data is synthetic. No network.
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');

const CRATE = path.resolve(__dirname, '..', '..');
const REPO = path.resolve(CRATE, '..', '..');
const OUT = path.join(CRATE, 'tests', 'fixtures', 'cases.json');

const tlc = require(path.join(REPO, 'node_modules', 'tiktok-live-connector'));
const tlcPkg = require(path.join(REPO, 'node_modules', 'tiktok-live-connector', 'package.json'));

// ---------- load keeper.js decode section ----------

const keeperSrc = fs.readFileSync(path.join(REPO, 'electron', 'keeper.js'), 'utf8');
const START = '// ---------- chat decoding ----------';
const END = 'let ipcReady';
const s = keeperSrc.indexOf(START);
const e = keeperSrc.indexOf(END);
if (s < 0 || e < 0 || e <= s) throw new Error('keeper.js decode section not found');
const maxMatch = keeperSrc.match(/const MAX_FRAME = ([^;]+);/);
if (!maxMatch) throw new Error('MAX_FRAME not found in keeper.js');
const MAX_FRAME = Number(new Function('return (' + maxMatch[1] + ')')());
const makeKeeper = new Function(
  'tlc', 'zlib', 'MAX_FRAME', 'wcToHub', 'wcToAccount', 'hubs', 'helpers', 'api',
  keeperSrc.slice(s, e) + '\nreturn { onFrame };',
);

// Runs keeper.js onFrame on `raw`; returns { outcome, body }.
//   outcome "error"   = a tlc decode call threw (keeper swallows it, posts nothing)
//   outcome "nothing" = decoded fine but nothing to post
//   outcome "posted"  = body is what keeper POSTs to /api/keeper/chat
async function runKeeper(raw, kind, viaHub) {
  let threw = null;
  let posted = null;
  const rec = Object.assign({}, tlc, {
    async deserializeWebSocketMessage(b) {
      try { return await tlc.deserializeWebSocketMessage(b); } catch (err) { threw = err; throw err; }
    },
    deserializeMessage(name, b) {
      try { return tlc.deserializeMessage(name, b); } catch (err) { threw = err; throw err; }
    },
    simplifyObject: tlc.simplifyObject,
  });
  const wcToHub = new Map(viaHub ? [[1, 'HUB']] : []);
  const hubs = new Map([['HUB', { sessionId: 'S-hub', roomId: '' }]]);
  const wcToAccount = new Map([[1, 'acc']]);
  const helpers = new Map([['acc', { sessionId: 'S-fixture', roomId: '', readChat: true }]]);
  const api = { post: async (p, body) => { posted = { path: p, body }; } };
  const { onFrame } = makeKeeper(rec, zlib, MAX_FRAME, wcToHub, wcToAccount, hubs, helpers, api);
  await onFrame({ id: 1 }, new Uint8Array(raw), kind);
  if (threw) return { outcome: 'error', error: String(threw.message || threw).split('\n')[0].slice(0, 200) };
  if (!posted) return { outcome: 'nothing' };
  if (posted.path !== '/api/keeper/chat') throw new Error('unexpected path ' + posted.path);
  return { outcome: 'posted', body: posted.body };
}

// JSON as the Go backend sees it: JSON.stringify writes a lone UTF-16 surrogate (from
// String.prototype.slice cutting an emoji in half) as "\udXXX", and Go's encoding/json turns it
// into U+FFFD. Rust strings cannot hold lone surrogates, so the Rust decoder writes U+FFFD there.
let sawLoneSurrogate = false;
function toJson(v) {
  return JSON.stringify(v, (_k, x) => {
    if (typeof x === 'string' && !x.isWellFormed()) { sawLoneSurrogate = true; return x.toWellFormed(); }
    return x;
  });
}

// ---------- encoding helpers (tlc's own encoders) ----------

function mk(name, fields) {
  const T = tlc[name];
  if (!T || typeof T.decode !== 'function') throw new Error('no schema type ' + name);
  return Object.assign(T.decode(new Uint8Array(0)), fields || {}); // defaults + overrides
}
function enc(name, fields) {
  return Buffer.from(tlc[name].encode(mk(name, fields)).finish());
}
const common = (f) => mk('CommonMessageData', f);
const user = (f) => mk('User', f);
const msg = (type, payload) => mk('BaseProtoMessage', { type, payload: new Uint8Array(payload) });
const chat = (f) => msg('WebcastChatMessage', enc('WebcastChatMessage', f));
const seq = (f) => msg('WebcastRoomUserSeqMessage', enc('WebcastRoomUserSeqMessage', f));
const fetchResult = (messages, extra) => enc('ProtoMessageFetchResult', Object.assign({ messages, cursor: '1733650000000_fixture', fetchInterval: '1000', now: '1733650000000' }, extra || {}));
const pushFrame = (payload, extra) => enc('WebcastPushFrame', Object.assign({ seqId: '42', logId: '7', payloadEncoding: 'pb', payloadType: 'msg', payload: new Uint8Array(payload) }, extra || {}));
const gz = (b) => zlib.gzipSync(b); // mtime 0: deterministic

let seed = 0x1234567;
function junk(n) {
  const b = Buffer.alloc(n);
  for (let i = 0; i < n; i++) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; b[i] = seed >>> 16 & 0xff; }
  return b;
}

// ---------- synthetic data ----------

const ROOM = '7445566778899001122';
const shopper1 = user({ userId: '6900000000000000001', nickname: 'น้องฟ้า 🌸', uniqueId: 'fah_shopper', secUid: 'MS4wLjABAAAA_fake1' });
const shopper2 = user({ userId: '6900000000000000002', nickname: '', uniqueId: 'only_unique_id' });
const shopper3 = user({ nickname: 'ป้าแดง' + 'ก'.repeat(40), uniqueId: 'pa_daeng' }); // > 40 UTF-16 units
const shopper4 = user({ nickname: 'ก'.repeat(39) + '😀😀', uniqueId: 'emoji_cut' }); // emoji split at 40
const shopper5 = user({ nickname: '', uniqueId: '' });

const mainMessages = () => [
  chat({ common: common({ msgId: '7445000000000000001', roomId: ROOM, createTime: '1733650000000' }), user: shopper1, comment: 'สนใจค่ะ เบอร์ 3 ยังมีไหม 😍🛒' }),
  seq({ common: common({ msgId: '7445000000000000002', roomId: ROOM }), viewerCount: 128, totalUser: 4521, popStr: '4.5K' }),
  msg('WebcastLikeMessage', enc('WebcastLikeMessage', { common: common({ roomId: ROOM }), likeCount: 15, totalLikeCount: 900, user: shopper1 })),
  msg('WebcastSomethingNewFromTheFutureMessage', junk(37)),
  chat({ common: common({ msgId: '7445000000000000003', roomId: ROOM }), user: shopper2, comment: '  CF 2 ชิ้นครับ  ' }),
];

const cases = [];
function add(name, kind, bytes, note, opts) {
  cases.push({ name, kind, note, viaHub: !!(opts && opts.viaHub), bytes: Buffer.from(bytes) });
}

add('ws_gzip_mixed', 'ws', pushFrame(gz(fetchResult(mainMessages())), { payloadEncoding: 'pb', headers: { 'compress_type': 'gzip' } }),
  'gzip payload; chat + viewer count + like (roomId only) + unknown type + chat with padded text');
add('ws_gzip_mixed_hub', 'ws', pushFrame(gz(fetchResult(mainMessages()))), 'same frame read by the shared reply account (via: hub)', { viaHub: true });
add('ws_plain_mixed', 'ws', pushFrame(fetchResult(mainMessages())), 'same messages, payload not gzipped');
add('fetch_plain_mixed', 'fetch', fetchResult(mainMessages()), '/webcast/im/fetch body, not gzipped');
add('fetch_gzip_mixed', 'fetch', gz(fetchResult(mainMessages())), '/webcast/im/fetch body, gzipped');

add('ws_chat_edge_cases', 'ws', pushFrame(gz(fetchResult([
  chat({ common: common({ msgId: '11' }), user: shopper3, comment: 'ชื่อยาวเกิน 40' }),
  chat({ common: common({ msgId: '12' }), user: shopper4, comment: 'อีโมจิถูกตัดครึ่ง' }),
  chat({ common: common({ msgId: '13' }), user: shopper5, comment: 'ไม่มีชื่อเลย' }),
  chat({ common: common({ msgId: '14' }), comment: 'ไม่มี user' }),
  chat({ user: shopper1, comment: 'ไม่มี common → id จากชื่อ|ข้อความ' }),
  chat({ common: common({}), user: shopper2, comment: 'common ว่าง → msgId 0' }),
  chat({ common: common({ msgId: '15' }), user: shopper1, comment: '' }),
  chat({ common: common({ msgId: '16' }), user: shopper1, comment: ' \t\n　﻿   ' }),
  chat({ common: common({ msgId: '17' }), user: shopper1, comment: '　﻿ ตัดช่องว่างแบบ JS  \r\n' }),
  chat({ common: common({ msgId: '18' }), user: shopper1, comment: '\u0085NEL ไม่ถูกตัดใน JS\u0085' }),
  chat({ common: common({ msgId: '19' }), user: shopper1, comment: 'ข'.repeat(299) + '🎉ท้าย' }),
  chat({ common: common({ msgId: '20' }), user: shopper1, comment: 'ค'.repeat(350) }),
  chat({ common: common({ msgId: '-9' }), user: shopper2, comment: 'msgId ติดลบ' }),
  chat({ common: common({ msgId: '9223372036854775807', roomId: ROOM }), user: shopper2, comment: 'int64 max; roomId ในแชทไม่ถูกใช้' }),
  chat({ common: common({ msgId: '21', displayText: mk('Text', { displayType: 'x', defaultPattern: '{0:user}: {1:string}' }) }), user: shopper1, comment: 'มี displayText', emotes: [] }),
]))), 'chat simplification edge cases: truncation (UTF-16), missing user/common, JS trim set, int64 ids; chat common.roomId is not used');

add('ws_room_id_rules', 'ws', pushFrame(fetchResult([
  msg('WebcastSomethingNewFromTheFutureMessage', enc('WebcastLikeMessage', { common: common({ roomId: '111' }) })),
  chat({ common: common({ msgId: '1', roomId: '222' }), user: shopper1, comment: 'แชทมี roomId' }),
  msg('WebcastMemberMessage', enc('WebcastMemberMessage', { common: common({ roomId: '0' }), user: shopper1, memberCount: 3 })),
  msg('WebcastRoomMessage', enc('WebcastRoomMessage', { common: common({ roomId: '333' }), content: 'welcome' })),
  seq({ common: common({ roomId: '444' }), viewerCount: 5, totalUser: 6 }),
])), 'roomId = first non-zero common.roomId among decoded non-chat messages (unknown type and roomId 0 skipped)');

add('ws_viewers_last_wins', 'ws', pushFrame(fetchResult([
  seq({ viewerCount: 10, totalUser: 20 }),
  seq({ viewerCount: -5, totalUser: 2147483647 }),
  msg('WebcastRoomUserSeqMessage', Buffer.alloc(0)),
])), 'several viewer messages: the last one wins (empty payload → zeros); no common → no roomId');

add('ws_room_only', 'ws', pushFrame(fetchResult([
  msg('WebcastGiftMessage', enc('WebcastGiftMessage', { common: common({ roomId: ROOM }), giftId: 5655, repeatCount: 1 })),
])), 'only a gift message: keeper still posts because of roomId');

add('ws_unknown_only', 'ws', pushFrame(fetchResult([
  msg('WebcastSomethingNewFromTheFutureMessage', enc('WebcastRoomUserSeqMessage', { common: common({ roomId: ROOM }), viewerCount: 9 })),
  msg('', junk(12)),
])), 'only unknown types → nothing');

add('ws_nested_truncated', 'ws', pushFrame(fetchResult([
  msg('WebcastChatMessage', enc('WebcastChatMessage', { common: common({ msgId: '31' }), user: shopper1, comment: 'ข้อความนี้ถูกตัด' }).subarray(0, 20)),
  chat({ common: common({ msgId: '32' }), user: shopper2, comment: 'ข้อความนี้ครบ' }),
  msg('WebcastRoomUserSeqMessage', Buffer.from([0x18])),
])), 'a broken nested message is skipped, the rest still decodes');

add('ws_not_pb', 'ws', pushFrame(fetchResult(mainMessages()), { payloadEncoding: 'json' }), 'payloadEncoding != "pb" → nothing');
add('ws_heartbeat', 'ws', pushFrame(Buffer.alloc(0), { payloadType: 'hb' }), 'empty pb payload → nothing');
add('ws_empty_fetch_result', 'ws', pushFrame(gz(fetchResult([]))), 'no messages → nothing');

add('ws_gzip_two_members', 'ws', pushFrame(Buffer.concat([
  gz(fetchResult([chat({ common: common({ msgId: '41' }), user: shopper1, comment: 'สมาชิก gzip ตัวแรก' })])),
  gz(enc('ProtoMessageFetchResult', { messages: [chat({ common: common({ msgId: '42' }), user: shopper2, comment: 'ตัวที่สอง' })] })),
])), 'two concatenated gzip members (protobuf concatenation appends the repeated messages)');
add('ws_gzip_trailing_zeros', 'ws', pushFrame(Buffer.concat([
  gz(fetchResult([chat({ common: common({ msgId: '43' }), user: shopper1, comment: 'มีศูนย์ต่อท้าย' })])), Buffer.alloc(8),
])), 'gzip followed by zero padding (ignored by Node zlib)');
add('ws_gzip_trailing_garbage', 'ws', pushFrame(Buffer.concat([
  gz(fetchResult([chat({ common: common({ msgId: '44' }), user: shopper1, comment: 'ขยะต่อท้าย' })])), Buffer.from('xyz'),
])), 'gzip followed by non-zero garbage → error');
add('ws_gzip_truncated', 'ws', pushFrame(gz(fetchResult(mainMessages())).subarray(0, 40)), 'truncated gzip → error');
add('ws_gzip_bad_crc', 'ws', (() => { const g = Buffer.from(gz(fetchResult(mainMessages()))); g[g.length - 6] ^= 0xff; return pushFrame(g); })(), 'gzip CRC mismatch → error');

add('ws_truncated_frame', 'ws', pushFrame(gz(fetchResult(mainMessages()))).subarray(0, 30), 'outer frame cut short → error');
add('ws_garbage', 'ws', Buffer.from([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]), 'varint too long → error');
add('ws_bad_wire_type', 'ws', Buffer.from([0x0f, 0x01, 0x02]), 'wire type 7 → error');
add('ws_payload_not_proto', 'ws', pushFrame(Buffer.from([0x0a, 0x7f, 0x01])), 'pb payload whose length runs past the end → error');
add('fetch_truncated', 'fetch', fetchResult(mainMessages()).subarray(0, 25), 'fetch body cut short → error');
add('fetch_bad_gzip', 'fetch', Buffer.concat([Buffer.from([0x1f, 0x8b, 0x08, 0x00]), junk(20)]), 'looks like gzip but is not: keeper falls back to the raw bytes, which are not protobuf → error');
add('fetch_1f8b_not_gzip_short', 'fetch', Buffer.from([0x1f, 0x8b]), 'two bytes 1f 8b → error');
add('fetch_empty_result', 'fetch', fetchResult([]), 'valid but empty → nothing');

// ---------- run ----------

(async () => {
  const out = [];
  for (const c of cases) {
    const r = await runKeeper(c.bytes, c.kind, c.viaHub);
    const item = { name: c.name, note: c.note, kind: c.kind, viaHub: c.viaHub, bytesB64: c.bytes.toString('base64'), outcome: r.outcome };
    if (r.outcome === 'posted') {
      const { sessionId, via, ...decoded } = r.body;
      item.sessionId = sessionId;
      item.postedJson = toJson(r.body);
      item.decodedJson = toJson(decoded);
    }
    if (r.outcome === 'error') item.jsError = r.error;
    out.push(item);
  }
  const doc = {
    generator: 'crates/phang-webcast/tests/js/gen-fixtures.js',
    encoder: 'tiktok-live-connector ' + tlcPkg.version + ' (' + tlcPkg.license + ')',
    decoder: 'electron/keeper.js onFrame (decode section, run with stubbed Electron state)',
    maxFrame: MAX_FRAME,
    loneSurrogatesReplaced: sawLoneSurrogate,
    cases: out,
  };
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, JSON.stringify(doc, null, 2) + '\n');
  const counts = out.reduce((a, x) => ((a[x.outcome] = (a[x.outcome] || 0) + 1), a), {});
  console.log('wrote ' + path.relative(REPO, OUT) + ': ' + out.length + ' cases ' + JSON.stringify(counts));
})().catch((err) => { console.error(err); process.exit(1); });
