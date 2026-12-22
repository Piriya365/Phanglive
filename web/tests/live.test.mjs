// The sums behind a live's summary.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { bahtShort, bestStretch, chart, joinLives, onDuring, percents, products, shortName, soldWith, split, ticks, watched, whoWas, worth } from '../src/live.ts';

const MIN = 60_000, HOUR = 60 * MIN, T = 1_800_000_000_000; // a whole hour
const moment = (at, gmv, verdict, more = {}) => ({ at, gmv, verdict, items: [{ id: 'a', name: 'A', n: 1, gmv }], hosts: [], ...more });
const live = (more = {}) => ({ gmvLive: 0, gmvAtStart: 0, watchedFrom: T, from: T, to: T + 4 * HOUR, trend: [], away: [], pinned: [], moments: [], ...more });
const recap = (live, from, to, more = {}) => ({ live, from, to, on: false, comments: 1, step: 15, bars: [], ...more });

test('the parts add up to all of the GMV, with what the app did not see', () => {
  const s = split(live({
    gmvLive: 1000, gmvAtStart: 200,
    moments: [moment(T, 400, 'said'), moment(T, 100, 'said'), moment(T, 150, 'own'), moment(T, 50, 'unknown')],
  }));
  assert.equal(s.total, 1000);
  assert.deepEqual(s.parts.map((p) => [p.key, p.gmv, p.times]), [['said', 500, 2], ['pinned', 0, 0], ['own', 150, 1], ['unknown', 350, 1]]);
  assert.equal(s.parts.reduce((a, p) => a + p.gmv, 0), s.total);
  assert.deepEqual([s.before, s.missed], [200, 100]);
});

test('without a total from Partner Center the sales seen are the total', () => {
  const s = split(live({ gmvAtStart: 200, moments: [moment(T, 400, 'pinned')] }));
  assert.deepEqual([s.total, s.before, s.missed], [400, 0, 0]);
});

test('what was bought after the live is a part of its own, and in the total', () => {
  const l = live({
    gmvLive: 1000, gmvAtStart: 200,
    moments: [moment(T, 400, 'said'), moment(T, 150, 'own')],
    later: { at: T + 5 * HOUR, over: T + 4 * HOUR, gmv: 100, n: 2, items: [], products: [] },
  });
  const s = split(l);
  assert.deepEqual(s.parts.map((p) => [p.key, p.gmv, p.times]), [['said', 400, 1], ['pinned', 0, 0], ['own', 150, 1], ['unknown', 350, 0], ['after', 100, 0]]);
  assert.equal(s.parts.reduce((a, p) => a + p.gmv, 0), s.total);
  assert.deepEqual([s.total, s.before, s.missed], [1000, 200, 150]);
  // Read again, and nobody had bought anything: no such part.
  assert.ok(!split({ ...l, later: { ...l.later, gmv: 0, n: 0 } }).parts.some((p) => p.key === 'after'));
});

test('read again after the live, the products are all that sold in it', () => {
  const pin = { id: 'b', name: 'B', times: 1, minutes: 5, soldN: 0, soldGmv: 0, watched: true };
  const l = live({
    moments: [moment(T, 400, 'said')], pinned: [pin, { ...pin, id: 'c', name: 'C' }],
    later: { at: T, over: T, gmv: 500, n: 1, items: [{ id: 'a', name: 'A', n: 1, gmv: 500 }], products: [{ id: 'a', name: 'A', n: 2, gmv: 900 }, { id: 'b', name: 'B', n: 1, gmv: 50 }] },
  });
  const p = products(l);
  assert.deepEqual(p.sold.map((x) => [x.id, x.n, x.gmv, x.seen, x.after, !!x.pin]), [['a', 2, 900, true, 1, false], ['b', 1, 50, false, 0, true]]);
  assert.deepEqual(p.unsold.map((x) => x.id), ['c']);
});

test('percents add up to 100', () => {
  assert.deepEqual(percents([1389622, 675693, 488174, 363281]), [48, 23, 17, 12]);
  assert.deepEqual(percents([1, 1, 1]), [34, 33, 33]);
  assert.deepEqual(percents([0, 0]), [0, 0]);
});

test('one live kept in three places is one live', () => {
  const l = joinLives(
    [recap('x-1_77', T + HOUR, T + 3 * HOUR), recap('x-1_66', T - 9 * HOUR, T - 8 * HOUR)],
    [{ live: 'x-1_77', now: null, summary: { start: T + HOUR, end: T + 2 * HOUR, ms: HOUR } }],
    [{ room: '77', from: T, to: T + 3 * HOUR + MIN, ended: true, gmv: 5 }],
  );
  assert.deepEqual(l.map((x) => [x.room, x.from, x.to, x.gmv, !!x.recap, !!x.hosts]), [
    ['77', T, T + 3 * HOUR + MIN, 5, true, true],
    ['66', T - 9 * HOUR, T - 8 * HOUR, null, true, false],
  ]);
});

test('kept under another number but at the same time: the same live; one after the other: two', () => {
  assert.equal(joinLives([recap('own_s1', T, T + HOUR)], [], [{ room: '9', from: T + MIN, to: T + HOUR, ended: true, gmv: 1 }]).length, 1);
  assert.equal(joinLives([recap('own_s1', T, T + HOUR)], [], [{ room: '9', from: T + HOUR - MIN, to: T + 2 * HOUR, ended: true, gmv: 1 }]).length, 2);
});

test('two rooms of Partner Center are two lives, even when they overlap', () => {
  // The first is taken for over only some minutes after the second began.
  const l = joinLives([recap('x-1_222', T + HOUR + MIN, T + HOUR + 12 * MIN)], [], [
    { room: '111', from: T, to: T + HOUR + 10 * MIN, ended: true, gmv: 900000 },
    { room: '222', from: T + HOUR + MIN, to: T + HOUR + 12 * MIN, ended: false, gmv: 5000 },
  ]);
  assert.deepEqual(l.map((x) => [x.room, x.gmv, !!x.recap]), [['222', 5000, true], ['111', 900000, false]]);
});

test('sales, viewers and comments share the same stretches', () => {
  const c = chart(T + 2 * MIN, T + 4 * HOUR, recap('x_1', T + HOUR, T + 4 * HOUR, {
    bars: [{ t: T + HOUR, n: 3, v: 100 }, { t: T + HOUR + 15 * MIN, n: 4 }],
  }), live({ watchedFrom: T + 40 * MIN, trend: [[T + 45 * MIN, 10], [T + 50 * MIN, 5], [T + HOUR, 7]] }));
  assert.equal(c.step, 15 * MIN);
  assert.equal(c.slots.length, 16);
  assert.deepEqual([c.from, c.to], [T, T + 4 * HOUR]);
  assert.deepEqual(c.slots.slice(1, 6).map((s) => [s.sold, s.viewers, s.comments]), [
    [null, null, null], // before the app watched
    [0, null, null],
    [15, null, null],
    [7, 100, 3],
    [0, null, 4],
  ]);
});

test('a long live has at most 30 stretches, made of whole ones of the recap', () => {
  const c = chart(T, T + 12 * HOUR, recap('x_1', T + 11 * HOUR, T + 12 * HOUR, { step: 10, bars: [{ t: T + 11 * HOUR, n: 1, v: 10 }, { t: T + 11 * HOUR + 10 * MIN, n: 2, v: 30 }] }));
  assert.equal(c.step, 30 * MIN);
  assert.deepEqual([c.slots[22].comments, c.slots[22].viewers], [3, 20]);
});

test('the best hour of a long live', () => {
  const sales = live({ trend: [[T, 50], [T + 2 * HOUR, 30], [T + 2 * HOUR + 45 * MIN, 40], [T + 3 * HOUR + 30 * MIN, 45]] });
  const b = bestStretch(chart(T, T + 4 * HOUR, undefined, sales));
  // Stretches of 10 minutes here; 2:40-3:40 holds 40 + 45.
  assert.equal(b.gmv, 85);
  assert.equal(b.to - b.from, HOUR);
  assert.equal(bestStretch(chart(T, T + HOUR, undefined, live())), null);
});

test('while the app was closed nothing is known of the sales', () => {
  const sales = live({ away: [[T + HOUR + 5 * MIN, T + 2 * HOUR + 5 * MIN]], trend: [[T, 5], [T + 2 * HOUR + 5 * MIN, 9]] });
  const c = chart(T, T + 4 * HOUR, undefined, sales);
  assert.equal(c.step, 10 * MIN);
  assert.deepEqual(c.slots.slice(5, 14).map((s) => s.sold), [0, 0, null, null, null, null, null, 9, 0]);
  assert.equal(watched(sales, [[T + HOUR + 10 * MIN, T + 2 * HOUR]]), false);
});

test('the best stretch does not reach over a time that was not watched', () => {
  const slot = (i, sold) => ({ t: T + i * 15 * MIN, sold, viewers: null, comments: null });
  const slots = [40, 30, null, 50, 10, 0, 5, 0, 0, 0, 0, 0, 0].map((sold, i) => slot(i, sold));
  const b = bestStretch({ from: T, to: T + 13 * 15 * MIN, step: 15 * MIN, slots });
  assert.deepEqual([(b.from - T) / MIN, (b.to - T) / MIN, b.gmv], [0, 30, 70]);
});

test('hours under the chart', () => {
  assert.deepEqual(ticks({ from: T, to: T + 7.25 * HOUR }).map((t) => (t - T) / HOUR), [0, 1, 2, 3, 4, 5, 6, 7]);
  assert.equal(ticks({ from: T, to: T + HOUR }).length, 5);
});

test('products by baht, and the pinned ones nobody bought', () => {
  const pin = (id, watched = true) => ({ id, name: id, times: 2, minutes: 9, soldN: 0, soldGmv: 0, watched });
  const p = products(live({
    // `y` was pinned only before the app watched: it may have sold then.
    pinned: [pin('z'), pin('y', false), pin('b')],
    moments: [moment(T, 9, 'own', { items: [{ id: 'a', name: 'A', n: 1, gmv: 2 }, { id: 'b', name: 'B', n: 1, gmv: 7 }] }), moment(T, 3, 'own')],
  }));
  assert.deepEqual(p.sold.map((x) => [x.id, x.n, x.gmv, x.pin?.times]), [['b', 1, 7, 2], ['a', 2, 5, undefined]]);
  assert.deepEqual(p.unsold.map((x) => x.id), ['z']);
});

test('baht by who was on camera; two at once count for both', () => {
  const by = soldWith(live({ moments: [moment(T, 5, 'said', { hosts: ['ก', 'ข'] }), moment(T, 2, 'own', { hosts: ['ก'] }), moment(T, 1, 'own')] }));
  assert.deepEqual([...by], [['ก', 7], ['ข', 5]]);
});

test('with a product chosen, only its own baht of each sale', () => {
  const m = moment(T, 1450, 'said', { items: [{ id: 'case', name: 'C', n: 1, gmv: 290 }, { id: 'phone', name: 'P', n: 1, gmv: 1160 }] });
  assert.deepEqual([worth(m), worth(m, 'case'), worth(m, 'none')], [1450, 290, 0]);
});

test('nobody is said to have sold nothing before the app watched', () => {
  const l = live({ watchedFrom: T + HOUR });
  assert.equal(watched(l, [[T, T + HOUR]]), false);
  assert.equal(watched(l, [[T, T + MIN], [T + HOUR - MIN, T + HOUR + MIN]]), true);
});

test('product names without what every listing says', () => {
  assert.equal(shortName('**พร้อมส่ง** iPhone 18 Pro (256GB,512GB) โทรศัพท์มือถือ เครื่องศูนย์ไทย'), 'iPhone 18 Pro');
  assert.equal(shortName('iPad Air 8 M4 11 นิ้ว Wi‑Fi 128GB แท็บเล็ต เครื่องศูนย์ไทย'), 'iPad Air 8 M4 11 นิ้ว Wi‑Fi 128GB');
  assert.equal(shortName('[New Arrival] vivo V80 โทรศัพท์มือถือวีโว่ กล้องหลัง 50 MP'), 'vivo V80');
  assert.equal(shortName('(New!) Galaxy Z9 12/256 GB, จอกว้าง'), 'Galaxy Z9 12/256 GB');
  assert.equal(shortName('ฟิล์มกระจก Focus เหมาะสำหรับ iPhone ทุกรุ่น'), 'ฟิล์มกระจก Focus');
  assert.equal(shortName(`เคสกันกระแทก ${'ลายดอกไม้ '.repeat(8)}`), 'เคสกันกระแทก ลายดอกไม้ ลายดอกไม้ ลายดอกไม้ ลายดอกไม้…');
  assert.equal(shortName('เสื้อยืดคอกลม ผ้าฝ้าย'), 'เสื้อยืดคอกลม ผ้าฝ้าย');
  // No space near: not inside a syllable.
  assert.equal(shortName(`${'ก'.repeat(49)}ริ้วรอยก่อนวัย`), `${'ก'.repeat(49)}ริ้วรอย…`);
  assert.equal(shortName(`${'ก'.repeat(55)}แถมฟรี`), `${'ก'.repeat(55)}…`);
  assert.equal(shortName('**พร้อมส่ง**'), '**พร้อมส่ง**');
});

test('millions are short', () => {
  assert.equal(bahtShort(2916770), '฿2.92 ล้าน');
  assert.equal(bahtShort(966364), '฿966,364');
});

test('who was on camera, from this computer and from another', () => {
  const people = whoWas({
    hosts: { summary: { people: [{ id: 'a', ms: 60, spans: [[0, 60]] }, { id: 'b', ms: 10, spans: [[60, 70]] }] } },
    recap: { people: [{ id: 'a', ms: 40, spans: [[20, 60]], watching: 5 }, { id: 'c', ms: 30, spans: [[70, 100]], watching: 7 }] },
  });
  assert.deepEqual(people.map((p) => [p.id, p.ms, p.then?.watching]), [['a', 60, 5], ['c', 30, 7], ['b', 10, undefined]]);
  // In 50-100: c 30, a 10, b 10 of 50.
  assert.deepEqual(onDuring(people, 50, 100), ['c', 'a', 'b']);
  assert.deepEqual(onDuring(people, 0, 60), ['a']);
});
