import { useEffect, useRef, useState } from 'react';
import { desktop, type HostLive, type HostsRequest, type HostsState } from '../api';
import { errMsg, useData, type Channel } from '../data';
import { Confirm, Face, Icon, Modal, Notice, Pills, toast, usePoll } from '../ui';

// Who is on camera: today's hours, the people and their photos, and the time in each live.

const ask = <T,>(r: HostsRequest) => desktop()!.hosts!(r) as Promise<T>;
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
  const { data: s, reload } = usePoll<HostsState | null>(async () => (desktop()?.hosts ? ask<HostsState>({ op: 'state', all }) : null), 3000, [all]);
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
  const key = [...first.values()].join();
  useEffect(() => {
    let alive = true;
    for (const id of first.values()) if (!cache.has(id)) loadPhoto(id).then(() => alive && again((n) => n + 1)).catch(() => {});
    return () => { alive = false; };
  }, [key]); // eslint-disable-line react-hooks/exhaustive-deps
  return (host) => cache.get(first.get(host) ?? '');
}

/** Who the last look at the video showed, each with how long they have been on this time. */
export function onCamera(l: HostLive, s: HostsState): { people: { id: string; name: string; ms: number }[]; note: string } {
  const f = l.now;
  if (!f) return { people: [], note: '' };
  if (f.black) return { people: [], note: 'วิดีโอยังไม่เล่น' };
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

export function HostsPage() {
  const d = useData();
  const tool = d.hosts!;
  const s = tool.s;
  const photo = usePhotos(s);
  const run = useRun();
  const [picked, setPicked] = useState('');
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState<File[] | null>(null);
  if (!s) return <div className="page muted">กำลังโหลด…</div>;

  // Every channel with an @name, then names that only old lives or people still carry.
  const known = new Map<string, Channel>();
  for (const c of d.channels) if (c.handle && (c.id !== d.hub.accountId || c.joined)) known.set(c.handle.toLowerCase(), c);
  const all = [...new Set([...known.keys(), ...s.channels, ...s.hosts.flatMap((h) => h.channels), ...s.lives.map((l) => l.handle.toLowerCase())])];
  const now = s.lives.find((l) => l.now);
  const on = all.includes(picked) ? picked : now?.handle.toLowerCase() ?? all.find((c) => s.channels.includes(c)) ?? all[0] ?? '';
  const title = (h: string) => known.get(h)?.name ?? '@' + h;
  const ch = known.get(on);
  const here = s.hosts.filter((h) => h.channels.includes(on));
  const nowhere = s.hosts.filter((h) => !h.channels.length);
  const hours = new Map(s.hours.filter((x) => x.handle === on).map((x) => [x.host, x]));
  const live = s.lives.find((l) => l.now && l.handle.toLowerCase() === on);
  const person = open ? s.hosts.find((h) => h.id === open) : undefined;
  const card = (h: Host) => <PersonCard key={h.id} h={h} src={photo(h.id)} on={!!live?.now?.hosts.includes(h.id)} hours={hours.get(h.id)} onOpen={() => setOpen(h.id)} />;

  return (
    <div className="page">
      <header className="page-head">
        <h1>วันนี้ใครไลฟ์กี่ชั่วโมง</h1>
        {all.length > 1 ? <Pills label="ช่อง" items={all.map((k) => ({ key: k, label: title(k) }))} value={on} onPick={setPicked} /> : null}
      </header>

      {!on ? <Notice action={<a className="btn" href="#/">ไปหน้าช่อง</a>}>ยังไม่มีช่อง เพิ่มช่องพร้อมชื่อ @ ก่อน แล้วค่อยเพิ่มคนไลฟ์</Notice>
        : !s.channels.includes(on) ? <Notice action={ch ? <button className="btn" onClick={async () => { if (!ch.joined && !(await d.save({ channels: [...d.hub.channels, ch.id] }))) return; await tool.setOn(ch.handle, true); }}>เปิดจับเวลา</button> : null}>ยังไม่ได้เปิดจับเวลาคนไลฟ์ของ {title(on)}</Notice>
        : ch && !ch.joined ? <Notice action={<button className="btn" disabled={d.busy} onClick={() => d.save({ channels: [...d.hub.channels, ch.id] }, `ผู้ช่วยจะเข้าไลฟ์ ${ch.name}`)}>ให้ผู้ช่วยเข้าไลฟ์</button>}>ผู้ช่วยยังไม่เข้าไลฟ์ {title(on)} จึงจับเวลาไม่ได้</Notice>
        : !d.hub.enabled ? <Notice action={<button className="btn" disabled={d.busy} onClick={() => d.switchOn(true)}>เปิดผู้ช่วย</button>}>ผู้ช่วยปิดอยู่ จึงยังไม่จับเวลา</Notice> : null}
      {s.error ? <div className="alert error">จับเวลาไม่ได้: {s.error}</div> : null}

      {on ? <>
        <Today s={s} handle={on} here={here} hours={hours} photo={photo} />

        <div className="row between wrap gap" style={{ margin: '28px 0 16px' }}>
          <h2 style={{ margin: 0 }}>คนที่จับเวลาในช่องนี้</h2>
          <span className="muted">{ch ? <><a href={`#/channel/${ch.id}/past`}>เวลาแยกแต่ละไลฟ์</a> · </> : null}รูปอยู่ในเครื่องนี้เท่านั้น</span>
        </div>
        <div className="people">
          {here.map(card)}
          <DropZone className="person add card" onFiles={setAdding} onClick={() => setAdding([])}>
            {Icon.plus}<b>เพิ่มคนไลฟ์</b><span className="muted">ลากรูปมาวางที่นี่ก็ได้</span>
          </DropZone>
        </div>
        {!ch ? <><h2 style={{ margin: '28px 0 12px' }}>เวลาในแต่ละไลฟ์</h2><HostLives handle={on} /></> : null}
      </> : null}

      {nowhere.length ? <><h2 style={{ margin: '28px 0 12px' }}>ยังไม่ได้เลือกช่อง</h2><div className="people">{nowhere.map(card)}</div></> : null}

      {adding ? <AddPerson key={on} handle={on} title={title(on)} files={adding} onClose={() => setAdding(null)} /> : null}
      {person ? <PersonDialog h={person} channels={all.map((k) => ({ key: k, label: title(k) }))} run={run} onClose={() => setOpen(null)} /> : null}
    </div>
  );
}

type Host = HostsState['hosts'][number];
type Hours = HostsState['hours'][number];

const HOUR = 3600000;
/** Today's lives of a channel on one clock. */
function Today({ s, handle, here, hours, photo }: { s: HostsState; handle: string; here: Host[]; hours: Map<string, Hours>; photo: (id: string) => string | undefined }) {
  const midnight = new Date().setHours(0, 0, 0, 0);
  const lives = s.lives.filter((l) => l.handle.toLowerCase() === handle && l.summary.end > midnight);
  if (!lives.length) return <section className="card muted">วันนี้ยังไม่มีไลฟ์ที่จับเวลา</section>;
  const start = Math.floor((Math.max(midnight, Math.min(...lives.map((l) => l.summary.start))) - midnight) / HOUR);
  const end = Math.max(start + 2, Math.ceil((Math.max(...lives.map((l) => l.summary.end)) - midnight) / HOUR));
  const from = midnight + start * HOUR;
  const len = (end - start) * HOUR;
  const step = Math.ceil((end - start) / 6);
  const ticks = Array.from({ length: Math.floor((end - start) / step) + 1 }, (_, i) => start + i * step);
  const cut = (spans: [number, number][]) => spans.filter(([, b]) => b > from).map(([a, b]): [number, number] => [Math.max(a, from), b]);
  const live = lives.find((l) => l.now);
  const names = namesOf(s);
  // People taken off the channel's list keep the time they were seen today.
  const ids = [...new Set([...here.map((h) => h.id), ...lives.flatMap((l) => l.summary.people.map((p) => p.id))])];
  const unknown = cut(lives.flatMap((l) => l.summary.unknownSpans)).sort((x, y) => x[0] - y[0]);
  const sum = (x: [number, number][]) => x.reduce((n, [a, b]) => n + b - a, 0);
  return (
    <section className="card day" style={{ padding: 24 }}>
      <div className="axis">{ticks.map((t) => { const at = ((t - start) / (end - start)) * 100; return <span key={t} style={{ left: `${at}%`, transform: at > 96 ? 'translateX(-100%)' : at > 0 ? 'translateX(-50%)' : undefined }}>{String(t % 24).padStart(2, '0')}:00</span>; })}</div>
      {ids.map((id) => {
        const spans = cut(lives.flatMap((l) => l.summary.people.find((p) => p.id === id)?.spans ?? [])).sort((x, y) => x[0] - y[0]);
        const on = !!live?.now?.hosts.includes(id);
        const noPhoto = !s.hosts.find((h) => h.id === id)?.photos.length;
        return [
          <span key={id} className="name" style={{ gridColumn: 1 }}><Face src={photo(id)} size={44} on={on} /><span className="truncate">{names.get(id) ?? '?'}</span></span>,
          <Spans key={id + 't'} spans={spans} from={from} len={len} now={on} />,
          <span key={id + 's'} className="sum">{spans.length ? minutes(hours.get(id)?.today || sum(spans)) : noPhoto ? <span className="muted">ยังไม่มีรูป</span> : <span className="muted">–</span>}</span>,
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

function PersonCard({ h, src, on, hours, onOpen }: { h: Host; src?: string; on: boolean; hours?: Hours; onOpen: () => void }) {
  const ph = useAddPhotos(h.id);
  return (
    <DropZone className="person card" onFiles={(f) => { ph.add(f); }}>
      <div className="top">
        <Face src={src} size={64} on={on} />
        <div><b className="truncate">{h.name}</b><span className={h.photos.length ? 'muted' : ''} style={h.photos.length ? undefined : { color: 'var(--primary-strong)' }}>{ph.busy ? 'กำลังเพิ่มรูป…' : h.photos.length ? `รูป ${h.photos.length} จาก 10` : 'ยังไม่มีรูป'}</span></div>
        <button className="btn icon" aria-label={`รูปและช่องของ ${h.name}`} title="รูป ช่อง และลบ" onClick={onOpen}>{Icon.dots}</button>
      </div>
      {h.photos.length
        ? <div className="hrs"><span className="muted">7 วัน<b style={{ color: 'var(--text)' }}>{hours?.week ? minutes(hours.week) : '–'}</b></span><span className="muted">เดือนนี้<b style={{ color: 'var(--text)' }}>{hours?.month ? minutes(hours.month) : '–'}</b></span></div>
        : <button className="btn fill" onClick={onOpen}>{Icon.plus} เพิ่มรูปให้จำหน้าได้</button>}
      {ph.notes.map((n) => <div key={n} className="error-text small" style={{ marginTop: 8 }}>{n}</div>)}
    </DropZone>
  );
}

function PersonDialog({ h, channels, run, onClose }: { h: Host; channels: { key: string; label: string }[]; run: Run; onClose: () => void }) {
  const ph = useAddPhotos(h.id);
  const [gone, setGone] = useState(false);
  if (gone) {
    return <Confirm title={`ลบ ${h.name}`} text="ลบรูป ข้อมูลใบหน้า และเวลาของคนนี้ออกจากทุกไลฟ์ ทั้งในเครื่องนี้และบน Supabase กู้คืนไม่ได้" confirmLabel="ลบคนนี้" danger onClose={onClose}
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
          <span className="small">เจ้าของใบหน้ายินยอมให้ใช้รูปเพื่อจับเวลาไลฟ์ และให้เก็บชื่อกับเวลาบน Supabase แล้ว</span>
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
