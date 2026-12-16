import { useEffect, useState } from 'react';
import { api, type HostLive } from '../api';
import { go } from '../App';
import { errMsg, missing, nextMessage, onlyHelper, useData, watch, watchAll, type Channel } from '../data';
import { formatCountdown, secondsUntil } from '../format';
import { Confirm, Face, Icon, More, Notice, TILES, Tile, toast, useNow } from '../ui';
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
  const all = d.channels.filter((c) => !onlyHelper(c, d));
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

      {live.length ? <div className="live-grid">{live.map((c) => <LiveCard key={c.id} c={c} />)}</div> : null}
      {live.length && idle.length ? <h2 className="sub-h">ยังไม่ไลฟ์</h2> : null}
      {idle.map((c) => <IdleRow key={c.id} c={c} />)}
      {adding ? <AddChannel onClose={() => setAdding(false)} /> : null}
    </div>
  );
}

/** Trouble between the assistant and this live, in plain words; '' when all is well. */
export function trouble(c: Channel, on: boolean): string {
  if (!c.live || !c.joined || !on) return '';
  if (c.hub?.hubNote) return c.hub.hubNote;
  if (c.hub?.hubSeen && Date.now() - new Date(c.hub.hubSeen).getTime() < 30000) return '';
  return c.shot?.noChat ? 'เข้าไลฟ์แล้ว แต่ TikTok ยังไม่ส่งแชทมา' : 'ผู้ช่วยกำลังเข้าห้องไลฟ์';
}

function LiveCard({ c }: { c: Channel }) {
  const { hub, hosts } = useData();
  const next = nextMessage(hub, c.hub);
  const l = c.account?.live;
  const bad = trouble(c, hub.enabled);
  return (
    <section className="card live-card">
      <div className="top">
        <Tile name={c.name} icon={c.icon} photo={c.photo} size={76} />
        <div>
          <a className="ch-name" href={`#/channel/${c.id}`}>{c.name}</a>
          <div className="muted truncate">{c.handle ? '@' + c.handle : 'ยังไม่ได้ใส่ชื่อ @'}</div>
        </div>
        <LivePill c={c} />
      </div>

      {c.host ? <OnCamera l={c.host} /> : hosts && c.handle && !hosts.isOn(c.handle)
        ? <div className="muted">ยังไม่ได้จับเวลาคนไลฟ์ของช่องนี้ <a href={`#/channel/${c.id}`}>เปิดใช้</a></div> : null}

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
        {hub.monitor.some((m) => m.id === c.id) ? <button className="btn fill" onClick={() => watch(c.handle)}>{Icon.play} ดูจอสด</button> : null}
        <a className="btn" href={`#/channel/${c.id}`}>เปิดช่อง</a>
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

function IdleRow({ c }: { c: Channel }) {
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
    <section className="card idle">
      <Tile name={c.name} icon={c.icon} photo={c.photo} size={48} />
      <div>
        <a className="ch-name" href={`#/channel/${c.id}`}>{c.name}</a>
        <div className="muted truncate">{text}</div>
      </div>
      {ready ? <StartButton c={c} /> : todo.length ? <a className="btn" href={`#/channel/${c.id}/setup/${todo[0].section}`}>ตั้งค่าต่อ</a> : null}
      <More label={`เพิ่มเติมของ ${c.name}`}>
        <button onClick={() => go(`channel/${c.id}`)}>เปิดช่อง</button>
        <button onClick={() => go(`channel/${c.id}/setup`)}>แก้ชื่อและรูปช่อง</button>
        {a ? <button onClick={() => go(`channel/${c.id}/setup/clips`)}>ตั้งค่าการไลฟ์จากแอป</button> : null}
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
