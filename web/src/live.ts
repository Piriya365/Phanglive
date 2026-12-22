// One live as its summary shows it, put together from what the app keeps in three places: comments
// and viewers (recap), who was on camera (hosts) and what sold (sales). Only sums; no drawing.
import type { HostLive, LiveRecap, SalesBrief, SalesItem, SalesLive, SalesMoment, SalesPin } from './api';

const MIN = 60_000;

export const baht = (n: number) => '฿' + Math.round(n).toLocaleString('th-TH');
/** For a narrow place: from a million on in millions. */
export const bahtShort = (n: number) => (n >= 1e6 ? `฿${(n / 1e6).toLocaleString('th-TH', { minimumFractionDigits: 2, maximumFractionDigits: 2 })} ล้าน` : baht(n));

/** A product's name without the shop's marks and without what every listing says after it. */
export function shortName(name: string): string {
  const t = name.replace(/\*\*[^*]*\*\*|【[^】]*】|\[[^\]]*\]|^\s*(?:\([^)]{1,12}\)|ใหม่!)/g, ' ').replace(/\s+/g, ' ').trim();
  const end = t.search(/\s*[(|｜,]|\s(?:โทรศัพท์|แท็บเล็ต|มือถือ|สมาร์ท|แล็ปท|โน้ตบุ๊ก|เครื่องศูนย์|เครื่องใหม่|ของแท้|ของใหม่|ของศูนย์|รับประกัน|ประกัน|พร้อมส่ง|เหมาะสำหรับ|สำหรับ|รองรับ|ชิปเซ็ต|หน้าจอ|แบตเตอรี่)/);
  const short = (end >= 5 ? t.slice(0, end).trim() : t) || name;
  if (short.length <= LONG) return short;
  const space = short.lastIndexOf(' ', LONG);
  return `${short.slice(0, space > LONG / 2 ? space : cutAt(short, LONG)).trim()}…`;
}
const LONG = 56;

/** The nearest place at or before `i` where a text can be cut: not in front of a Thai vowel or sign
 *  that belongs to the letter before it, not behind a vowel written before its letter, not in an emoji. */
function cutAt(t: string, i: number): number {
  while (i > 1 && /[\u0e30-\u0e3a\u0e45\u0e47-\u0e4e\udc00-\udfff]/.test(t[i])) i--;
  return i > 1 && /[\u0e40-\u0e44]/.test(t[i - 1]) ? i - 1 : i;
}

// ---- the list of lives ----

export interface PastLive {
  /** TikTok's number of it, or the app's own for a live started here. */
  room: string;
  from: number;
  to: number;
  on: boolean;
  /** Baht sold in all of it; null: sales were not followed. */
  gmv: number | null;
  recap?: LiveRecap;
  hosts?: HostLive;
}

/** The assistant keeps a live as `<channel>_<room>`; Partner Center knows it by the room alone. */
export const roomOf = (live: string) => live.slice(live.lastIndexOf('_') + 1);

/** The channel's lives, newest first, each once whatever was kept of it. */
export function joinLives(recaps: LiveRecap[], hosts: HostLive[], sold: SalesBrief[]): PastLive[] {
  const all: PastLive[] = [];
  const at = (room: string, from: number, to: number, on: boolean): PastLive => {
    // The same room, or (kept under another number) for the most part at the same time: a channel
    // has one live at a time.
    const l = all.find((x) => x.room === room)
      ?? all.find((x) => Math.min(x.to, to) - Math.max(x.from, from) > Math.min(x.to - x.from, to - from) / 2);
    if (!l) {
      const one: PastLive = { room, from, to, on, gmv: null };
      all.push(one);
      return one;
    }
    l.from = Math.min(l.from, from);
    l.to = Math.max(l.to, to);
    l.on ||= on;
    return l;
  };
  // Partner Center's rooms are the lives themselves: two of them are two lives, however close
  // together (one stopped and started again).
  for (const s of sold) all.push({ room: s.room, from: s.from, to: s.to, on: !s.ended, gmv: s.gmv });
  for (const r of recaps) {
    const l = at(roomOf(r.live), r.from, r.to, r.on);
    if (!l.recap || r.comments > l.recap.comments) l.recap = r;
  }
  for (const h of hosts) {
    const l = at(roomOf(h.live), h.summary.start, h.summary.end, !!h.now);
    if (!l.hosts || h.summary.ms > l.hosts.summary.ms) l.hosts = h;
  }
  return all.sort((a, b) => b.from - a.from);
}

// ---- what sold ----

export type Reason = SalesMoment['verdict'];
export const REASONS: Reason[] = ['said', 'pinned', 'own', 'unknown'];

const sum = (ms: { gmv: number }[]) => ms.reduce((a, m) => a + m.gmv, 0);

/** Baht of one sale; with a product given, only that product's: others may have sold with it. */
export const worth = (m: SalesMoment, product?: string) => (product ? sum(m.items.filter((it) => it.id === product)) : m.gmv);

/** What the host did before a sale, or that it was bought after the live. */
export type Part = Reason | 'after';

/** All of the live's GMV in parts by what the host did before each sale, and what was bought after
 *  the live; the parts add up to it. What the app did not see by product is unknown: sold `before`
 *  it began to watch, or `missed` (it was closed, or the product came into Partner Center's list
 *  only after it sold). */
export function split(l: SalesLive): { total: number; parts: { key: Part; gmv: number; times: number }[]; before: number; missed: number } {
  const seen = sum(l.moments);
  const total = Math.max(l.gmvLive, seen);
  const after = Math.min(total - seen, l.later?.gmv ?? 0);
  const unseen = total - seen - after;
  const before = Math.min(unseen, l.gmvLive ? l.gmvAtStart : 0);
  const parts: { key: Part; gmv: number; times: number }[] = REASONS.map((key) => {
    const of = l.moments.filter((m) => m.verdict === key);
    return { key, gmv: sum(of) + (key === 'unknown' ? unseen : 0), times: of.length };
  });
  if (after > 0) parts.push({ key: 'after', gmv: after, times: 0 });
  return { total, parts, before, missed: unseen - before };
}

/** Whole percents that add up to 100 (the largest leftovers are rounded up). */
export function percents(values: number[]): number[] {
  const all = values.reduce((a, v) => a + v, 0);
  if (all <= 0) return values.map(() => 0);
  const exact = values.map((v) => (v / all) * 100);
  const out = exact.map(Math.floor);
  const order = exact.map((v, i) => ({ i, left: v - out[i] })).sort((a, b) => b.left - a.left);
  for (let k = 0, short = 100 - out.reduce((a, v) => a + v, 0); k < short; k++) out[order[k].i]++;
  return out;
}

export interface Product extends SalesItem {
  pin?: SalesPin;
  /** The app saw it sell: it is in `moments`. */
  seen: boolean;
  /** Of `n`, bought after the live (0: none, or not known). */
  after: number;
}

/** What sold, the most baht first, and what was pinned while the app watched and never sold,
 *  longest pinned first. Once the live was read again after it, the products are all that sold
 *  in it, as Partner Center has them; before that, those the app saw. */
export function products(l: SalesLive): { sold: Product[]; unsold: SalesPin[] } {
  const by = new Map<string, Product>();
  const product = (it: SalesItem): Product => ({ ...it, pin: l.pinned.find((x) => x.id === it.id), seen: by.has(it.id), after: l.later?.items.find((x) => x.id === it.id)?.n ?? 0 });
  for (const it of l.moments.flatMap((m) => m.items)) {
    const p = by.get(it.id) ?? { ...product(it), n: 0, gmv: 0, seen: true };
    p.n += it.n;
    p.gmv += it.gmv;
    by.set(it.id, p);
  }
  for (const it of l.later?.products ?? []) by.set(it.id, product(it));
  return { sold: [...by.values()].sort((a, b) => b.gmv - a.gmv), unsold: l.pinned.filter((p) => p.watched && !by.has(p.id)) };
}

/** Whether the app watched the sales for any of this time. */
export const watched = (l: SalesLive, spans: Spans) =>
  spans.some(([from, to]) => to > l.watchedFrom && !l.away.some(([a, z]) => from >= a && to <= z));

/** Baht sold while each person was on camera, by name; with two on, it counts for both. */
export function soldWith(l: SalesLive): Map<string, number> {
  const by = new Map<string, number>();
  for (const m of l.moments) for (const h of new Set(m.hosts)) by.set(h, (by.get(h) ?? 0) + m.gmv);
  return by;
}

// ---- who was on camera ----

type Spans = [number, number][];
export interface Person { id: string; ms: number; spans: Spans; /** What it was like then, if it is known. */ then?: LiveRecap['people'][number] }

/** Everyone seen, longest first: by this computer (all of the live) or another (as the recap has it). */
export function whoWas(l: PastLive): Person[] {
  const by = new Map<string, Person>();
  for (const p of l.hosts?.summary.people ?? []) by.set(p.id, { id: p.id, ms: p.ms, spans: p.spans });
  for (const p of l.recap?.people ?? []) {
    const here = by.get(p.id);
    by.set(p.id, here && here.ms >= p.ms ? { ...here, then: p } : { id: p.id, ms: p.ms, spans: p.spans, then: p });
  }
  return [...by.values()].filter((p) => p.ms > 0).sort((a, b) => b.ms - a.ms);
}

/** Who was on for a good part of a stretch (a fifth of it), longest first. */
export function onDuring(people: Person[], from: number, to: number): string[] {
  const time = (p: Person) => p.spans.reduce((n, [a, b]) => n + Math.max(0, Math.min(b, to) - Math.max(a, from)), 0);
  return people.map((p) => ({ id: p.id, ms: time(p) })).filter((x) => x.ms >= (to - from) / 5).sort((a, b) => b.ms - a.ms).map((x) => x.id);
}

// ---- the live from start to end ----

/** Null: not known for that stretch. */
export interface Slot { t: number; sold: number | null; viewers: number | null; comments: number | null }
export interface Chart { from: number; to: number; /** ms a slot */ step: number; slots: Slot[] }

const STEPS = [5, 10, 15, 30, 60, 120];

/** Sales, viewers and comments cut into the same stretches of time. */
export function chart(from: number, to: number, recap?: LiveRecap, sales?: SalesLive | null): Chart {
  // The recap comes in stretches of its own: only whole ones of those are put together.
  const fits = STEPS.filter((s) => !recap || s % recap.step === 0);
  const step = (fits.find((s) => (to - from) / (s * MIN) < 30) ?? fits.at(-1) ?? 120) * MIN;
  const first = Math.floor(from / step);
  const n = Math.max(1, Math.ceil(to / step) - first);
  const slots: Slot[] = Array.from({ length: n }, (_, i) => ({ t: (first + i) * step, sold: null, viewers: null, comments: null }));
  const at = (t: number): Slot | undefined => slots[Math.floor(t / step) - first];
  const seen = new Map<Slot, number[]>();
  for (const b of recap?.bars ?? []) {
    const s = at(b.t);
    if (!s) continue;
    s.comments = (s.comments ?? 0) + b.n;
    if (b.v != null) seen.set(s, [...(seen.get(s) ?? []), b.v]);
  }
  for (const [s, v] of seen) s.viewers = Math.round(v.reduce((a, x) => a + x, 0) / v.length);
  if (sales?.watchedFrom) {
    for (const s of slots) if (s.t < sales.to && watched(sales, [[s.t, s.t + step]])) s.sold = 0;
    for (const [t, rise] of sales.trend) {
      const s = at(t);
      if (s) s.sold = (s.sold ?? 0) + rise;
    }
  }
  return { from: first * step, to: (first + n) * step, step, slots };
}

/** The stretch that sold the most: an hour of a long live, half an hour or 10 minutes of a shorter
 *  one; less where the app stopped watching. */
export function bestStretch(c: Chart): { from: number; to: number; gmv: number } | null {
  const known = c.slots.filter((s) => s.sold != null).length * c.step;
  const width = (known >= 180 * MIN ? 60 : known >= 60 * MIN ? 30 : 10) * MIN;
  const k = Math.max(1, Math.round(width / c.step));
  let out: { from: number; to: number; gmv: number } | null = null;
  for (let i = 0; i < c.slots.length; i++) {
    const next = c.slots.slice(i, i + k);
    const gap = next.findIndex((s) => s.sold == null);
    const some = gap < 0 ? next : next.slice(0, gap);
    const gmv = some.reduce((a, s) => a + (s.sold ?? 0), 0);
    if (gmv > (out?.gmv ?? 0)) out = { from: some[0].t, to: some[some.length - 1].t + c.step, gmv };
  }
  return out;
}

/** Where the hours (or less, for a short live) go under it: at most 9. */
export function ticks(c: Chart): number[] {
  const every = [15, 30, 60, 120, 180, 360].map((m) => m * MIN).find((m) => (c.to - c.from) / m <= 8) ?? 720 * MIN;
  const out: number[] = [];
  for (let t = Math.ceil(c.from / every) * every; t <= c.to; t += every) out.push(t);
  return out;
}
