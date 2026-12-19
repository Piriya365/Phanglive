import { Fragment, useEffect, useRef, useState, type ReactNode } from 'react';
import { api, desktop, type RoomState } from '../api';
import { atOf, errMsg, missing, nextMessage, useData, type Channel, type Data } from '../data';
import { formatCountdown, secondsUntil } from '../format';
import { Empty, Face, Icon, Notice, Pills, Switch, Tile, toast, useNow, usePoll } from '../ui';
import { LiveTools } from './AccountExtras';
import { SECTIONS } from './AppLive';
import { ChannelBasics } from './ChannelForms';
import { ChannelStar, LivePill, StartButton, StopButton, WatchButton, trouble } from './Channels';
import { ShotsSetup, shotSummary } from './Captures';
import { Answers, Timed, saySummary } from './Comments';
import { SessionTable, StageLog } from './History';
import { Recaps } from './Recap';
import { HostLives, Lanes, PeopleSetup, Today, minutes, namesOf, onCamera, usePhotos } from './Hosts';

export function ChannelPage({ id, tab, section }: { id: string; tab: string; section: string }) {
  const d = useData();
  const c = d.channels.find((x) => x.id === id);
  if (!c) return <div className="page"><Empty icon={Icon.grid} title="ไม่พบช่องนี้" text="ช่องอาจถูกลบไปแล้ว" action={<a className="btn" href="#/">กลับไปหน้าช่อง</a>} /></div>;
  const on = tab === 'past' || tab === 'setup' ? tab : '';
  const todo = c.account && !c.live ? missing(c.account) : [];
  return (
    <div className="page">
      <header className="ch-head">
        <a className="btn icon" href="#/" aria-label="กลับไปหน้าช่อง" title="กลับไปหน้าช่อง">{Icon.back}</a>
        <Tile name={c.name} icon={c.icon} photo={c.photo} size={48} />
        <div className="who"><div className="named"><h1 className="truncate">{c.name}</h1><ChannelStar c={c} /></div><div className="muted">{c.handle ? atOf(c) : <a href={`#/channel/${id}/setup`}>ใส่ชื่อ @ ของช่อง</a>}</div></div>
        <LivePill c={c} />
        <div className="right">
          {!c.live ? <WatchButton c={c} /> : null}
          {c.account?.live ? <StopButton c={c} /> : c.account && !todo.length ? <StartButton c={c} /> : null}
          <Pills label="ส่วนของช่อง" value={on} href={(k) => `#/channel/${id}${k ? '/' + k : ''}`}
            items={[{ key: '', label: 'ตอนนี้' }, { key: 'past', label: 'ไลฟ์ที่ผ่านมา' }, { key: 'setup', label: 'ตั้งค่าช่อง' }]} />
        </div>
      </header>
      {on === 'past' ? <Past c={c} /> : on === 'setup' ? <Setup c={c} section={section} /> : c.live && c.sessionId ? <Live key={c.sessionId} c={c} sessionId={c.sessionId} /> : <NotLive c={c} />}
    </div>
  );
}

// ---- on now ----

function Live({ c, sessionId }: { c: Channel; sessionId: string }) {
  const { hub, hosts } = useData();
  const { data: room } = usePoll(() => api.room(sessionId), 1500, [sessionId]);
  const bad = trouble(c, hub.enabled);
  return (
    <>
      {bad ? <Notice>{bad}</Notice> : null}
      <div className="now-grid">
        <div className="col">
          <Shot id={c.id} sessionId={sessionId} taken={c.shot?.count} />
          <WatchButton c={c} />
        </div>
        <div className="col">
          {c.account?.live ? <Clip c={c} /> : null}
          {c.host ? <People c={c} /> : hosts && c.handle && hosts.isOn(c.handle) && c.joined ? <section className="card muted">กำลังรอภาพแรกจากวิดีโอสด เพื่อดูว่าใครอยู่หน้ากล้อง</section> : null}
          {c.hub ? <Next c={c} /> : null}
          <SetupList c={c} />
          <Files c={c} sessionId={sessionId} />
          {c.account && room ? <LiveTools a={c.account} room={room} /> : null}
        </div>
        <div className="chat-col"><Chat room={room} canReply={!!c.account} name={c.name} /></div>
      </div>
    </>
  );
}

/** The latest snapshot, cut to the video when the app knows where it is. */
function Shot({ id, sessionId, taken }: { id: string; sessionId: string; taken?: number }) {
  const b = desktop();
  const { data } = usePoll(async () => (await b?.lastSnapshot?.(sessionId)) ?? null, 15000, [sessionId, taken]); // at once when one more was taken
  const [size, setSize] = useState<[number, number] | null>(null);
  const now = useNow(1000);
  if (!data) return <div className="shot"><p>{b?.lastSnapshot ? <>ยังไม่มีภาพ จะขึ้นหลังถ่ายภาพแรก<br /><a href={`#/channel/${id}/setup/shots`}>ตั้งค่าการถ่ายภาพ</a></> : 'ภาพหน้าไลฟ์ดูได้ในแอปผังไลฟ์'}</p></div>;
  const [l, t, w, h] = data.area ?? [0, 0, 1, 1];
  const ago = Math.max(0, Math.round((now - data.at) / 1000));
  return (
    <div className="shot" style={size ? { aspectRatio: `${w * size[0]} / ${h * size[1]}` } : undefined}>
      <img src={`data:image/jpeg;base64,${data.jpeg}`} alt="ภาพล่าสุดของไลฟ์" onLoad={(e) => setSize([e.currentTarget.naturalWidth, e.currentTarget.naturalHeight])}
        style={{ width: `${100 / w}%`, height: `${100 / h}%`, left: `${(-l / w) * 100}%`, top: `${(-t / h) * 100}%` }} />
      <span className="when">ภาพเมื่อ {ago < 60 ? `${ago} วินาที` : `${Math.floor(ago / 60)} นาที`}ก่อน</span>
    </div>
  );
}

function People({ c }: { c: Channel }) {
  const s = useData().hosts!.s!;
  const photo = usePhotos(s);
  const l = c.host!;
  const cam = onCamera(l, s);
  return (
    <section className="card">
      <div className="who-big">
        {cam.people.map((p) => <div key={p.id} className="row" style={{ gap: 18 }}><Face src={photo(p.id)} size={cam.people.length > 1 ? 52 : 72} on /><div><b>{p.name}</b><span className="muted">อยู่หน้ากล้องรอบนี้ {minutes(p.ms)}</span></div></div>)}
        {cam.note ? <span className="muted">{cam.note}</span> : null}
      </div>
      <Lanes l={l} names={namesOf(s)} />
    </section>
  );
}

function Next({ c }: { c: Channel }) {
  const [busy, setBusy] = useState(false);
  const n = nextMessage(c);
  const edit = `#/channel/${c.id}/setup/messages`;
  if (!n) return <section className="card row between gap wrap"><span className="muted">ยังไม่มีข้อความที่ร้านจะส่งในไลฟ์</span><a className="btn" href={edit}>{Icon.plus} เพิ่มข้อความ</a></section>;
  const send = async () => {
    setBusy(true);
    try {
      const r = await api.promoNow(c.id);
      toast(r.sent ? 'ส่งข้อความแล้ว' : 'ยังมีข้อความรอส่งอยู่ รอสักครู่แล้วกดใหม่', r.sent ? 'ok' : 'info');
    } catch (e) { toast(errMsg(e), 'error'); }
    setBusy(false);
  };
  return (
    <section className="card">
      <div className="row between gap"><b style={{ fontSize: 16 }}>ข้อความถัดไป{n.in >= 0 ? ` ส่งใน ${formatCountdown(n.in)}` : ''}</b><span className="muted">ส่งแล้ว {c.hub!.repliesSent}{c.hub!.pending ? ` · รอส่ง ${c.hub!.pending}` : ''}</span></div>
      <p className="next-text">{n.text}</p>
      <div className="row gap wrap">
        <button className="btn primary" disabled={busy} onClick={send}>{Icon.send} ส่งตอนนี้</button>
        <a className="btn" href={edit}>{Icon.pencil} แก้ข้อความ</a>
      </div>
    </section>
  );
}

/** Files and windows of the live that is on. */
function Files({ c, sessionId }: { c: Channel; sessionId: string }) {
  const b = desktop();
  if (!b) return null;
  return (
    <section className="card two-lines">
      {b.saveComments ? <button className="btn" title="เป็นไฟล์ CSV เปิดใน Excel หรือ Google Sheets ได้" onClick={async () => {
        const r = await b.saveComments!(sessionId, c.handle);
        if (r.ok) toast(`บันทึกแชท ${r.count} ข้อความแล้ว`);
        else if (!r.cancelled) toast(r.error ?? 'บันทึกไม่ได้', 'error');
      }}>บันทึกแชทเป็นไฟล์</button> : null}
      {b.openCaptures && c.handle ? <button className="btn" onClick={() => openShots(c.handle)}>เปิดภาพที่ถ่ายไว้</button> : null}
      {c.hub && b.showReplyHub ? <button className="btn" title="หน้าต่าง TikTok ที่ผู้ช่วยใช้อยู่ ปกติซ่อนไว้" onClick={async () => { const r = await b.showReplyHub!(sessionId); if (!r.ok) toast(r.error ?? 'เปิดไม่ได้', 'error'); }}>ดูหน้าต่างของผู้ช่วย</button> : null}
    </section>
  );
}

/** Everything the assistant does in this channel, each with how it is set now. */
function parts(c: Channel, d: Data): { key: string; label: string; note: string }[] {
  const people = d.hosts?.s?.hosts.filter((h) => h.channels.includes(c.handle.toLowerCase())).length ?? 0;
  const timing = !!c.handle && !!d.hosts?.isOn(c.handle);
  return [
    ...(d.hosts ? [{ key: 'hosts', label: 'คนไลฟ์', note: `${people ? `${people} คน` : 'ยังไม่มีคน'} · ${timing ? 'จับเวลาอยู่' : 'ไม่จับเวลา'}` }] : []),
    { key: 'messages', label: 'ข้อความส่งตามเวลา', note: saySummary(c.say, 'timed') },
    { key: 'answers', label: 'ตอบตามคำ', note: saySummary(c.say, 'answers') },
    ...(d.shotSet ? [{ key: 'shots', label: 'ถ่ายภาพหน้าไลฟ์', note: c.handle ? shotSummary(d.shotSet(c.handle)) : 'ยังไม่ได้ใส่ชื่อ @' }] : []),
  ];
}

/** How the channel is set up, a line each; a click opens that part. */
function SetupList({ c }: { c: Channel }) {
  const d = useData();
  const at = `#/channel/${c.id}/setup`;
  return (
    <section className="card setup-list">
      <a href={at}><b>เข้าไลฟ์เองเมื่อช่องขึ้น</b><span>{c.joined ? 'เปิดอยู่' : 'ปิดอยู่'}</span>{Icon.back}</a>
      {parts(c, d).map((p) => <a key={p.key} href={`${at}/${p.key}`}><b>{p.label}</b><span>{p.note}</span>{Icon.back}</a>)}
    </section>
  );
}

async function openShots(handle: string) {
  const e = await desktop()!.openCaptures!(handle);
  if (e) toast(e, 'error');
}

/** A live from this app: the clip on now and the product to pin. */
function Clip({ c }: { c: Channel }) {
  const l = c.account!.live!;
  return (
    <section className="card">
      <div className="row between gap"><b className="truncate" style={{ fontSize: 16 }}>{l.clipName || 'กำลังเริ่ม'}</b><span className="muted" style={{ whiteSpace: 'nowrap' }}>คลิป {l.clipIndex + 1}/{l.clipCount} · รอบที่ {l.loops + 1}</span></div>
      <div className="progress lg"><div style={{ width: `${l.clipDuration ? Math.min(100, (l.clipOffset / l.clipDuration) * 100) : 0}%` }} /></div>
      <div className="row between gap small muted">
        <span>{l.pinned ? <b style={{ color: 'var(--primary-strong)' }}>ปักหมุดสินค้านี้ตอนนี้: {l.pinned}</b> : l.nextPin ? `ปักหมุดถัดไป ${l.nextPin} ใน ${formatCountdown(l.nextPinIn)}` : 'คลิปนี้ไม่มีผังปักหมุด'}</span>
        <span className="mono">{formatCountdown(l.clipOffset)} / {formatCountdown(l.clipDuration)}</span>
      </div>
    </section>
  );
}

const STATUS: Record<string, string> = { queued: 'รอส่ง', sent: 'ส่งแล้ว', failed: 'ส่งไม่สำเร็จ', answered: 'ตอบแล้ว', skipped: 'ข้าม', 'ai-queued': 'รอ AI' };
const SOURCE: Record<string, string> = { ai: 'AI', keyword: 'ตอบตามคำ', script: 'ตอบตามคำ', promo: 'ส่งตามเวลา' };

function Chat({ room, canReply, name }: { room: RoomState | null; canReply: boolean; name: string }) {
  const list = useRef<HTMLDivElement>(null);
  const bottom = useRef(true);
  const [text, setText] = useState('');
  const chat = room?.chat ?? [];
  const last = chat.at(-1)?.id;
  useEffect(() => {
    const el = list.current;
    if (el && bottom.current) el.scrollTop = el.scrollHeight;
  }, [last]);
  const send = async () => {
    if (!text.trim() || !room) return;
    try { await api.roomReply(room.sessionId, text); setText(''); } catch (e) { toast(errMsg(e), 'error'); }
  };
  return (
    <section className="card chat-card">
      <header><b>แชท</b><span className="muted">{room ? `ลูกค้า ${room.chatCount.toLocaleString('th-TH')} ข้อความ${room.viewers ? ` · ดูอยู่ ${room.viewers.toLocaleString('th-TH')}` : ''}` : ''}</span></header>
      <div className="chat-scroll" ref={list} onScroll={(e) => { const el = e.currentTarget; bottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; }}>
        {!chat.length ? <p className="muted" style={{ padding: '0 12px' }}>ยังไม่มีแชท ข้อความจะขึ้นที่นี่เมื่อผู้ช่วยเข้าห้องไลฟ์ได้</p> : null}
        {chat.map((m) => {
          const ours = m.kind === 'reply';
          const st = m.status && !(ours && m.status === 'sent') ? `${STATUS[m.status] ?? m.status}${m.note ? ` ${m.note}` : ''}` : '';
          return (
            <div key={m.id} className={`msg ${ours ? 'ours' : ''} ${m.status === 'failed' ? 'bad' : ''}`}>
              <span>{ours ? `${name} (เรา)` : m.user}{ours && m.source && SOURCE[m.source] ? ` · ${SOURCE[m.source]}` : ''}{st ? ` · ${st}` : ''}</span>{m.text}
            </div>
          );
        })}
      </div>
      {canReply ? (
        <form onSubmit={(e) => { e.preventDefault(); send(); }}>
          <input value={text} maxLength={150} onChange={(e) => setText(e.target.value)} placeholder="พิมพ์ตอบในไลฟ์" aria-label="พิมพ์ตอบในไลฟ์" />
          <button className="btn primary icon" disabled={!text.trim()} aria-label="ส่ง" style={{ color: 'var(--text)' }}>{Icon.send}</button>
        </form>
      ) : null}
    </section>
  );
}

// ---- not live ----

function NotLive({ c }: { c: Channel }) {
  const { hub } = useData();
  const now = useNow();
  const a = c.account;
  const todo = a ? missing(a) : [];
  return (
    <div className="now-grid idle-now">
      <section className="card">
        <h3>{a?.nextRestartAt ? `พักอยู่ เปิดรอบใหม่ใน ${formatCountdown(secondsUntil(a.nextRestartAt, now))}` : a && !todo.length ? 'พร้อมไลฟ์' : 'ช่องนี้ยังไม่ไลฟ์'}</h3>
        {a ? (todo.length ? (
          <>
            <p className="muted">ถ้าจะไลฟ์จากแอปนี้ ยังขาด</p>
            <div className="col" style={{ gap: 8, marginTop: 10 }}>{todo.map((t) => <a key={t.text} className="btn" href={`#/channel/${c.id}/setup/${t.section}`}>{t.text}</a>)}</div>
          </>
        ) : (
          <>
            <p>เล่นคลิป “{a.playlistName}” {a.clipCount} คลิป วนไปจนกว่าจะปิด{a.targetMode === 'test' ? ' ภาพลงไฟล์ทดสอบในเครื่อง ไม่ขึ้น TikTok' : ''}</p>
            <p className="muted"><a href={`#/channel/${c.id}/setup/clips`}>เปลี่ยนเพลย์ลิสต์</a></p>
          </>
        )) : <p className="muted">{!c.joined ? 'ผู้ช่วยไม่เข้าไลฟ์ช่องนี้ ถ้าอยากให้เข้า เปิดได้ในตั้งค่าช่อง' : hub.enabled ? 'ขึ้นไลฟ์จากมือถือหรือโปรแกรมอื่นได้เลย ผู้ช่วยจะเข้าไปเก็บแชทและถ่ายภาพเอง แชทกับภาพล่าสุดจะขึ้นที่หน้านี้' : 'ผู้ช่วยปิดอยู่ เปิดสวิตช์ “ผู้ช่วย” มุมขวาบนก่อน ผู้ช่วยจึงจะเข้าไลฟ์ได้'}</p>}
      </section>
      <SetupList c={c} />
    </div>
  );
}

// ---- lives before ----

function Past({ c }: { c: Channel }) {
  const { hosts } = useData();
  const sessions = usePoll(async () => (c.account ? api.sessions(c.id) : []), 5000, [c.id]);
  const latest = sessions.data?.[0];
  return (
    <div className="col gap">
      {c.handle && desktop()?.openCaptures ? <div><button className="btn" onClick={() => openShots(c.handle)}>เปิดภาพที่ถ่ายไว้</button></div> : null}
      {hosts && c.handle ? <><h2 style={{ margin: 0 }}>สรุปหลังจบไลฟ์</h2><Recaps handle={c.handle} /></> : null}
      {hosts && c.handle ? <><h2 style={{ margin: '8px 0 0' }}>วันนี้</h2>{hosts.s ? <Today handle={c.handle} /> : null}<h2 style={{ margin: '8px 0 0' }}>เวลาแยกแต่ละไลฟ์</h2><HostLives handle={c.handle} /></> : null}
      {c.account ? (
        <>
          <h2 style={{ margin: '8px 0 0' }}>ไลฟ์จากแอปนี้</h2>
          {latest ? <SessionTable rows={sessions.data!} /> : <section className="card muted">ยังไม่เคยไลฟ์จากแอปนี้</section>}
          {latest ? <section className="card"><div className="row between"><h3>ขั้นตอนของไลฟ์ล่าสุด</h3><a href={`#/history/${latest.id}`}>ดูทั้งหมด</a></div><StageLog sessionId={latest.id} live={!!c.account.live} /></section> : null}
        </>
      ) : null}
    </div>
  );
}

// ---- setup ----

interface Section { key: string; label: string; note?: string; group?: string }

/** A menu of sections beside the one that is open. */
export function Sections({ items, value, href, children }: { items: Section[]; value: string; href: (k: string) => string; children: ReactNode }) {
  return (
    <div className="side-grid">
      <nav className="side-menu" aria-label="หัวข้อ">{items.map((i) => (
        <Fragment key={i.key}>
          {i.group ? <span className="side-group">{i.group}</span> : null}
          <a href={href(i.key)} className={i.key === value ? 'on' : ''} aria-current={i.key === value ? 'page' : undefined}>{i.label}{i.note ? <small>{i.note}</small> : null}</a>
        </Fragment>
      ))}</nav>
      <div style={{ minWidth: 0 }}>{children}</div>
    </div>
  );
}

/** Everything about one channel in one place: who goes live, what is said, and its name. */
function Setup({ c, section }: { c: Channel; section: string }) {
  const d = useData();
  const a = c.account;
  const own = a ? SECTIONS.find((s) => s.key === section) : undefined;
  const items: Section[] = [
    { key: '', label: 'ชื่อและรูป', note: c.handle ? '@' + c.handle : 'ยังไม่ได้ใส่ชื่อ @' },
    ...parts(c, d),
    ...(a ? SECTIONS.map((s, i) => ({ key: s.key, label: s.label, group: i ? undefined : 'ไลฟ์จากแอปนี้' })) : []),
  ];
  const at = items.some((i) => i.key === section) ? section : '';
  const join = (on: boolean) => d.save({ channels: on ? [...d.hub.channels, c.id] : d.hub.channels.filter((x) => x !== c.id) }, on ? `ผู้ช่วยจะเข้าไลฟ์ ${c.name} เมื่อช่องขึ้น` : `ผู้ช่วยจะไม่เข้าไลฟ์ ${c.name}`);
  const link = (k: string) => `#/channel/${c.id}/setup${k ? '/' + k : ''}`;
  const next = own ? undefined : items.filter((i) => !SECTIONS.some((s) => s.key === i.key))[items.findIndex((i) => i.key === at) + 1];
  return (
    <>
      <section className="card" style={{ marginBottom: 24 }}>
        <label className="switch-line"><span><b>เข้าไลฟ์เองเมื่อช่องขึ้น</b><span className="muted small block">ต้องเปิดไว้ ผู้ช่วยจึงจะเก็บแชท ถ่ายภาพ จับเวลาคนไลฟ์ และส่งข้อความในช่องนี้ได้</span></span><Switch on={c.joined} label="เข้าไลฟ์เองเมื่อช่องขึ้น" disabled={d.busy} onChange={join} /></label>
      </section>
      <Sections items={items} value={at} href={link}>
        {own ? own.body(a!, d.reload) : at === 'hosts' ? <PeopleSetup c={c} /> : at === 'messages' ? <Timed c={c} /> : at === 'answers' ? <Answers c={c} /> : at === 'shots' ? <ShotsSetup c={c} /> : <ChannelBasics key={c.id + c.handle} c={c} />}
        {next ? <div className="row end" style={{ marginTop: 28 }}><a className="btn" href={link(next.key)}>ต่อไป: {next.label}</a></div> : null}
      </Sections>
    </>
  );
}
