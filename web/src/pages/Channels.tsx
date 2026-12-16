import { useEffect, useRef, useState } from 'react';
import { api, desktop, type HostLive } from '../api';
import { go } from '../App';
import { errMsg, missing, nextMessage, onlyHelper, useData, watch, watchAll, type Channel } from '../data';
import { formatCountdown, secondsUntil } from '../format';
import { Confirm, Face, Icon, More, Notice, Star, TILES, Tile, toast, useNow } from '../ui';
import { AddChannel, DeleteChannel } from './ChannelForms';
import { clock, minutes, namesOf, onCamera, ribbon, usePhotos } from './Hosts';

/** h:mm:ss since a live started. */
export const elapsed = (ms: number) => {
  const s = Math.max(0, Math.floor(ms / 1000));
  const p = (n: number) => String(n).padStart(2, '0');
  return `${Math.floor(s / 3600)}:${p(Math.floor((s % 3600) / 60))}:${p(s % 60)}`;
};

export function LivePill({ c }: { c: Channel }) {
  const now = useNow();
  if (!c.live) return null;
  if (c.account?.live?.state === 'starting') return <span className="live-pill">กำลังเปิดไลฟ์</span>;
  return <span className="live-pill">ไลฟ์ {c.since ? elapsed(now - c.since) : 'อยู่'}</span>;
}

/** Starting and stopping a live from this app. */
export function useLiveSwitch(c: Channel) {
  const { reload } = useData();
  const [busy, setBusy] = useState(false);
  const run = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    try { await fn(); } catch (e) { toast(errMsg(e), 'error'); }
    await reload();
    setBusy(false);
  };
  return {
    busy,
    start: () => run(async () => {
      const r = await api.startLive(c.id);
      toast('เปิดไลฟ์แล้ว');
      r.warnings?.forEach((w) => toast(w, 'info'));
    }),
    stop: () => run(async () => { await api.stopLive(c.id); toast('สั่งปิดไลฟ์แล้ว'); }),
  };
}

export function StopButton({ c }: { c: Channel }) {
  const sw = useLiveSwitch(c);
  const [ask, setAsk] = useState(false);
  return (
    <>
      <button className="btn danger-line" disabled={sw.busy} onClick={() => setAsk(true)}>{Icon.stop} ปิดไลฟ์</button>
      {ask ? <Confirm title={`ปิดไลฟ์ ${c.name}`} text="คลิปจะหยุดเล่นและไลฟ์บน TikTok จะจบ" confirmLabel="ปิดไลฟ์" danger onClose={() => setAsk(false)} onConfirm={sw.stop} /> : null}
    </>
  );
}

export function StartButton({ c }: { c: Channel }) {
  const sw = useLiveSwitch(c);
  return <button className="btn primary" disabled={sw.busy} onClick={sw.start}>{Icon.play} {sw.busy ? 'กำลังเปิด…' : c.account?.nextRestartAt ? 'เริ่มตอนนี้' : 'เริ่มไลฟ์'}</button>;
}

export function ChannelsPage() {
  const d = useData();
  const [adding, setAdding] = useState(false);
  const listed = d.channels.filter((c) => !onlyHelper(c, d));
  // Only channels that stand together can change places: live or not, with a star or without.
  const sort = useSort(listed.map((c) => ({ id: c.id, group: `${c.live} ${c.star}` })), (ids) => d.save({ order: [...ids, ...d.channels.map((c) => c.id).filter((id) => !ids.includes(id))] }));
  const all = sort.ids.map((id) => listed.find((c) => c.id === id)!);
  const live = all.filter((c) => c.live);
  const idle = all.filter((c) => !c.live);
  // A clip channel that can go live needs no assistant: don't hold its seller up with the steps.
  const usable = d.signedIn || live.length > 0 || all.some((c) => c.account && missing(c.account).length === 0);
  const [steps, setSteps] = useState(false);
  const [skipped, setSkipped] = useState(false);
  const need = !all.length || !usable;
  useEffect(() => { if (need) setSteps(true); }, [need]);

  if (!skipped && (need || (steps && !d.hub.enabled))) return <FirstUse channels={all} onSkip={all.length ? () => setSkipped(true) : undefined} />;

  return (
    <div className="page">
      <header className="page-head">
        <h1>{live.length ? `กำลังไลฟ์ ${live.length} ช่อง` : 'ยังไม่มีช่องไหนไลฟ์อยู่'}</h1>
        <div className="row gap">
          {d.hub.monitor.length ? <button className="btn" onClick={watchAll}>{Icon.grid} ดูทุกจอ</button> : null}
          <button className="btn fill" onClick={() => setAdding(true)}>{Icon.plus} เพิ่มช่อง</button>
        </div>
      </header>

      {!d.signedIn
        ? <Notice action={<a className="btn" href="#/settings/helper">เข้าสู่ระบบ</a>}>{d.helper?.hasCookie ? 'บัญชีของผู้ช่วยหลุดจากระบบ TikTok จึงเก็บแชทและจับเวลาไม่ได้' : 'ผู้ช่วยยังไม่ได้เข้าสู่ระบบ TikTok จึงเก็บแชทและจับเวลาไม่ได้'}</Notice>
        : !d.hub.enabled
          ? <Notice action={<button className="btn" disabled={d.busy} onClick={() => d.switchOn(true)}>เปิดผู้ช่วย</button>}>ผู้ช่วยปิดอยู่ ตอนนี้จึงไม่เก็บแชท ไม่จับเวลา และไม่ส่งข้อความให้ช่องไหน</Notice>
          : null}

      {live.length ? <div className="live-grid">{live.map((c) => <LiveCard key={c.id} c={c} move={sort.item(c.id, c.name)} />)}</div> : null}
      {live.length && idle.length ? <h2 className="sub-h">ยังไม่ไลฟ์</h2> : null}
      {idle.map((c) => <IdleRow key={c.id} c={c} move={sort.item(c.id, c.name)} />)}
      {adding ? <AddChannel onClose={() => setAdding(false)} /> : null}
    </div>
  );
}

interface Move { box: { ref: (el: HTMLElement | null) => void; className: string }; grip: React.ReactNode }

/** Putting things in another order with the pointer (they make room under it) or the arrow keys. */
function useSort(items: { id: string; group: string }[], keep: (ids: string[]) => Promise<unknown>) {
  const now = items.map((i) => i.id);
  const els = useRef(new Map<string, HTMLElement>());
  const latest = useRef(items);
  latest.current = items;
  const [held, setHeld] = useState('');
  const [moved, setMoved] = useState<string[] | null>(null);
  const stop = useRef<() => void>(() => {});
  useEffect(() => () => stop.current(), []);
  // A channel added or removed meanwhile: what was held no longer fits.
  const ids = moved && moved.length === now.length && moved.every((id) => now.includes(id)) ? moved : now;
  const groupOf = (id: string) => latest.current.find((i) => i.id === id)?.group;
  const swap = (list: string[], id: string, over: string) => {
    const at = list.indexOf(over);
    const rest = list.filter((x) => x !== id);
    rest.splice(at, 0, id);
    return rest;
  };
  const finish = async (list: string[]) => { await keep(list); setMoved(null); };

  const start = (id: string, e: React.PointerEvent) => {
    if (e.button) return;
    e.preventDefault();
    const from = ids;
    let list = ids;
    let over = '';
    let y = e.clientY;
    const main = document.querySelector('.main');
    setHeld(id);
    const onMove = (p: PointerEvent) => {
      y = p.clientY;
      const hit = list.find((x) => {
        const b = els.current.get(x)?.getBoundingClientRect();
        return b && p.clientX >= b.left && p.clientX <= b.right && p.clientY >= b.top && p.clientY <= b.bottom;
      }) ?? '';
      // One change each time another one is entered: cards differ in height and would flicker.
      if (hit === over) return;
      over = hit;
      if (!hit || hit === id || groupOf(hit) !== groupOf(id)) return;
      list = swap(list, id, hit);
      setMoved(list);
    };
    const scroll = setInterval(() => {
      const b = main?.getBoundingClientRect();
      if (!main || !b) return;
      if (y < b.top + 48) main.scrollTop -= 10;
      else if (y > b.bottom - 48) main.scrollTop += 10;
    }, 16);
    const end = (save: boolean) => {
      stop.current();
      setHeld('');
      if (save && list.join() !== from.join()) finish(list);
      else setMoved(null);
    };
    const onUp = () => end(true);
    const onCancel = () => end(false);
    const onKey = (k: KeyboardEvent) => { if (k.key === 'Escape') end(false); };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
    window.addEventListener('keydown', onKey);
    stop.current = () => {
      clearInterval(scroll);
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      window.removeEventListener('keydown', onKey);
      stop.current = () => {};
    };
  };
  const step = async (id: string, by: number) => {
    const same = ids.filter((x) => groupOf(x) === groupOf(id));
    const over = same[same.indexOf(id) + by];
    if (!over) return;
    const list = swap(ids, id, over);
    setMoved(list);
    await finish(list);
    els.current.get(id)?.querySelector<HTMLElement>('.grip')?.focus();
  };
  const item = (id: string, name: string): Move => ({
    box: { ref: (el) => { if (el) els.current.set(id, el); else els.current.delete(id); }, className: held === id ? 'held' : '' },
    grip: ids.length < 2 ? null : (
      <button type="button" className="icon-btn grip" aria-label={`ย้ายที่ ${name} ลาก หรือกดลูกศรขึ้นลง`} title="ลากเพื่อย้ายที่" onPointerDown={(e) => start(id, e)}
        onKeyDown={(e) => {
          const by = { ArrowUp: -1, ArrowLeft: -1, ArrowDown: 1, ArrowRight: 1 }[e.key];
          if (by) { e.preventDefault(); step(id, by); }
        }}>{Icon.grip}</button>
    ),
  });
  return { ids, item };
}

/** The star of a channel, saved at once. */
export function ChannelStar({ c }: { c: Channel }) {
  const { hub, busy, save } = useData();
  return <Star on={c.star} name={c.name} disabled={busy} onChange={(on) => save({ stars: on ? [...(hub.stars ?? []), c.id] : (hub.stars ?? []).filter((x) => x !== c.id) })} />;
}

/** Trouble between the assistant and this live, in plain words; '' when all is well. */
export function trouble(c: Channel, on: boolean): string {
  if (!c.live || !c.joined || !on) return '';
  if (c.hub?.hubNote) return c.hub.hubNote;
  if (c.hub?.hubSeen && Date.now() - new Date(c.hub.hubSeen).getTime() < 30000) return '';
  return c.shot?.noChat ? 'เข้าไลฟ์แล้ว แต่ TikTok ยังไม่ส่งแชทมา' : 'ผู้ช่วยกำลังเข้าห้องไลฟ์';
}

/** Opens the channel's TikTok live beside the app, whether or not the assistant goes there. */
export function WatchButton({ c }: { c: Channel }) {
  if (!desktop()?.monitorLive || !c.handle) return null;
  return <button className="btn fill" onClick={() => watch(c)}>{Icon.play} ดูไลฟ์</button>;
}

function LiveCard({ c, move }: { c: Channel; move: Move }) {
  const { hub, hosts } = useData();
  const next = nextMessage(c);
  const l = c.account?.live;
  const bad = trouble(c, hub.enabled);
  return (
    <section ref={move.box.ref} className={`card live-card ${move.box.className}`}>
      <div className="top">
        <Tile name={c.name} icon={c.icon} photo={c.photo} size={76} />
        <div>
          <div className="named"><a className="ch-name" href={`#/channel/${c.id}`}>{c.name}</a><ChannelStar c={c} /></div>
          <div className="muted truncate">{c.handle ? '@' + c.handle : 'ยังไม่ได้ใส่ชื่อ @'}</div>
        </div>
        <LivePill c={c} />
        {move.grip}
      </div>

      {c.host ? <OnCamera l={c.host} /> : hosts && c.handle && !hosts.isOn(c.handle)
        ? <div className="muted">ยังไม่ได้จับเวลาคนไลฟ์ของช่องนี้ <a href={`#/channel/${c.id}/setup/hosts`}>เปิดใช้</a></div> : null}

      {l ? (
        <div>
          <div className="row between gap small"><span className="truncate">คลิป {l.clipIndex + 1}/{l.clipCount} · {l.clipName}</span><span className="muted">รอบที่ {l.loops + 1}</span></div>
          <div className="progress" style={{ marginTop: 6 }}><div style={{ width: `${l.clipDuration ? Math.min(100, (l.clipOffset / l.clipDuration) * 100) : 0}%` }} /></div>
          {l.pinned ? <div className="pin-now" style={{ marginTop: 8 }}>{Icon.pin} ปักหมุดตอนนี้: <b>{l.pinned}</b></div>
            : l.nextPin ? <div className="muted small" style={{ marginTop: 8 }}>ปักหมุดถัดไป: {l.nextPin} ใน {formatCountdown(l.nextPinIn)}</div> : null}
        </div>
      ) : null}

      <div className="muted">
        {bad ? <span className="row gap" style={{ color: 'var(--primary-strong)', marginBottom: 4 }}>{Icon.warn}{bad}</span> : null}
        {c.hub ? [`ลูกค้าคอมเมนต์ ${c.hub.chatCount.toLocaleString('th-TH')}`, `เราส่งแล้ว ${c.hub.repliesSent}`, c.hub.repliesFailed ? `ส่งไม่สำเร็จ ${c.hub.repliesFailed}` : '', next && next.in >= 0 ? `ข้อความถัดไปใน ${formatCountdown(next.in)}` : ''].filter(Boolean).join(' · ')
          : !c.joined ? 'ผู้ช่วยไม่เข้าไลฟ์ช่องนี้' : null}
      </div>

      <div className="acts">
        <WatchButton c={c} />
        <a className="btn" href={`#/channel/${c.id}`}>เปิดช่อง</a>
        <a className="btn" href={`#/channel/${c.id}/setup`}>ตั้งค่า</a>
        {l ? <StopButton c={c} /> : null}
      </div>
    </section>
  );
}

/** Who is on camera, and everyone so far in one ribbon. */
function OnCamera({ l }: { l: HostLive }) {
  const s = useData().hosts!.s!;
  const names = namesOf(s);
  const photo = usePhotos(s);
  const m = l.summary;
  const len = m.end - m.start || 1;
  const cam = onCamera(l, s);
  return (
    <div>
      <div className="on-cam" style={{ marginBottom: 10 }}>
        {cam.people.map((p) => <span key={p.id}><Face src={photo(p.id)} size={32} on /><b>{p.name}</b><span className="muted">{cam.people.length === 1 ? 'อยู่หน้ากล้อง ' : ''}{minutes(p.ms)}</span></span>)}
        {cam.note ? <span className="muted">{cam.note}</span> : null}
      </div>
      <div className="ribbon">
        {ribbon(l, names).map((r) => {
          const w = ((r.b - r.a) / len) * 100;
          return <i key={r.a} className={`${r.now ? 'now' : ''} ${r.who ? '' : 'who'} ${w < 6 ? 'slim' : ''}`} title={`${r.who || 'ไม่รู้จัก'} ${clock(r.a)}–${clock(r.b)}`} style={{ left: `${((r.a - m.start) / len) * 100}%`, width: `${w}%` }}>{w < 6 ? '' : r.who || 'ไม่รู้จัก'}</i>;
        })}
      </div>
      <div className="ends"><span>เริ่ม {clock(m.start)}</span><span>ตอนนี้</span></div>
    </div>
  );
}

function IdleRow({ c, move }: { c: Channel; move: Move }) {
  const { hub, hosts } = useData();
  const now = useNow();
  const [gone, setGone] = useState(false);
  const a = c.account;
  const todo = a ? missing(a) : [];
  const ready = !!a && !todo.length;
  const joinNote = !c.joined ? 'ผู้ช่วยไม่เข้าไลฟ์ช่องนี้' : !hub.enabled ? 'ผู้ช่วยปิดอยู่ จึงยังไม่เข้าไลฟ์' : 'ขึ้นไลฟ์เมื่อไร ผู้ช่วยเข้าไปเอง';
  const text = a?.nextRestartAt ? `พักอยู่ เปิดรอบใหม่ใน ${formatCountdown(secondsUntil(a.nextRestartAt, now))}`
    : ready ? `พร้อมไลฟ์ · เล่นคลิป "${a!.playlistName}" ${a!.clipCount} คลิป${a!.targetMode === 'test' ? ' · ลงไฟล์ทดสอบในเครื่อง' : ''}`
    : a ? `ก่อนไลฟ์: ${todo.map((t) => t.text).join(' · ')}`
    : !c.handle ? 'ยังไม่ได้ใส่ชื่อ @ ของช่อง' : joinNote;
  return (
    <section ref={move.box.ref} className={`card idle ${move.box.className}`}>
      {move.grip}
      <Tile name={c.name} icon={c.icon} photo={c.photo} size={48} />
      <div className="who">
        <div className="named"><a className="ch-name" href={`#/channel/${c.id}`}>{c.name}</a><ChannelStar c={c} /></div>
        <div className="muted truncate">{text}</div>
      </div>
      <div className="acts">
        {ready ? <StartButton c={c} /> : null}
        <WatchButton c={c} />
        <a className="btn" href={`#/channel/${c.id}/setup${todo.length ? '/' + todo[0].section : ''}`}>{todo.length ? 'ตั้งค่าต่อ' : 'ตั้งค่า'}</a>
      </div>
      <More label={`เพิ่มเติมของ ${c.name}`}>
        <button onClick={() => go(`channel/${c.id}`)}>เปิดช่อง</button>
        {hosts ? <button onClick={() => go(`channel/${c.id}/setup/hosts`)}>คนไลฟ์</button> : null}
        <button onClick={() => go(`channel/${c.id}/setup/messages`)}>ข้อความในไลฟ์</button>
        {hosts && c.handle ? <button onClick={() => go(`channel/${c.id}/past`)}>ไลฟ์ที่ผ่านมา</button> : null}
        <button className="danger-text" onClick={() => setGone(true)}>ลบช่อง</button>
      </More>
      {gone ? <DeleteChannel c={c} onClose={() => setGone(false)} /> : null}
    </section>
  );
}

/** What has to be done once, before anything works. */
function FirstUse({ channels, onSkip }: { channels: Channel[]; onSkip?: () => void }) {
  const d = useData();
  const [adding, setAdding] = useState(false);
  const have = channels.length > 0;
  const left = [have, d.signedIn, d.hub.enabled].filter((x) => !x).length;
  const cur = !have ? 1 : !d.signedIn ? 2 : 3;
  const cls = (n: number, done: boolean) => `step ${done ? 'done' : cur === n ? 'cur' : 'todo'}`;
  const mark = (n: number, done: boolean) => <span className="n">{done ? Icon.check : n}</span>;
  const first = channels[0];
  return (
    <div className="page first">
      <div className="tiles">{Object.keys(TILES).slice(0, 4).map((k) => <Tile key={k} name="" icon={k} size={76} />)}</div>
      <h1>อีก {left} ขั้นก็พร้อมใช้</h1>
      <p>ทำครั้งเดียว ครั้งต่อไปเปิดแอปแล้วใช้ได้เลย</p>
      <div className={cls(1, have)}>
        {mark(1, have)}
        <div><b>{have ? 'เพิ่มช่องแล้ว' : 'เพิ่มช่องของคุณ'}</b><span className="muted">{have ? `${first.name}${first.handle ? ' @' + first.handle : ''}${channels.length > 1 ? ` และอีก ${channels.length - 1} ช่อง` : ''}` : 'ใส่ชื่อ @ ของช่องบน TikTok'}</span></div>
        {have ? <button className="btn ghost" onClick={() => setAdding(true)}>เพิ่มอีก</button> : <button className="btn primary" onClick={() => setAdding(true)}>เพิ่มช่อง</button>}
      </div>
      <div className={cls(2, d.signedIn)}>
        {mark(2, d.signedIn)}
        <div><b>{d.signedIn ? 'เข้าสู่ระบบ TikTok แล้ว' : 'เข้าสู่ระบบ TikTok'}</b><span className="muted">{d.signedIn ? (d.helper?.handle ? '@' + d.helper.handle : d.helper?.name) : 'บัญชีที่จะเข้าไปในไลฟ์แทนคุณ ใช้บัญชีเดียวกับทุกช่อง'}</span></div>
        {d.signedIn ? <a className="btn ghost" href="#/settings/helper">เปลี่ยน</a>
          : <button className={`btn ${cur === 2 ? 'primary' : ''}`} disabled={d.busy || cur !== 2} onClick={() => d.signIn(d.helper?.id ?? '')}>เข้าสู่ระบบ</button>}
      </div>
      <div className={cls(3, d.hub.enabled)}>
        {mark(3, d.hub.enabled)}
        <div><b>เปิดผู้ช่วย</b><span className="muted">ช่องขึ้นไลฟ์เมื่อไร ผู้ช่วยเข้าไปเก็บแชทและจับเวลาให้</span></div>
        {cur === 3 ? <button className="btn primary" disabled={d.busy} onClick={() => d.switchOn(true)}>เปิดผู้ช่วย</button> : null}
      </div>
      {onSkip ? <p style={{ marginTop: 24, fontSize: 14 }}><button className="link" onClick={onSkip}>ข้ามไปหน้าช่อง</button></p> : null}
      {adding ? <AddChannel onClose={() => setAdding(false)} /> : null}
    </div>
  );
}
