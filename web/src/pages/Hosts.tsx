import { useEffect, useRef, useState } from 'react';
import { desktop, type HostLive, type HostsRequest, type HostsState, type ReplyHub } from '../api';
import { Badge, Confirm, Icon, toast, usePoll } from '../ui';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const ask = <T,>(r: HostsRequest) => desktop()!.hosts!(r) as Promise<T>;
const clock = (t: number) => new Date(t).toLocaleTimeString('th-TH', { hour: '2-digit', minute: '2-digit' });
const day = (t: number) => new Date(t).toLocaleDateString('th-TH', { day: 'numeric', month: 'short', year: 'numeric' });
const minutes = (ms: number) => {
  const m = Math.round(ms / 60000);
  return m < 1 ? 'ไม่ถึง 1 นาที' : m < 60 ? `${m} นาที` : `${Math.floor(m / 60)} ชม. ${m % 60} นาที`;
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
        if (!quiet) toast(on ? `เริ่มจับหน้า @${handle} แล้ว` : `หยุดจับหน้า @${handle} แล้ว`);
      } catch (e) { toast(errMsg(e), 'error'); }
      await reload();
    },
  };
}

const namesOf = (s: HostsState) => new Map(s.hosts.map((h) => [h.id, h.name]));

/** One line in the running live's row: who is on now, and for how long so far. */
export function HostsNow({ s, handle }: { s: HostsState | null; handle: string }) {
  const l = s?.lives.find((x) => x.now && x.handle.toLowerCase() === handle.toLowerCase());
  if (!s || !l) return null;
  return <div className="small host-live"><b>หน้ากล้อง: {who(l, namesOf(s), s)}</b> <span className="muted">· จากวิดีโอสด</span></div>;
}

/** Who is on now, the hosts and their photos, minutes per live. */
export function HostsTab({ tool, hub }: { tool: HostsTool; hub: ReplyHub }) {
  const { s, reload } = tool;
  const [picked, setPicked] = useState('');
  const [gone, setGone] = useState<{ title: string; text: string; run: () => Promise<unknown> } | null>(null);
  if (!s) return <p className="muted">กำลังโหลด…</p>;
  const run = async (r: HostsRequest, ok?: string) => {
    try { await ask(r); if (ok) toast(ok); } catch (e) { toast(errMsg(e), 'error'); }
    await reload();
  };
  const names = namesOf(s);
  const now = s.lives.filter((l) => l.now);
  const looked = new Set(hub.monitor.map((m) => m.handle.toLowerCase()));
  const idle = s.channels.filter((c) => !looked.has(c));
  // Every channel with something to show, in the order of the channel list.
  const all = [...new Set([...hub.monitor.map((m) => m.handle.toLowerCase()).filter((h) => s.channels.includes(h)), ...s.channels, ...s.hosts.flatMap((h) => h.channels), ...s.lives.map((l) => l.handle.toLowerCase())])];
  const on = all.includes(picked) ? picked : (now[0]?.handle.toLowerCase() ?? all[0] ?? '');
  const here = s.hosts.filter((h) => h.channels.includes(on));
  const nowhere = s.hosts.filter((h) => !h.channels.length);
  const lives = s.lives.filter((l) => l.handle.toLowerCase() === on);
  const hours = s.hours.filter((x) => x.handle === on);
  const choices = [...new Set([...all, ...hub.monitor.map((m) => m.handle.toLowerCase())])].filter(Boolean);
  const row = (h: Host) => (
    <HostRow key={h.id} host={h} reload={reload} choices={choices}
      onChannel={(handle, to) => run({ op: 'hostChannel', host: h.id, handle, on: to }, to ? `จับหน้า ${h.name} ใน @${handle} แล้ว` : `ไม่จับหน้า ${h.name} ใน @${handle} แล้ว`)}
      onRemove={() => setGone({ title: `ลบ ${h.name}`, text: 'ลบรูป ข้อมูลใบหน้า และเวลาของคนนี้ออกจากทุกไลฟ์ ทั้งในเครื่องนี้และบน Supabase กู้คืนไม่ได้', run: () => run({ op: 'removeHost', host: h.id }, `ลบ ${h.name} แล้ว`) })}
      onRemovePhoto={(p) => run({ op: 'removePhoto', photo: p })} />
  );
  const manage = <a href="#/replies">จัดการช่อง</a>;
  return (
    <>
      <section className="card host-now">
        {now.map((l) => (
          <div key={l.live} className="row gap wrap">
            <Badge tone="live">● @{l.handle}</Badge>
            <b className="host-who">{who(l, names, s)}</b>
            <span className="muted small">เริ่ม {clock(l.summary.start)} น. · ดูจากวิดีโอสดทุก 3 วินาที</span>
          </div>
        ))}
        {s.channels.length === 0 ? <div><b>ยังไม่ได้เปิดจับหน้าให้ช่องไหน</b><span className="muted block">ติ๊ก “จับหน้าคนไลฟ์” ที่ช่องของคุณก่อน · {manage}</span></div>
          : now.length === 0 ? <div><b>ตอนนี้ยังไม่มีไลฟ์ที่จับอยู่</b><span className="muted block">เริ่มเองเมื่อ {s.channels.map((c) => '@' + c).join(', ')} ขึ้นไลฟ์ · {manage}</span></div> : null}
        {!hub.enabled && s.channels.length ? <div className="host-stale">ผู้ช่วยไลฟ์ปิดอยู่ กด “เปิดใช้” มุมขวาบนก่อน</div> : null}
        {idle.length ? <div className="host-stale">ยังไม่ได้ติ๊ก “เข้าไลฟ์ช่องนี้” ให้ {idle.map((c) => '@' + c).join(', ')} จึงยังไม่จับหน้า · {manage}</div> : null}
        {s.error ? <div className="form-error">จับหน้าไม่ได้: {s.error}</div> : null}
      </section>

      {all.length > 1 ? (
        <div className="host-pick">
          <span className="seg">{all.map((c) => <button key={c} className={c === on ? 'on' : ''} aria-pressed={c === on} onClick={() => setPicked(c)}>@{c}</button>)}</span>
        </div>
      ) : null}

      {on ? <>
      <h2 className="host-h2">คนไลฟ์ของ @{on}</h2>
      <p className="muted small host-sub">ช่องนี้จะจับเฉพาะคนในรายชื่อนี้ · ใส่รูปได้คนละ 10 รูป เลือกที่ฉาก แสง และมุมหน้าต่างกัน · ลากรูปมาวางที่ชื่อคนได้เลย</p>
      <div className="host-grid">
        {here.map(row)}
        <AddHost key={on} handle={on} onDone={reload} />
      </div>

      <h2 className="host-h2">ชั่วโมงรวม</h2>
      {hours.length === 0 ? <p className="muted small host-sub">ยังไม่มีเวลาของคนในรายชื่อ</p> : (
        <section className="card host-hours">
          <table>
            <thead><tr><th>ชื่อ</th><th>วันนี้</th><th>7 วันล่าสุด</th><th>เดือนนี้</th></tr></thead>
            <tbody>{hours.map((x) => <tr key={x.host}><td>{names.get(x.host) ?? '?'}</td>{[x.today, x.week, x.month].map((ms, i) => <td key={i}>{ms ? minutes(ms) : '–'}</td>)}</tr>)}</tbody>
          </table>
        </section>
      )}

      <h2 className="host-h2">เวลาในแต่ละไลฟ์</h2>
      <p className="muted small host-sub">ดูจากวิดีโอสดทุก 3 วินาทีแล้วทิ้งทันที ไม่เก็บภาพ · หน้าถูกบังไม่เกิน 2 นาทียังนับต่อเนื่อง · ถ้าใช้คิดเงินหรือเวลางาน ควรมีคนตรวจซ้ำ</p>
      <div className="col gap">
        {lives.length === 0
          ? <section className="card muted">ยังไม่มีข้อมูล จะเริ่มเมื่อช่องที่เปิดไว้ขึ้นไลฟ์</section>
          : lives.map((l) => (
            <LiveRow key={l.live} l={l} s={s} names={names}
              onCheck={() => run({ op: 'recheck', live: l.live })}
              onRemove={() => setGone({ title: 'ลบผลของไลฟ์นี้', text: 'ลบเวลาที่จับไว้ ทั้งในเครื่องนี้และบน Supabase · ภาพหน้าไลฟ์ไม่ถูกลบ', run: () => run({ op: 'removeLive', live: l.live }, 'ลบแล้ว') })} />
          ))}
        {!tool.all && s.more.includes(on) ? <div><button className="btn" onClick={tool.showAll}>ดูไลฟ์ก่อนหน้า</button></div> : null}
      </div>
      </> : null}

      {nowhere.length ? <>
        <h2 className="host-h2">ยังไม่ได้เลือกช่อง</h2>
        <p className="muted small host-sub">คนเหล่านี้ยังไม่ถูกจับหน้า เลือกช่องให้ก่อน</p>
        <div className="host-grid">{nowhere.map(row)}</div>
      </> : null}
      <p className="muted small" style={{ marginTop: 20 }}>รูปที่เพิ่มและข้อมูลใบหน้าอยู่ในเครื่องนี้เท่านั้น · ส่งขึ้น Supabase เฉพาะชื่อกับเวลา · การจับหน้าไม่เกี่ยวกับ <a href="#/replies/captures">ถ่ายภาพหน้าไลฟ์</a> ซึ่งเปิดปิดแยกกัน · คนที่ไม่อยู่ในรายชื่อจะถูกนับแค่จำนวน</p>
      {gone ? <Confirm title={gone.title} text={gone.text} confirmLabel="ลบ" danger onConfirm={async () => { await gone.run(); }} onClose={() => setGone(null)} /> : null}
    </>
  );
}

type Host = HostsState['hosts'][number];

function who(l: HostLive, names: Map<string, string>, s: HostsState) {
  const f = l.now!;
  if (f.black) return 'วิดีโอยังไม่เล่น';
  const listed = s.hosts.some((h) => h.photos.length && h.channels.includes(l.handle.toLowerCase()));
  if (!listed && f.unknown) return `มีคนหน้ากล้อง ${f.unknown} คน (ช่องนี้ยังไม่มีรายชื่อพร้อมรูป)`;
  const ms = new Map(l.summary.people.map((p) => [p.id, p.ms]));
  const list = [...f.hosts.map((h) => `${names.get(h) ?? '?'} (${minutes(ms.get(h) ?? 0)})`), ...(f.unknown ? [`ไม่รู้จัก ${f.unknown} คน`] : [])];
  return list.join(', ') || 'ไม่เห็นหน้าใครตอนนี้';
}

function AddHost({ handle, onDone }: { handle: string; onDone: () => Promise<void> | void }) {
  const [name, setName] = useState('');
  const [ok, setOk] = useState(false);
  return (
    <form className="card host-add" onSubmit={async (e) => {
      e.preventDefault();
      try { await ask({ op: 'addHost', name, consent: ok, handle }); setName(''); setOk(false); } catch (x) { toast(errMsg(x), 'error'); }
      await onDone();
    }}>
      <b>เพิ่มคนใน @{handle}</b>
      <div className="row gap" style={{ marginTop: 10 }}>
        <input value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder="ชื่อคนไลฟ์" aria-label="ชื่อคนไลฟ์" />
        <button className="btn primary" disabled={!name.trim() || !ok}>เพิ่มคน</button>
      </div>
      <label className="switch-row toggle-line">
        <input type="checkbox" checked={ok} onChange={(e) => setOk(e.target.checked)} />
        <span>เจ้าของใบหน้ายินยอมให้ใช้รูปเพื่อจับเวลาไลฟ์ และให้เก็บชื่อกับเวลาบน Supabase แล้ว</span>
      </label>
    </form>
  );
}

function HostRow({ host, choices, reload, onChannel, onRemove, onRemovePhoto }: {
  host: Host; choices: string[]; reload: () => Promise<void> | void; onChannel: (handle: string, on: boolean) => void; onRemove: () => void; onRemovePhoto: (id: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [over, setOver] = useState(false);
  const [notes, setNotes] = useState<string[]>([]);
  const add = async (files: File[]) => {
    if (busy || !files.length) return;
    setBusy(true);
    const out: string[] = [];
    for (const f of files) {
      try {
        const r = await ask<{ warning?: string | null }>({ op: 'addPhoto', host: host.id, jpeg: await toJpeg(f) });
        if (r.warning) out.push(`${f.name}: ${r.warning}`);
      } catch (e) { out.push(`${f.name}: ${errMsg(e)}`); }
    }
    setNotes(out);
    setBusy(false);
    await reload();
  };
  return (
    <div className={`card host-row ${over ? 'over' : ''}`}
      onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)}
      onDrop={(e) => { e.preventDefault(); setOver(false); add([...e.dataTransfer.files]); }}>
      <div className="row between gap">
        <span><b>{host.name}</b> <span className="muted small">{host.photos.length ? `${host.photos.length}/10 รูป` : 'ยังไม่มีรูป จึงยังจับเวลาไม่ได้'}</span></span>
        <button className="btn ghost small" onClick={onRemove}>{Icon.trash} ลบคนนี้</button>
      </div>
      <div className="host-photos">
        {host.photos.map((p) => <HostPhoto key={p} id={p} name={host.name} onRemove={() => onRemovePhoto(p)} />)}
        {host.photos.length < 10 ? <label className="host-drop">
          <input type="file" accept="image/*,.heic,.heif" multiple disabled={busy} onChange={(e) => { const f = [...(e.target.files ?? [])]; e.target.value = ''; add(f); }} />
          {busy ? 'กำลังเพิ่ม…' : '+ เพิ่มรูป'}
        </label> : null}
      </div>
      {choices.length > 1 || !host.channels.length ? (
        <div className="host-on small">
          <span className="muted">จับในช่อง</span>
          {choices.map((c) => <label key={c}><input type="checkbox" checked={host.channels.includes(c)} onChange={(e) => onChannel(c, e.target.checked)} /> @{c}</label>)}
        </div>
      ) : null}
      {notes.map((n) => <div key={n} className="form-error small">{n}</div>)}
    </div>
  );
}

const cache = new Map<string, string>();
function HostPhoto({ id, name, onRemove }: { id: string; name: string; onRemove: () => void }) {
  const [src, setSrc] = useState(cache.get(id) ?? '');
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    if (!cache.has(id)) ask<string>({ op: 'photo', photo: id }).then((b) => { cache.set(id, `data:image/jpeg;base64,${b}`); if (alive.current) setSrc(cache.get(id)!); }).catch(() => {});
    return () => { alive.current = false; };
  }, [id]);
  return (
    <div className="host-photo">
      {src ? <img src={src} alt={`รูปของ ${name}`} /> : null}
      <button onClick={() => { cache.delete(id); onRemove(); }} aria-label={`ลบรูปนี้ของ ${name}`}>✕</button>
    </div>
  );
}

function LiveRow({ l, s, names, onCheck, onRemove }: { l: HostLive; s: HostsState; names: Map<string, string>; onCheck: () => void; onRemove: () => void }) {
  const m = l.summary;
  const r = s.recheck.live === l.live ? s.recheck : null;
  const len = m.end - m.start || 1;
  const bar = (spans: [number, number][]) => spans.map(([a, b]) => (
    <i key={a} style={{ left: `${((a - m.start) / len) * 100}%`, width: `${((b - a) / len) * 100}%` }} title={`${clock(a)}–${clock(b)}`} />
  ));
  const odd = [m.black && `ไม่มีวิดีโอ ${m.black} ครั้ง`, m.noFace && `ไม่เห็นหน้า ${m.noFace} ครั้ง`].filter(Boolean).join(' · ');
  return (
    <section className="card">
      <div className="row between wrap gap">
        <span><b>@{l.handle} · {day(m.start)} · {clock(m.start)} น.</b> <span className="muted small">{minutes(m.ms)} · หน้ากล้องพร้อมกันสูงสุด {m.most} คน</span></span>
        <span className="row gap">
          {l.pictures > 0 ? <button className={`btn small ${l.stale ? 'primary' : ''}`} disabled={s.recheck.running} onClick={onCheck}>{r?.running ? `กำลังตรวจ ${r.done}/${r.total}` : 'ตรวจใหม่'}</button> : null}
          <button className="btn ghost small" onClick={onRemove} aria-label="ลบผลของไลฟ์นี้">{Icon.trash}</button>
        </span>
      </div>
      {l.stale && !r?.running ? <p className="small host-stale">{l.pictures > 0 ? 'รายชื่อหรือรูปเปลี่ยนหลังไลฟ์นี้ กด “ตรวจใหม่” เพื่อใช้รายชื่อปัจจุบัน' : 'รายชื่อหรือรูปเปลี่ยนหลังไลฟ์นี้เริ่ม เวลาก่อนเปลี่ยนแก้ย้อนหลังไม่ได้ เพราะไม่ได้เก็บภาพไว้'}</p> : null}
      {r?.error ? <p className="form-error small">{r.error}</p> : null}
      {m.people.map((p) => (
        <div key={p.id} className="host-time"><span className="truncate">{names.get(p.id) ?? '?'}</span><span className="host-track">{bar(p.spans)}</span><b>{minutes(p.ms)}</b></div>
      ))}
      {m.unknownMs > 0 ? (
        <div className="host-time unknown"><span className="truncate">ไม่รู้จัก{m.unknownMost > 1 ? ` ${m.unknownMost} คน` : ''}</span><span className="host-track">{bar(m.unknownSpans)}</span><b>{minutes(m.unknownMs)}</b></div>
      ) : null}
      <p className="muted small" style={{ margin: '8px 0 0' }}>ตรวจ {m.snapshots.toLocaleString('th-TH')} ครั้ง · {clock(m.start)}–{clock(m.end)} น.{odd ? ` · ${odd}` : ''}</p>
    </section>
  );
}
