import { useEffect, useRef, useState } from 'react';
import { changed, desktop, type HostLive, type HostsRequest, type HostsState } from '../api';
import { errMsg, onlyHelper, useData, type Channel } from '../data';
import { Confirm, Face, Icon, Modal, Notice, Pills, Switch, toast, usePoll } from '../ui';

// Who is on camera: today's hours, the people and their photos, and the time in each live.

const READS = ['state', 'photo', 'times', 'recaps'];
const ask = async <T,>(r: HostsRequest) => {
  const v = await desktop()!.hosts!(r);
  if (!READS.includes(r.op)) changed();
  return v as T;
};
export const clock = (t: number) => new Date(t).toLocaleTimeString('th-TH', { hour: '2-digit', minute: '2-digit' });
const day = (t: number) => new Date(t).toLocaleDateString('th-TH', { day: 'numeric', month: 'short', year: 'numeric' });
export const minutes = (ms: number) => {
  const m = Math.round(ms / 60000);
  const h = Math.floor(m / 60);
  return m < 1 ? 'ไม่ถึง 1 นาที' : !h ? `${m} นาที` : m % 60 ? `${h} ชม. ${m % 60} น.` : `${h} ชม.`;
};

/** Any photo the system can open → a JPEG at most 1280 px, without its metadata (base64). */
async function toJpeg(file: File): Promise<string> {
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    try { await img.decode(); } catch { throw new Error(/hei[cf]$/i.test(file.name) ? 'เครื่องนี้เปิดรูป HEIC ไม่ได้ แปลงเป็น JPG ก่อน' : 'เปิดไฟล์นี้ไม่ได้ ใช้รูป JPG หรือ PNG'); }
    const k = Math.min(1, 1280 / Math.max(img.naturalWidth, img.naturalHeight));
    const c = document.createElement('canvas');
    c.width = Math.round(img.naturalWidth * k);
    c.height = Math.round(img.naturalHeight * k);
    c.getContext('2d')!.drawImage(img, 0, 0, c.width, c.height);
    return c.toDataURL('image/jpeg', 0.92).split(',')[1];
  } finally { URL.revokeObjectURL(url); }
}

/** The face part, for the page that holds it. */
export interface HostsTool {
  s: HostsState | null;
  reload: () => Promise<void>;
  all: boolean;
  showAll: () => void;
  isOn: (handle: string) => boolean;
  setOn: (handle: string, on: boolean, quiet?: boolean) => Promise<void>;
}

/** Null outside the app. */
export function useHosts(): HostsTool | null {
  const [all, setAll] = useState(false);
  const { data: s, reload } = usePoll<HostsState | null>(async () => (desktop()?.hosts ? ask<HostsState>({ op: 'state', all }) : null), 2000, [all]);
  if (!desktop()?.hosts) return null;
  return {
    s, reload, all,
    showAll: () => setAll(true),
    isOn: (h) => !!s?.channels.includes(h.toLowerCase()),
    setOn: async (handle, on, quiet) => {
      try {
        await ask({ op: 'channel', handle, on });
        if (!quiet) toast(on ? `เปิดจับเวลาคนไลฟ์ของ @${handle} แล้ว` : `ปิดจับเวลาคนไลฟ์ของ @${handle} แล้ว`);
      } catch (e) { toast(errMsg(e), 'error'); }
      await reload();
    },
  };
}

export const namesOf = (s: HostsState) => new Map(s.hosts.map((h) => [h.id, h.name]));

const cache = new Map<string, string>();
const loadPhoto = async (id: string) => {
  if (!cache.has(id)) cache.set(id, `data:image/jpeg;base64,${await ask<string>({ op: 'photo', photo: id })}`);
  return cache.get(id)!;
};

/** Each person's first photo, as it loads. */
export function usePhotos(s: HostsState | null): (host: string) => string | undefined {
  const [, again] = useState(0);
  const first = new Map((s?.hosts ?? []).filter((h) => h.photos.length).map((h) => [h.id, h.photos[0]]));
  // Again when photos from another computer have come in.
  const key = [...first.values(), s?.sync.waiting].join();
  useEffect(() => {
    let alive = true;
    for (const id of first.values()) if (!cache.has(id)) loadPhoto(id).then(() => alive && again((n) => n + 1)).catch(() => {});
    return () => { alive = false; };
  }, [key]); // eslint-disable-line react-hooks/exhaustive-deps
  return (host) => cache.get(first.get(host) ?? '');
}

const WHY: Record<string, string> = {
  novideo: 'ไม่เจอวิดีโอในหน้าไลฟ์',
  ended: 'วิดีโอจบแล้ว',
  paused: 'วิดีโอหยุดอยู่ กำลังสั่งเล่นต่อ',
  loading: 'วิดีโอกำลังโหลด',
  locked: 'แอปอ่านภาพจากวิดีโอนี้ไม่ได้',
  dark: 'ภาพที่อ่านได้เป็นสีดำ',
  ok: 'อ่านภาพได้แล้ว รอรอบถัดไป',
};

/** Why the video gives no picture, in words, with what the app saw in brackets. */
function whyText(why?: string | null): string {
  if (!why) return '';
  const [word, ...rest] = why.split(' ');
  return ` · ${WHY[word] ?? word}${rest.length ? ` (${rest.join(' ')})` : ''}`;
}

/** Who the last look at the video showed, each with how long they have been on this time. */
export function onCamera(l: HostLive, s: HostsState): { people: { id: string; name: string; ms: number }[]; note: string } {
  const f = l.now;
  if (!f) return { people: [], note: '' };
  if (f.black) return { people: [], note: `วิดีโอยังไม่เล่น${whyText(f.why)}` };
  const names = namesOf(s);
  const people = f.hosts.map((id) => {
    const last = l.summary.people.find((p) => p.id === id)?.spans.at(-1);
    return { id, name: names.get(id) ?? '?', ms: last ? last[1] - last[0] : 0 };
  });
  const listed = s.hosts.some((h) => h.photos.length && h.channels.includes(l.handle.toLowerCase()));
  const note = f.unknown ? (listed ? `${people.length ? 'และ' : ''}ไม่รู้จัก ${f.unknown} คน` : `มีคนหน้ากล้อง ${f.unknown} คน (ช่องนี้ยังไม่มีรายชื่อพร้อมรูป)`) : people.length ? '' : 'ไม่เห็นหน้าใครตอนนี้';
  return { people, note };
}

/** The live cut where the people on camera change; `who` is empty for people not in the list. */
export function ribbon(l: HostLive, names: Map<string, string>): { a: number; b: number; who: string; now: boolean }[] {
  const all = [...l.summary.people.flatMap((p) => p.spans.map(([a, b]) => ({ a, b, n: names.get(p.id) ?? '?' }))), ...l.summary.unknownSpans.map(([a, b]) => ({ a, b, n: '' }))];
  const cuts = [...new Set(all.flatMap((x) => [x.a, x.b]))].sort((x, y) => x - y);
  const out: { a: number; b: number; who: string; now: boolean }[] = [];
  for (let i = 0; i + 1 < cuts.length; i++) {
    const [a, b] = [cuts[i], cuts[i + 1]];
    const on = all.filter((x) => x.a <= a && x.b >= b);
    if (!on.length) continue;
    const who = [...new Set(on.map((x) => x.n).filter(Boolean))].join(', ');
    const last = out.at(-1);
    if (last && last.b === a && last.who === who) last.b = b;
    else out.push({ a, b, who, now: false });
  }
  const last = out.at(-1);
  if (l.now && !l.now.black && (l.now.hosts.length || l.now.unknown) && last && l.summary.end - last.b < 60000) last.now = true;
  return out;
}

/** One person's time in a live; the stretch that is still going on is orange. */
function Spans({ spans, from, len, now, faint }: { spans: [number, number][]; from: number; len: number; now?: boolean; faint?: boolean }) {
  return (
    <span className={`track ${faint ? 'faint' : ''}`}>
      {spans.map(([a, b], i) => <i key={a} className={now && i === spans.length - 1 ? 'now' : ''} style={{ left: `${((a - from) / len) * 100}%`, width: `${((b - a) / len) * 100}%` }} title={`${clock(a)}–${clock(b)}`} />)}
    </span>
  );
}

/** Everyone in one live, a line each. */
export function Lanes({ l, names }: { l: HostLive; names: Map<string, string> }) {
  const m = l.summary;
  const len = m.end - m.start || 1;
  return (
    <div>
      {m.people.map((p) => <div key={p.id} className="lane"><span className="truncate">{names.get(p.id) ?? '?'}</span><Spans spans={p.spans} from={m.start} len={len} now={l.now?.hosts.includes(p.id)} /><b>{minutes(p.ms)}</b></div>)}
      {m.unknownMs > 0 ? <div className="lane dimmed"><span className="truncate">ไม่รู้จัก{m.unknownMost > 1 ? ` ${m.unknownMost} คน` : ''}</span><Spans spans={m.unknownSpans} from={m.start} len={len} faint /><b>{minutes(m.unknownMs)}</b></div> : null}
      <div className="lane"><span /><span className="ends" style={{ margin: 0 }}><span>เริ่ม {clock(m.start)}</span><span>{l.now ? 'ตอนนี้' : `จบ ${clock(m.end)}`}</span></span></div>
    </div>
  );
}

type Run = (r: HostsRequest, ok?: string) => Promise<boolean>;
function useRun(): Run {
  const { hosts } = useData();
  return async (r, ok) => {
    let good = true;
    try { await ask(r); if (ok) toast(ok); } catch (e) { good = false; toast(errMsg(e), 'error'); }
    await hosts!.reload();
    return good;
  };
}

/** The time per person in each live of a channel. */
export function HostLives({ handle }: { handle: string }) {
  const { hosts } = useData();
  const run = useRun();
  const [gone, setGone] = useState<string | null>(null);
  const s = hosts?.s;
  if (!s) return null;
  const h = handle.toLowerCase();
  const names = namesOf(s);
  const lives = s.lives.filter((l) => l.handle.toLowerCase() === h);
  return (
    <div className="col gap">
      {lives.length === 0 ? <section className="card muted">ยังไม่มีเวลาของไลฟ์ไหน จะเริ่มเมื่อเปิด “จับเวลาคนไลฟ์” แล้วช่องขึ้นไลฟ์</section> : null}
      {lives.map((l) => {
        const m = l.summary;
        const r = s.recheck.live === l.live ? s.recheck : null;
        const odd = [m.black && `ไม่มีวิดีโอ ${m.black} ครั้ง`, m.noFace && `ไม่เห็นหน้า ${m.noFace} ครั้ง`].filter(Boolean).join(' · ');
        return (
          <section key={l.live} className="card">
            <div className="row between wrap gap" style={{ marginBottom: 10 }}>
              <span><b>{day(m.start)} เวลา {clock(m.start)}–{clock(m.end)}</b> <span className="muted">· {minutes(m.ms)}{m.most > 1 ? ` · หน้ากล้องพร้อมกันสูงสุด ${m.most} คน` : ''}</span></span>
              <span className="row gap">
                {l.pictures > 0 ? <button className={`btn small ${l.stale ? 'primary' : ''}`} disabled={s.recheck.running} onClick={() => run({ op: 'recheck', live: l.live })}>{r?.running ? `กำลังตรวจ ${r.done}/${r.total}` : 'ตรวจใหม่'}</button> : null}
                <button className="icon-btn" onClick={() => setGone(l.live)} aria-label="ลบเวลาของไลฟ์นี้" title="ลบเวลาของไลฟ์นี้">{Icon.trash}</button>
              </span>
            </div>
            {l.stale && !r?.running ? <p className="small" style={{ color: 'var(--primary-strong)' }}>{l.pictures > 0 ? 'รายชื่อหรือรูปเปลี่ยนหลังไลฟ์นี้ กด “ตรวจใหม่” เพื่อใช้รายชื่อปัจจุบัน' : 'รายชื่อหรือรูปเปลี่ยนหลังไลฟ์นี้เริ่ม เวลาก่อนเปลี่ยนแก้ย้อนหลังไม่ได้ เพราะไม่ได้เก็บภาพไว้'}</p> : null}
            {r?.error ? <p className="error-text small">{r.error}</p> : null}
            <Lanes l={l} names={names} />
            <p className="muted small" style={{ margin: '6px 0 0' }}>ตรวจ {m.snapshots.toLocaleString('th-TH')} ครั้ง{odd ? ` · ${odd}` : ''}</p>
          </section>
        );
      })}
      {!hosts!.all && s.more.includes(h) ? <div><button className="btn" onClick={hosts!.showAll}>ดูไลฟ์ก่อนหน้า</button></div> : null}
      {lives.length ? <p className="muted small">ดูจากวิดีโอสดทุก 3 วินาทีแล้วทิ้งทันที ไม่เก็บภาพ · หน้าถูกบังไม่เกิน 2 นาทียังนับต่อเนื่อง · ถ้าใช้คิดเงินหรือเวลางาน ควรมีคนตรวจซ้ำ</p> : null}
      {gone ? <Confirm title="ลบเวลาของไลฟ์นี้" text="ลบเวลาที่จับไว้ ทั้งในเครื่องนี้และบน Supabase กู้คืนไม่ได้ ภาพหน้าไลฟ์ไม่ถูกลบ" confirmLabel="ลบ" danger onClose={() => setGone(null)} onConfirm={async () => { await run({ op: 'removeLive', live: gone }, 'ลบแล้ว'); }} /> : null}
    </div>
  );
}

/** The people timed in one channel: the switch, their photos, and people already known from other channels. */
export function PeopleSetup({ c }: { c: Channel }) {
  const d = useData();
  const tool = d.hosts!;
  const s = tool.s;
  const photo = usePhotos(s);
  const run = useRun();
  const [open, setOpen] = useState<string | null>(null);
  const [stats, setStats] = useState<string | null>(null);
  const [adding, setAdding] = useState<File[] | null>(null);
  if (!c.handle) return <Notice action={<a className="btn" href={`#/channel/${c.id}/setup`}>ใส่ชื่อ @</a>}>ใส่ชื่อ @ ของช่องก่อน จึงจะจับเวลาคนไลฟ์ได้</Notice>;
  if (!s) return <p className="muted">กำลังโหลด…</p>;
  const h = c.handle.toLowerCase();
  const on = tool.isOn(h);
  const title = (k: string) => d.channels.find((x) => x.handle.toLowerCase() === k)?.name ?? '@' + k;
  const here = s.hosts.filter((x) => x.channels.includes(h));
  const others = s.hosts.filter((x) => !x.channels.includes(h));
  const hours = new Map(s.hours.filter((x) => x.handle === h).map((x) => [x.host, x]));
  const live = s.lives.find((l) => l.now && l.handle.toLowerCase() === h);
  const person = open ? s.hosts.find((x) => x.id === open) : undefined;
  const counted = stats ? s.hosts.find((x) => x.id === stats) : undefined;
  const all = [...new Set([...d.channels.filter((x) => x.handle && !onlyHelper(x, d)).map((x) => x.handle.toLowerCase()), ...s.hosts.flatMap((x) => x.channels)])];
  const turn = async (v: boolean) => {
    if (v && !c.joined && !(await d.save({ channels: [...d.hub.channels, c.id] }))) return;
    await tool.setOn(c.handle, v);
  };
  return (
    <div className="col gap">
      <section className="card">
        <label className="switch-line"><span><b>จับเวลาคนไลฟ์</b><span className="muted small block">ดูจากวิดีโอสดว่าใครอยู่หน้ากล้อง แล้วนับเวลาให้แต่ละคน ไม่เก็บภาพ</span></span><Switch on={on} label="จับเวลาคนไลฟ์" disabled={d.busy} onChange={turn} /></label>
      </section>
      {s.error ? <div className="alert error" style={{ margin: 0 }}>จับเวลาไม่ได้: {s.error}</div> : null}
      <div className="row between wrap gap" style={{ marginTop: 8 }}>
        <h2 style={{ margin: 0 }}>คนที่ไลฟ์ช่องนี้</h2>
        <span className="muted">{s.sync.code ? 'ใช้รายชื่อเดียวกับเครื่องที่ซิงก์' : 'รูปอยู่ในเครื่องนี้เท่านั้น'}</span>
      </div>
      <div className="people">
        {here.map((x) => <PersonCard key={x.id} h={x} src={photo(x.id)} on={!!live?.now?.hosts.includes(x.id)} hours={hours.get(x.id)} onOpen={() => setOpen(x.id)} onStats={() => setStats(x.id)} />)}
        <DropZone className="person add card" onFiles={setAdding} onClick={() => setAdding([])}>
          {Icon.plus}<b>เพิ่มคนไลฟ์</b><span className="muted">ลากรูปมาวางที่นี่ก็ได้</span>
        </DropZone>
      </div>
      {others.length ? (
        <section className="card">
          <h3>มีรูปอยู่แล้วจากช่องอื่น</h3>
          <div className="known">
            {others.map((x) => (
              <div key={x.id}>
                <Face src={photo(x.id)} size={40} />
                <span><b className="truncate">{x.name}</b><small className="truncate">{x.channels.length ? `อยู่ใน ${x.channels.map(title).join(', ')}` : 'ยังไม่อยู่ในช่องไหน'}</small></span>
                <button className="btn" onClick={() => run({ op: 'hostChannel', host: x.id, handle: h, on: true }, `เพิ่ม ${x.name} ในช่องนี้แล้ว`)}>{Icon.plus} เพิ่มในช่องนี้</button>
                <button className="btn icon" aria-label={`รูปและช่องของ ${x.name}`} title="รูป ช่อง และลบ" onClick={() => setOpen(x.id)}>{Icon.dots}</button>
              </div>
            ))}
          </div>
        </section>
      ) : null}
      {s.sync.available ? <SyncCard s={s} run={run} /> : null}
      {adding ? <AddPerson handle={h} title={c.name} files={adding} onClose={() => setAdding(null)} /> : null}
      {counted ? <PersonStats key={counted.id} h={counted} src={photo(counted.id)} handle={h} channel={c.name} onEdit={() => { setStats(null); setOpen(counted.id); }} onClose={() => setStats(null)} /> : null}
      {person ? <PersonDialog h={person} channels={all.map((k) => ({ key: k, label: title(k) }))} run={run} onClose={() => setOpen(null)} /> : null}
    </div>
  );
}

/** Today's hours of one channel after another, for the summary page. */
export function TodayHours() {
  const d = useData();
  const s = d.hosts?.s;
  const [picked, setPicked] = useState('');
  if (!s) return null;
  const known = new Map<string, Channel>();
  for (const c of d.channels) if (c.handle && !onlyHelper(c, d)) known.set(c.handle.toLowerCase(), c);
  // Channels with times or with timing on; some may have been removed since.
  const all = [...new Set([...[...known.keys()].filter((k) => s.channels.includes(k)), ...s.lives.map((l) => l.handle.toLowerCase())])];
  if (!all.length) return null;
  const on = all.includes(picked) ? picked : s.lives.find((l) => l.now)?.handle.toLowerCase() ?? all[0];
  const ch = known.get(on);
  return (
    <section style={{ marginBottom: 36 }}>
      <div className="row between wrap gap" style={{ marginBottom: 14 }}>
        <h2 style={{ margin: 0 }}>วันนี้ใครไลฟ์กี่ชั่วโมง</h2>
        {all.length > 1 ? <Pills label="ช่อง" items={all.map((k) => ({ key: k, label: known.get(k)?.name ?? '@' + k }))} value={on} onPick={setPicked} /> : <span className="muted">{ch?.name ?? '@' + on}</span>}
      </div>
      <Today handle={on} />
      {ch ? <p style={{ margin: '12px 0 0' }}><a href={`#/channel/${ch.id}/past`}>ดูทุกไลฟ์ของช่องนี้</a></p> : <div style={{ marginTop: 16 }}><HostLives handle={on} /></div>}
    </section>
  );
}

type Host = HostsState['hosts'][number];
type Hours = HostsState['hours'][number];

const HOUR = 3600000;
/** Today's lives of a channel on one clock. */
export function Today({ handle: at }: { handle: string }) {
  const s = useData().hosts!.s!;
  const photo = usePhotos(s);
  const handle = at.toLowerCase();
  const here = s.hosts.filter((h) => h.channels.includes(handle));
  const midnight = new Date().setHours(0, 0, 0, 0);
  const lives = s.lives.filter((l) => l.handle.toLowerCase() === handle && l.summary.end > midnight);
  // Here and on the other computers with the same list.
  const today = new Map(s.today.filter((x) => x.handle === handle).map((x) => [x.host, x.spans]));
  const ends = [...lives.map((l): [number, number] => [l.summary.start, l.summary.end]), ...[...today.values()].flat()];
  if (!ends.length) return <section className="card muted">วันนี้ยังไม่มีไลฟ์ที่จับเวลา</section>;
  const start = Math.floor((Math.max(midnight, Math.min(...ends.map((x) => x[0]))) - midnight) / HOUR);
  const end = Math.max(start + 2, Math.ceil((Math.max(...ends.map((x) => x[1])) - midnight) / HOUR));
  const from = midnight + start * HOUR;
  const len = (end - start) * HOUR;
  const step = Math.ceil((end - start) / 6);
  const ticks = Array.from({ length: Math.floor((end - start) / step) + 1 }, (_, i) => start + i * step);
  const cut = (spans: [number, number][]) => spans.filter(([, b]) => b > from).map(([a, b]): [number, number] => [Math.max(a, from), b]);
  const live = lives.find((l) => l.now);
  const names = namesOf(s);
  // People taken off the channel's list keep the time they were seen today.
  const ids = [...new Set([...here.map((h) => h.id), ...today.keys()])];
  const unknown = cut(lives.flatMap((l) => l.summary.unknownSpans)).sort((x, y) => x[0] - y[0]);
  const sum = (x: [number, number][]) => x.reduce((n, [a, b]) => n + b - a, 0);
  return (
    <section className="card day" style={{ padding: 24 }}>
      <div className="axis">{ticks.map((t) => { const at = ((t - start) / (end - start)) * 100; return <span key={t} style={{ left: `${at}%`, transform: at > 96 ? 'translateX(-100%)' : at > 0 ? 'translateX(-50%)' : undefined }}>{String(t % 24).padStart(2, '0')}:00</span>; })}</div>
      {ids.map((id) => {
        const spans = cut(today.get(id) ?? []);
        const on = !!live?.now?.hosts.includes(id);
        const noPhoto = !s.hosts.find((h) => h.id === id)?.photos.length;
        return [
          <span key={id} className="name" style={{ gridColumn: 1 }}><Face src={photo(id)} size={44} on={on} /><span className="truncate">{names.get(id) ?? '?'}</span></span>,
          <Spans key={id + 't'} spans={spans} from={from} len={len} now={on} />,
          <span key={id + 's'} className="sum">{spans.length ? minutes(sum(spans)) : noPhoto ? <span className="muted">ยังไม่มีรูป</span> : <span className="muted">–</span>}</span>,
        ];
      })}
      {unknown.length ? <>
        <span className="name muted" style={{ gridColumn: 1 }}><Face size={44} />ไม่รู้จัก</span>
        <Spans spans={unknown} from={from} len={len} faint />
        <span className="sum muted">{minutes(sum(unknown))}</span>
      </> : null}
    </section>
  );
}

function DropZone({ className, onFiles, onClick, children }: { className: string; onFiles: (f: File[]) => void; onClick?: () => void; children: React.ReactNode }) {
  const [over, setOver] = useState(false);
  const p = {
    className: `${className} ${over ? 'over' : ''}`,
    onDragOver: (e: React.DragEvent) => { e.preventDefault(); setOver(true); },
    onDragLeave: () => setOver(false),
    onDrop: (e: React.DragEvent) => { e.preventDefault(); setOver(false); const f = [...e.dataTransfer.files]; if (f.length) onFiles(f); },
  };
  return onClick ? <button {...p} onClick={onClick}>{children}</button> : <section {...p}>{children}</section>;
}

/** Adds photos one by one; returns what went wrong, a line each. */
function useAddPhotos(host: string) {
  const { hosts } = useData();
  const [busy, setBusy] = useState(false);
  const [notes, setNotes] = useState<string[]>([]);
  const add = async (files: File[], to = host) => {
    if (busy || !files.length) return;
    setBusy(true);
    const out: string[] = [];
    for (const f of files) {
      try {
        const r = await ask<{ warning?: string | null }>({ op: 'addPhoto', host: to, jpeg: await toJpeg(f) });
        if (r.warning) out.push(`${f.name}: ${r.warning}`);
      } catch (e) { out.push(`${f.name}: ${errMsg(e)}`); }
    }
    setNotes(out);
    setBusy(false);
    await hosts!.reload();
    return out;
  };
  return { busy, notes, add };
}

const FileInput = ({ disabled, onFiles }: { disabled?: boolean; onFiles: (f: File[]) => void }) => (
  <input type="file" accept="image/*,.heic,.heif" multiple disabled={disabled} onChange={(e) => { const f = [...(e.target.files ?? [])]; e.target.value = ''; onFiles(f); }} />
);

function PersonCard({ h, src, on, hours, onOpen, onStats }: { h: Host; src?: string; on: boolean; hours?: Hours; onOpen: () => void; onStats: () => void }) {
  const ph = useAddPhotos(h.id);
  return (
    <DropZone className="person card" onFiles={(f) => { ph.add(f); }}>
      <button className="cover" aria-label={`ดูสถิติของ ${h.name}`} title="ดูสถิติ" onClick={onStats} />
      <div className="top">
        <Face src={src} size={64} on={on} />
        <div><b className="truncate">{h.name}</b><span className={h.photos.length ? 'muted' : ''} style={h.photos.length ? undefined : { color: 'var(--primary-strong)' }}>{ph.busy ? 'กำลังเพิ่มรูป…' : h.photos.length ? `รูป ${h.photos.length} จาก 10` : 'ยังไม่มีรูป'}</span></div>
        <button className="btn icon" aria-label={`รูปและช่องของ ${h.name}`} title="รูป ช่อง และลบ" onClick={onOpen}>{Icon.dots}</button>
      </div>
      {h.photos.length
        ? <div className="hrs"><span className="muted">7 วัน<b style={{ color: 'var(--text)' }}>{hours?.week ? minutes(hours.week) : '–'}</b></span><span className="muted">เดือนนี้<b style={{ color: 'var(--text)' }}>{hours?.month ? minutes(hours.month) : '–'}</b></span><span className="more">ดูสถิติ</span></div>
        : <button className="btn fill" onClick={onOpen}>{Icon.plus} เพิ่มรูปให้จำหน้าได้</button>}
      {ph.notes.map((n) => <div key={n} className="error-text small" style={{ marginTop: 8 }}>{n}</div>)}
    </DropZone>
  );
}

interface Bar { key: string; label: string; title: string; ms: number; spans: [number, number][] }
const sumOf = (x: [number, number][]) => x.reduce((n, [a, b]) => n + b - a, 0);
const dayName = (t: number) => new Date(t).toLocaleDateString('th-TH', { weekday: 'short', day: 'numeric', month: 'short' });
const cutTo = (spans: [number, number][], from: number, to: number) => spans.filter(([a, b]) => b > from && a < to).map(([a, b]): [number, number] => [Math.max(a, from), Math.min(b, to)]);

/** The days of a month (with the stretches on camera), or the months of a year. */
function barsOf(spans: [number, number][], by: 'day' | 'month', at: Date): Bar[] {
  const y = at.getFullYear();
  const m = at.getMonth();
  const n = by === 'day' ? new Date(y, m + 1, 0).getDate() : 12;
  return Array.from({ length: n }, (_, i) => {
    const [a, b] = by === 'day' ? [new Date(y, m, i + 1), new Date(y, m, i + 2)] : [new Date(y, i, 1), new Date(y, i + 1, 1)];
    const mine = cutTo(spans, +a, +b);
    return {
      key: String(+a),
      label: by === 'day' ? String(i + 1) : a.toLocaleDateString('th-TH', { month: 'short' }),
      title: by === 'day' ? dayName(+a) : a.toLocaleDateString('th-TH', { month: 'long', year: 'numeric' }),
      ms: sumOf(mine), spans: mine,
    };
  });
}
const daysIn = (spans: [number, number][]) => new Set(spans.flatMap(([a, b]) => [new Date(a).toDateString(), new Date(b - 1).toDateString()])).size;
const stretches = (x: [number, number][]) => x.length > 3 ? `${clock(x[0][0])}–${clock(x.at(-1)![1])} (${x.length} ช่วง)` : x.map(([a, b]) => `${clock(a)}–${clock(b)}`).join(', ');

/** One person's time on a channel: which days, from when to when, and how long; by day or by month. */
function PersonStats({ h, src, handle, channel, onEdit, onClose }: { h: Host; src?: string; handle: string; channel: string; onEdit: () => void; onClose: () => void }) {
  const others = useData().hosts?.s?.sync.computers ?? 0;
  const { data: spans, error } = usePoll(() => ask<[number, number][]>({ op: 'times', host: h.id, handle }), 5000, [h.id, handle]);
  const [by, setBy] = useState<'day' | 'month'>('day');
  const [at, setAt] = useState(() => new Date(new Date().getFullYear(), new Date().getMonth(), 1));
  const move = (n: number) => setAt(new Date(at.getFullYear(), at.getMonth() + (by === 'day' ? n : 12 * n), 1));
  const now = new Date();
  const span = (d: Date) => by === 'day' ? d.getFullYear() * 12 + d.getMonth() : d.getFullYear();
  const first = spans?.length ? new Date(spans[0][0]) : now;
  const bars = barsOf(spans ?? [], by, at);
  const total = sumOf(bars.flatMap((b) => b.spans));
  const days = daysIn(bars.flatMap((b) => b.spans));
  const top = Math.max(HOUR / 2, ...bars.map((b) => b.ms));
  const rows = bars.filter((b) => b.ms > 0).reverse();
  const period = at.toLocaleDateString('th-TH', by === 'day' ? { month: 'long', year: 'numeric' } : { year: 'numeric' });
  const into = (b: Bar) => { setAt(new Date(+b.key)); setBy('day'); };
  return (
    <Modal title="สถิติไลฟ์" wide onClose={onClose}>
      <div className="times">
        <div className="row between wrap gap">
          <div className="who"><Face src={src} size={48} /><span><b className="truncate">{h.name}</b><span className="muted">ช่อง {channel}</span></span></div>
          <Pills label="ดูแบบ" items={[{ key: 'day', label: 'รายวัน' }, { key: 'month', label: 'รายเดือน' }]} value={by} onPick={setBy} />
        </div>
        <div className="row between wrap gap">
          <div className="row">
            <button className="icon-btn" aria-label="ก่อนหน้า" disabled={span(at) <= span(first)} onClick={() => move(-1)}>‹</button>
            <b className="period">{period}</b>
            <button className="icon-btn" aria-label="ถัดไป" disabled={span(at) >= span(now)} onClick={() => move(1)}>›</button>
          </div>
          <div className="sums"><span className="muted">รวม <b>{total ? minutes(total) : '–'}</b></span><span className="muted">ไลฟ์ <b>{days} วัน</b></span><span className="muted">เฉลี่ยวันละ <b>{days ? minutes(total / days) : '–'}</b></span></div>
        </div>
        {error && !spans ? <div className="alert error" style={{ margin: 0 }}>{error}</div> : null}
        <div className={`time-bars by-${by}`} aria-hidden="true">
          {bars.map((b) => <span key={b.key} className={b.ms ? 'has' : ''} data-tip={b.ms ? `${b.title} · ${minutes(b.ms)}` : undefined} onClick={by === 'month' && b.ms ? () => into(b) : undefined}><i style={{ height: b.ms ? `max(3px, calc((100% - 21px) * ${b.ms / top}))` : 0 }} /><small>{b.label}</small></span>)}
        </div>
        {!spans && !error ? <p className="muted">กำลังโหลด…</p> : rows.length ? (
          <table>
            <thead><tr><th>{by === 'day' ? 'วันที่' : 'เดือน'}</th><th>{by === 'day' ? 'ช่วงเวลา' : 'จำนวนวัน'}</th><th className="right">รวม</th></tr></thead>
            <tbody>
              {rows.map((b) => (
                <tr key={b.key}>
                  <td>{by === 'day' ? b.title : <button className="link" onClick={() => into(b)}>{b.title}</button>}</td>
                  <td className="muted" title={by === 'day' && b.spans.length > 3 ? b.spans.map(([a, z]) => `${clock(a)}–${clock(z)}`).join('\n') : undefined}>{by === 'day' ? stretches(b.spans) : `${daysIn(b.spans)} วัน`}</td>
                  <td className="right"><b>{minutes(b.ms)}</b></td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : <p className="muted">{h.name} ยังไม่มีเวลาไลฟ์ใน{by === 'day' ? 'เดือน' : 'ปี'}นี้</p>}
        <div className="row between wrap gap">
          <span className="muted small">{others ? `รวมกับอีก ${others} เครื่องที่ซิงก์ ช่วงที่ซ้อนกันนับครั้งเดียว` : 'นับเฉพาะไลฟ์ที่เครื่องนี้ดูอยู่'}</span>
          <button className="btn" onClick={onEdit}>รูปและช่อง</button>
        </div>
      </div>
    </Modal>
  );
}

function PersonDialog({ h, channels, run, onClose }: { h: Host; channels: { key: string; label: string }[]; run: Run; onClose: () => void }) {
  const ph = useAddPhotos(h.id);
  const [gone, setGone] = useState(false);
  if (gone) {
    return <Confirm title={`ลบ ${h.name}`} text="ลบรูป ข้อมูลใบหน้า และเวลาของคนนี้ออกจากทุกไลฟ์ ทั้งในเครื่องนี้ เครื่องที่ซิงก์ และบน Supabase กู้คืนไม่ได้" confirmLabel="ลบคนนี้" danger onClose={onClose}
      onConfirm={async () => { await run({ op: 'removeHost', host: h.id }, `ลบ ${h.name} แล้ว`); }} />;
  }
  return (
    <Modal title={h.name} onClose={onClose}>
      <DropZone className="" onFiles={(f) => { ph.add(f); }}>
        <b>รูป {h.photos.length} จาก 10</b>
        <p className="muted small" style={{ margin: 0 }}>เลือกรูปที่ฉาก แสง และมุมหน้าต่างกัน จะจำได้แม่นขึ้น</p>
        <div className="host-photos">
          {h.photos.map((p) => <HostPhoto key={p} id={p} name={h.name} onRemove={() => run({ op: 'removePhoto', photo: p })} />)}
          {h.photos.length < 10 ? <label className="host-drop"><FileInput disabled={ph.busy} onFiles={(f) => { ph.add(f); }} />{ph.busy ? 'กำลังเพิ่ม…' : '+ เพิ่มรูป'}</label> : null}
        </div>
        {ph.notes.map((n) => <div key={n} className="error-text small" style={{ marginTop: 8 }}>{n}</div>)}
      </DropZone>
      <b style={{ display: 'block', margin: '20px 0 8px' }}>จับเวลาในช่อง</b>
      <div className="col" style={{ gap: 8 }}>
        {channels.map((c) => <label key={c.key} className="switch-row"><input type="checkbox" checked={h.channels.includes(c.key)} onChange={(e) => run({ op: 'hostChannel', host: h.id, handle: c.key, on: e.target.checked })} />{c.label}</label>)}
      </div>
      <div className="row between gap" style={{ marginTop: 24 }}>
        <button className="btn danger-line" onClick={() => setGone(true)}>{Icon.trash} ลบคนนี้</button>
        <button className="btn fill" onClick={onClose}>เสร็จแล้ว</button>
      </div>
    </Modal>
  );
}

function AddPerson({ handle, title, files, onClose }: { handle: string; title: string; files: File[]; onClose: () => void }) {
  const { hosts } = useData();
  const [name, setName] = useState('');
  const [ok, setOk] = useState(false);
  const [list, setList] = useState(files);
  const ph = useAddPhotos('');
  const submit = async () => {
    try {
      await ask({ op: 'addHost', name, consent: ok, handle });
      const s = await ask<HostsState>({ op: 'state', all: false });
      const made = s.hosts.filter((h) => h.name === name.trim() && h.channels.includes(handle.toLowerCase())).at(-1);
      const bad = made && list.length ? await ph.add(list, made.id) : [];
      await hosts!.reload();
      if (bad?.length) bad.forEach((b) => toast(b, 'error'));
      else toast(`เพิ่ม ${name.trim()} แล้ว`);
      onClose();
    } catch (e) { toast(errMsg(e), 'error'); }
  };
  return (
    <Modal title="เพิ่มคนไลฟ์" onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); if (name.trim() && ok && !ph.busy) submit(); }}>
        <label className="field" style={{ marginTop: 0 }}><span>ชื่อ</span><input autoFocus value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder="ชื่อคนไลฟ์" /></label>
        <DropZone className="" onFiles={(f) => setList([...list, ...f].slice(0, 10))}>
          <label className="host-drop" style={{ width: '100%' }}><FileInput onFiles={(f) => setList([...list, ...f].slice(0, 10))} />{list.length ? `เลือกแล้ว ${list.length} รูป กดเพื่อเพิ่มอีก` : 'เลือกรูป หรือลากมาวาง (ใส่ทีหลังได้)'}</label>
        </DropZone>
        <label className="switch-row" style={{ alignItems: 'flex-start', margin: '16px 0' }}>
          <input type="checkbox" checked={ok} onChange={(e) => setOk(e.target.checked)} />
          <span className="small">{hosts!.s?.sync.code ? SYNC_CONSENT : 'เจ้าของใบหน้ายินยอมให้ใช้รูปเพื่อจับเวลาไลฟ์ และให้เก็บชื่อกับเวลาบน Supabase แล้ว'}</span>
        </label>
        <p className="muted small">จะจับเวลาในช่อง {title} เพิ่มช่องอื่นได้ทีหลัง</p>
        <div className="row end gap">
          <button type="button" className="btn ghost" onClick={onClose}>ยกเลิก</button>
          <button className="btn primary" disabled={!name.trim() || !ok || ph.busy}>{ph.busy ? 'กำลังเพิ่มรูป…' : 'เพิ่มคน'}</button>
        </div>
      </form>
    </Modal>
  );
}

const SYNC_CONSENT = 'เจ้าของใบหน้ายินยอมให้ใช้รูปเพื่อจับเวลาไลฟ์ และให้เก็บชื่อ เวลา และรูปกับข้อมูลใบหน้า (เข้ารหัสไว้) บน Supabase แล้ว';

/** One list on several computers: starts it, joins it with a code, shows how it goes. */
function SyncCard({ s, run }: { s: HostsState; run: Run }) {
  const { code, lastAt, error, ended, waiting, computers } = s.sync;
  const [open, setOpen] = useState<'' | 'start' | 'join' | 'stop'>('');
  const [show, setShow] = useState(false);
  const copy = async () => {
    try { await navigator.clipboard.writeText(code!); toast('คัดลอกรหัสแล้ว ส่งให้เครื่องอื่นของคุณเท่านั้น'); } catch { setShow(true); toast('คัดลอกไม่ได้ เลือกรหัสแล้วคัดลอกเอง', 'error'); }
  };
  return (
    <section className="card sync">
      <div className="row between wrap gap">
        <div className="what">
          <h3>ใช้รายชื่อเดียวกันหลายเครื่อง</h3>
          <span className="muted">{!code ? 'เพิ่มคนและรูปที่เครื่องเดียว เครื่องอื่นได้เหมือนกันเอง และรวมเวลาของทุกเครื่องให้'
            : waiting ? `กำลังโหลดรูปจากเครื่องอื่น เหลือ ${waiting} รูป`
              : lastAt ? `รายชื่อตรงกันล่าสุด ${clock(lastAt)} น.${computers ? ` · รวมเวลาจากอีก ${computers} เครื่องแล้ว` : ''}` : 'กำลังเช็กรายชื่อ…'}</span>
        </div>
        {code ? <button className="btn" onClick={() => setOpen('stop')}>เลิกซิงก์</button> : (
          <div className="row wrap gap">
            <button className="btn" onClick={() => setOpen('join')}>ใส่รหัสจากเครื่องอื่น</button>
            <button className="btn fill" onClick={() => setOpen('start')}>เริ่มที่เครื่องนี้</button>
          </div>
        )}
      </div>
      {error ? <div className="alert error" style={{ margin: '14px 0 0' }}>ซิงก์ไม่ได้: {error} แอปจะลองใหม่เอง</div> : null}
      {ended ? <p className="muted" style={{ margin: '14px 0 0' }}>เครื่องอื่นลบรายชื่อที่ใช้ร่วมกันแล้ว คนและรูปในเครื่องนี้ยังอยู่ครบ</p> : null}
      {code ? (
        <div className="code">
          <code>{show ? code : code.replace(/[^-]/g, '•')}</code>
          <button className="btn ghost" onClick={() => setShow(!show)}>{show ? 'ซ่อน' : 'ดูรหัส'}</button>
          <button className="btn" onClick={copy}>คัดลอกรหัส</button>
          <small className="muted">ใส่รหัสนี้ที่เครื่องอื่น ครั้งเดียวพอ ใครมีรหัสก็เห็นรูป แก้รายชื่อ และสั่งให้เครื่องนี้อัปเดตแอปเป็นรุ่นใหม่ได้ อย่าส่งให้คนนอก</small>
        </div>
      ) : null}
      {open === 'start' || open === 'join' ? <SyncDialog join={open === 'join'} people={s.hosts.map((h) => h.name)} onClose={() => setOpen('')} /> : null}
      {open === 'stop' ? (
        <Modal title="เลิกซิงก์" onClose={() => setOpen('')}>
          <p style={{ marginTop: 0 }}>คนและรูปที่มีอยู่แล้วในแต่ละเครื่องยังอยู่ครบ แต่ต่อไปแก้ที่เครื่องไหนก็เปลี่ยนแค่เครื่องนั้น</p>
          <div className="col" style={{ gap: 10 }}>
            <button className="btn fill" onClick={async () => { await run({ op: 'syncStop', wipe: false }, 'เครื่องนี้เลิกซิงก์แล้ว'); setOpen(''); }}>เลิกเฉพาะเครื่องนี้</button>
            <button className="btn danger-line" onClick={async () => { await run({ op: 'syncStop', wipe: true }, 'ลบรายชื่อที่ใช้ร่วมกันแล้ว'); setOpen(''); }}>{Icon.trash} เลิกทุกเครื่อง และลบรูปออกจาก Supabase</button>
          </div>
        </Modal>
      ) : null}
    </section>
  );
}

function SyncDialog({ join, people, onClose }: { join: boolean; people: string[]; onClose: () => void }) {
  const { hosts } = useData();
  const [code, setCode] = useState('');
  const [ok, setOk] = useState(false);
  const [busy, setBusy] = useState(false);
  // Joining with nobody here sends nobody's face anywhere.
  const asks = !join || people.length > 0;
  const ready = (ok || !asks) && (!join || !!code.trim()) && !busy;
  const submit = async () => {
    setBusy(true);
    try {
      await ask(join ? { op: 'syncJoin', code, consent: ok } : { op: 'syncStart', consent: ok });
      toast(join ? 'ซิงก์กับเครื่องอื่นแล้ว' : 'เริ่มซิงก์แล้ว คัดลอกรหัสไปใส่ที่เครื่องอื่น');
      await hosts!.reload();
      onClose();
    } catch (e) { toast(errMsg(e), 'error'); setBusy(false); }
  };
  return (
    <Modal title={join ? 'ใส่รหัสจากเครื่องอื่น' : 'เริ่มซิงก์จากเครื่องนี้'} onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); if (ready) submit(); }}>
        {join
          ? <label className="field" style={{ marginTop: 0 }}><span>รหัสซิงก์</span><input autoFocus value={code} onChange={(e) => setCode(e.target.value)} placeholder="XXXX-XXXX-XXXX-…" spellCheck={false} autoComplete="off" /></label>
          : <p style={{ marginTop: 0 }}>รายชื่อ รูป และข้อมูลใบหน้าจะถูกเข้ารหัสในเครื่องนี้ แล้วเก็บไว้บน Supabase เปิดอ่านได้เฉพาะเครื่องที่มีรหัสซิงก์</p>}
        {asks ? (
          <label className="switch-row" style={{ alignItems: 'flex-start', margin: '16px 0' }}>
            <input type="checkbox" checked={ok} onChange={(e) => setOk(e.target.checked)} />
            <span className="small">{people.length ? <><b>{people.join(', ')}</b><br /></> : null}{SYNC_CONSENT}</span>
          </label>
        ) : null}
        <p className="muted small">เครื่องที่ใช้รหัสเดียวกันสั่งให้กันอัปเดตแอปเป็นรุ่นใหม่ได้ แอปจะทำตอนไม่มีไลฟ์ และแจ้งก่อน 2 นาที</p>
        <div className="row end gap">
          <button type="button" className="btn ghost" onClick={onClose}>ยกเลิก</button>
          <button className="btn primary" disabled={!ready}>{busy ? 'กำลังซิงก์…' : join ? 'ซิงก์เครื่องนี้' : 'เริ่มซิงก์'}</button>
        </div>
      </form>
    </Modal>
  );
}

function HostPhoto({ id, name, onRemove }: { id: string; name: string; onRemove: () => void }) {
  const [src, setSrc] = useState(cache.get(id) ?? '');
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    loadPhoto(id).then((b) => { if (alive.current) setSrc(b); }).catch(() => {});
    return () => { alive.current = false; };
  }, [id]);
  return (
    <div className="host-photo">
      {src ? <img src={src} alt={`รูปของ ${name}`} /> : null}
      <button onClick={() => { cache.delete(id); onRemove(); }} aria-label={`ลบรูปนี้ของ ${name}`}>✕</button>
    </div>
  );
}
