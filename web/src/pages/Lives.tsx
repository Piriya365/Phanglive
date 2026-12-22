import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type Ref } from 'react';
import { changed, desktop, type HostsRequest, type LiveRecap, type RecapsState, type SalesChannel, type SalesLive, type SalesMoment, type SalesRequest } from '../api';
import { errMsg, useData, type Channel } from '../data';
import { baht, bahtShort, bestStretch, chart, joinLives, onDuring, percents, products, roomOf, shortName, soldWith, split, ticks, watched as sawSales, whoWas, worth, type Part, type PastLive, type Person, type Reason, type Slot } from '../live';
import { Confirm, Empty, Face, Icon, More, Notice, Pills, toast, usePoll } from '../ui';
import { openShots } from './Captures';
import { clock, minutes, namesOf, usePhotos } from './Hosts';

// A page for each live: what it sold and what the host did before each sale, when and with whom,
// the products, the words before each sale, and what was asked. The channel's lives are beside it.

const num = (n: number) => n.toLocaleString('th-TH');
const rate = (n: number) => n.toLocaleString('th-TH', { maximumFractionDigits: 1 });
const day = (t: number) => new Date(t).toLocaleDateString('th-TH', { weekday: 'short', day: 'numeric', month: 'short' });
const dayLong = (t: number) => new Date(t).toLocaleDateString('th-TH', { weekday: 'long', day: 'numeric', month: 'long' });
const and = (names: string[]) => (names.length < 3 ? names.join(' และ ') : `${names.slice(0, -1).join(' ')} และ ${names[names.length - 1]}`);

/** Today only the time; any other day with its date. */
const when = (t: number) => (day(t) === day(Date.now()) ? clock(t) : `${day(t)} ${clock(t)}`);

const REASON: Record<Part, string> = { said: 'พูดถึงสินค้านั้น', pinned: 'ปักหมุดไว้', own: 'ไม่ได้พูด ไม่ได้ปัก', unknown: 'ไม่รู้', after: 'ซื้อหลังไลฟ์จบ' };

const TOPIC: Record<string, string> = {
  basket: 'อยู่ตะกร้าไหน',
  price: 'ราคาและส่วนลด',
  stock: 'ของหมดหรือยัง เติมเมื่อไหร่',
  choose: 'เลือกตัวไหนดี',
  color: 'สี',
  size: 'ไซซ์',
  delivery: 'ส่งของกี่วัน',
  warranty: 'ประกันและของแท้',
  payment: 'ผ่อนและจ่ายเงิน',
  trouble: 'กดซื้อแล้วติดปัญหา',
};

const askHosts = (r: HostsRequest) => desktop()!.hosts!(r);
const askSales = (r: SalesRequest) => desktop()!.sales!(r);
/** For a button: says what went wrong, if anything did. */
const tell = (p: Promise<unknown>) => { p.catch((e) => toast(errMsg(e), 'error')); };

// ---- the channel's lives ----

/** `own`: what is shown of lives started in this app, as one more entry. */
export function Lives({ c, room, own }: { c: Channel; room: string; own?: ReactNode }) {
  const { hosts } = useData();
  const b = desktop();
  const { handle } = c;
  const h = handle.toLowerCase();
  const [all, setAll] = useState(false);
  /** The live whose sales are sent whole; undefined: the newest. */
  const [whole, setWhole] = useState(room || undefined);
  const recaps = usePoll(async () => (b?.hosts && handle ? ((await askHosts({ op: 'recaps', handle, all })) as RecapsState) : { lives: [], more: false }), 5000, [handle, all]);
  const sales = usePoll(async () => (b?.sales && handle ? ((await askSales({ op: 'channel', handle, open: whole, all })) as SalesChannel) : null), 10000, [handle, whole, all]);

  const got = recaps.data;
  const timed = (hosts?.s?.lives ?? []).filter((l) => l.handle.toLowerCase() === h);
  // Older lives, of which only a part is here yet, wait for the button.
  const cut = all ? 0 : Math.max(
    got?.more ? Math.min(...got.lives.map((l) => l.from)) : 0,
    hosts?.s?.more.includes(h) && !hosts.all && timed.length ? Math.min(...timed.map((l) => l.summary.start)) : 0,
    sales.data?.more ? Math.min(...sales.data.lives.map((l) => l.from)) : 0,
  );
  const lives = joinLives(got?.lives ?? [], timed, sales.data?.lives ?? []).filter((l) => l.to > cut);
  const showAll = () => { setAll(true); hosts?.showAll(); };

  const named = room ? lives.find((l) => [l.room, l.recap && roomOf(l.recap.live), l.hosts && roomOf(l.hosts.live)].includes(room)) : undefined;
  const app = !!own && (room === 'app' || !lives.length);
  const live = app ? undefined : named ?? lives[0];
  // A link to a live from longer ago.
  const older = !!got && !!room && room !== 'app' && !named && cut > 0;
  useEffect(() => { if (older) showAll(); }, [older]); // eslint-disable-line react-hooks/exhaustive-deps
  const want = live?.gmv != null && sales.data && sales.data.open?.room !== live.room ? live.room : '';
  useEffect(() => { if (want) setWhole(want); }, [want]);

  const setup = `#/channel/${c.id}/setup`;
  if (!handle && !own) return <Notice action={<a className="btn" href={setup}>ใส่ชื่อ @</a>}>ใส่ชื่อ @ ของช่องก่อน ผู้ช่วยจึงจะเก็บสรุปของไลฟ์ได้</Notice>;
  if (!got || (b?.sales && handle && !sales.data && !sales.error)) return <section className="card muted">{recaps.error ?? 'กำลังโหลด…'}</section>;
  if (!lives.length && !own) {
    return <Empty icon={Icon.chart} title="ยังไม่มีสรุปของช่องนี้"
      text={c.joined ? 'สรุปจะขึ้นที่นี่เองเมื่อช่องนี้ไลฟ์ครั้งถัดไป' : 'ผู้ช่วยยังไม่เข้าไลฟ์ช่องนี้ เปิด “เข้าไลฟ์เองเมื่อช่องขึ้น” ก่อน สรุปจึงจะขึ้นที่นี่'}
      action={c.joined ? undefined : <a className="btn" href={setup}>ไปที่ตั้งค่าช่อง</a>} />;
  }
  const link = (r: string) => `#/channel/${c.id}/past/${encodeURIComponent(r)}`;
  return (
    <>
      {sales.data ? <Alerts s={sales.data} setup={`${setup}/sales`} /> : null}
      <div className="side-grid">
        <nav className="side-menu lv-list" aria-label="ไลฟ์ของช่องนี้">
          {lives.map((l) => (
            <a key={l.room} href={link(l.room)} className={l === live ? 'on' : ''} aria-current={l === live ? 'page' : undefined}>
              <span className="row between"><span>{day(l.from)}</span>{l.gmv ? <span>{bahtShort(l.gmv)}</span> : null}</span>
              <small>{l.on ? `กำลังไลฟ์ ตั้งแต่ ${clock(l.from)}` : `${clock(l.from)}–${clock(l.to)}`}</small>
            </a>
          ))}
          {cut ? <button className="btn small" onClick={showAll}>ดูไลฟ์ก่อนหน้า</button> : null}
          {own ? <><span className="side-group">ไลฟ์จากแอปนี้</span><a href={link('app')} className={app ? 'on' : ''} aria-current={app ? 'page' : undefined}>ประวัติการเปิดไลฟ์</a></> : null}
        </nav>
        <div style={{ minWidth: 0 }}>
          {live ? <OneLive key={live.room} c={c} live={live} sales={sales.data?.open?.room === live.room ? sales.data.open : null}
            offer={!!sales.data && !sales.data.on && live.gmv == null} setup={`${setup}/sales`}
            reload={async () => { await Promise.all([recaps.reload(), sales.reload(), hosts?.reload()]); }} /> : own}
        </div>
      </div>
    </>
  );
}

/** Only what keeps the numbers from coming in, each with what to do about it. On the setup page
 *  itself (no `setup`) the login has a line of its own. */
export function Alerts({ s, setup }: { s: SalesChannel; setup?: string }) {
  if (!s.on) return null;
  return (
    <>
      {s.login && setup ? <Notice action={<button className="btn" onClick={() => tell(askSales({ op: 'showLogin' }))}>เปิดหน้าล็อกอิน</button>}>เครื่องนี้ยังไม่ได้ล็อกอิน Partner Center หรือล็อกอินหลุด ยอดขายจะยังไม่เข้าจนกว่าจะล็อกอินบัญชี MCN</Notice> : null}
      {s.speech && s.speechAccess === 'denied' ? (
        <Notice action={<button className="btn" onClick={() => tell(askSales({ op: 'openSpeechSettings' }))}>เปิดการตั้งค่าของ Mac</button>}>
          เครื่องนี้ตั้งไว้ว่าไม่อนุญาตให้ถอดเสียง แอปจึงไม่รู้ว่าพูดอะไรก่อนขาย และไม่เก็บเสียงของไลฟ์ใหม่ เปิดสวิตช์ของผังไลฟ์ในหน้า “การรู้จำเสียงพูด” เสียงที่เก็บไว้ก่อนหน้านี้จะรอ 7 วัน
        </Notice>
      ) : s.speech && s.speechProblem ? (
        <Notice action={setup ? <a className="btn" href={setup}>ตั้งค่ายอดขาย</a> : undefined}>ตอนนี้ยังถอดเสียงไม่ได้: {s.speechProblem} แอปเก็บเสียงไว้แล้วจะลองใหม่เอง</Notice>
      ) : null}
    </>
  );
}

// ---- one live ----

/** Which of the sales are listed. */
interface Which { reason?: Reason; product?: string; during?: [number, number] }
type Gone = 'recap' | 'hosts' | 'sales';

const GONE: Record<Gone, { title: string; text: string }> = {
  recap: { title: 'ลบสรุปและคอมเมนต์ของไลฟ์นี้', text: 'ลบสรุปและข้อความคอมเมนต์ที่ใช้ทำสรุปออกจากเครื่องนี้ กู้คืนไม่ได้ เวลาของคนไลฟ์ ยอดขาย และคอมเมนต์บน Supabase ไม่ถูกลบ' },
  hosts: { title: 'ลบเวลาคนไลฟ์ของไลฟ์นี้', text: 'ลบเวลาที่จับไว้ ทั้งในเครื่องนี้และบน Supabase กู้คืนไม่ได้ ภาพหน้าไลฟ์และยอดขายไม่ถูกลบ' },
  sales: { title: 'ลบยอดขายและคำพูดของไลฟ์นี้', text: 'ยอดขาย สินค้าที่ปักหมุด ข้อความที่ถอดจากเสียง และเสียงที่ยังไม่ได้ถอดของไลฟ์นี้ในเครื่องนี้จะหายไป กู้คืนไม่ได้ ข้อมูลใน Partner Center และที่ส่งขึ้น Supabase แล้วไม่ถูกลบ' },
};

function OneLive({ c, live, sales, offer, setup, reload }: { c: Channel; live: PastLive; sales: SalesLive | null; offer: boolean; setup: string; reload: () => Promise<void> }) {
  const s = useData().hosts?.s ?? null;
  const photo = usePhotos(s);
  const names = s ? namesOf(s) : new Map<string, string>();
  const nameOf = (id: string) => names.get(id) ?? 'คนที่ลบออกแล้ว';
  const [which, setWhich] = useState<Which>({});
  const [gone, setGone] = useState<Gone | null>(null);
  const list = useRef<HTMLElement>(null);
  const show = (w: Which) => {
    setWhich(w);
    list.current?.scrollIntoView({ block: 'start', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  };
  const b = desktop();
  const { recap } = live;
  const people = whoWas(live);
  const run = async (p: Promise<unknown>, ok?: string) => {
    try { await p; changed(); if (ok) toast(ok); } catch (e) { toast(errMsg(e), 'error'); }
    await reload();
  };
  const remove = (g: Gone) => run(g === 'recap' ? askHosts({ op: 'removeRecap', live: recap!.live })
    : g === 'hosts' ? askHosts({ op: 'removeLive', live: live.hosts!.live })
    : askSales({ op: 'forget', handle: c.handle, room: live.room }), 'ลบแล้ว');
  return (
    <div className="lv">
      <header className="lv-head">
        <div><h2>{dayLong(live.from)}</h2><span className="muted">{live.on ? `เริ่ม ${clock(live.from)} ไลฟ์มาแล้ว ${minutes(live.to - live.from)}` : `${clock(live.from)}–${clock(live.to)} (${minutes(live.to - live.from)})`}</span></div>
        <div className="row gap">
          {live.gmv != null ? <button className="btn" onClick={() => tell(askSales({ op: 'showDashboard', room: live.room }))}>ดูใน Partner Center</button> : null}
          <More label="ตัวเลือกของไลฟ์นี้">
            {b?.openCaptures ? <button onClick={() => openShots(c.handle)}>{Icon.film} เปิดภาพที่ถ่ายไว้</button> : null}
            {live.hosts?.pictures ? <button disabled={s?.recheck.running} onClick={() => run(askHosts({ op: 'recheck', live: live.hosts!.live }))}>{Icon.refresh} ตรวจใหม่ว่าใครอยู่หน้ากล้อง</button> : null}
            {live.gmv != null && !live.on ? <button className="danger-text" onClick={() => setGone('sales')}>{Icon.trash} ลบยอดขายและคำพูด</button> : null}
            {live.hosts ? <button className="danger-text" onClick={() => setGone('hosts')}>{Icon.trash} ลบเวลาคนไลฟ์</button> : null}
            {recap && !recap.on ? <button className="danger-text" onClick={() => setGone('recap')}>{Icon.trash} ลบสรุปและคอมเมนต์</button> : null}
          </More>
        </div>
      </header>
      {recap?.on ? <Questions l={recap} /> : null}
      {sales ? <Total l={sales} on={live.on} which={which} onPick={(reason) => show({ reason })} /> : live.gmv != null ? <section className="card muted">กำลังโหลดยอดขาย…</section> : null}
      <Plan live={live} sales={sales} people={people} nameOf={nameOf} during={which.during} onPick={(during) => show({ during })} />
      {sales && (sales.moments.length || sales.later?.products.length) ? <Products l={sales} onPick={(product) => show({ product })} /> : null}
      {sales?.moments.length ? <Sales box={list} l={sales} handle={c.handle} which={which} setWhich={setWhich} setup={setup} /> : null}
      <People live={live} sales={sales} people={people} nameOf={nameOf} photo={photo} onRecheck={() => run(askHosts({ op: 'recheck', live: live.hosts!.live }))} />
      {recap ? <Asked l={recap} handle={c.handle} /> : null}
      {offer ? <p className="muted">อยากเห็นด้วยว่าขายอะไรได้ตอนไหน เปิดเก็บยอดขายจาก Partner Center ได้ใน<a href={setup}>ตั้งค่าช่อง</a></p> : null}
      <Sources live={live} sales={sales} />
      {gone ? <Confirm {...GONE[gone]} confirmLabel="ลบ" danger onClose={() => setGone(null)} onConfirm={() => remove(gone)} /> : null}
    </div>
  );
}

/** All of the GMV, cut by what the host did in the minutes before each sale. */
function Total({ l, on, which, onPick }: { l: SalesLive; on: boolean; which: Which; onPick: (r: Reason) => void }) {
  const { total, parts, before, missed } = split(l);
  const share = percents(parts.map((p) => p.gmv));
  const silent = l.moments.reduce((n, m) => n + (m.verdict === 'unknown' ? m.gmv : 0), 0);
  const more: Record<Part, string[]> = {
    said: [],
    pinned: [l.moments.some((m) => m.verdict === 'pinned' && m.heard) ? 'ไม่ได้ยินว่าพูดถึง' : 'ไม่มีเสียงให้เทียบ'],
    own: ['ลูกค้าเลือกซื้อเอง'],
    unknown: [before >= 1 ? `ขายก่อนแอปเริ่มดู ${baht(before)}` : '', missed >= 1 ? `ไม่เห็นว่าขายอะไร ${baht(missed)}` : '', silent >= 1 ? `ไม่มีเสียงให้เทียบ ${baht(silent)}` : ''].filter(Boolean),
    after: ['กดสินค้าในไลฟ์แล้วซื้อทีหลัง'],
  };
  const often = (p: { key: Part; times: number }) => (p.key === 'after' ? (l.later?.n ? ` ${num(l.later.n)} ชิ้น` : '') : p.times && p.key !== 'unknown' ? ` ขายได้ ${num(p.times)} ครั้ง` : '');
  return (
    <section className="card lv-total">
      <div>
        <span className="muted">{on ? 'ยอดขาย (GMV) ถึงตอนนี้' : 'ยอดขาย (GMV) ทั้งไลฟ์'}</span>
        <b className="n">{baht(total)}</b>
        {on ? null : <ReadAt l={l} />}
      </div>
      {total > 0 ? (
        <>
          <h3>3 นาทีก่อนขายได้ คนไลฟ์ทำอะไร</h3>
          <div className="why" aria-hidden>
            {parts.map((p, i) => (p.gmv > 0 ? <i key={p.key} className={`r-${p.key}`} style={{ flexGrow: p.gmv }}>{share[i] >= 7 ? `${share[i]}%` : ''}</i> : null))}
          </div>
          <div className="why-list">
            {parts.map((p, i) => {
              if (!p.gmv && !p.times) return null;
              const body = (
                <>
                  <span><i className={`key r-${p.key}`} />{REASON[p.key]}</span>
                  <b>{baht(p.gmv)}</b>
                  <small>{share[i]}% ของยอด{often(p)}</small>
                  {more[p.key].map((t) => <small key={t}>{t}</small>)}
                </>
              );
              const { key } = p;
              return p.times && key !== 'after'
                ? <button key={key} type="button" className={which.reason === key ? 'on' : ''} title="ดูว่าขายได้ตอนไหนบ้าง" onClick={() => onPick(key)}>{body}</button>
                : <div key={key}>{body}</div>;
            })}
          </div>
        </>
      ) : <p className="muted">ยังไม่มียอดขาย{l.watchedFrom ? ` ตั้งแต่แอปเริ่มดู ${clock(l.watchedFrom)}` : ''}</p>}
      {l.speechOff ? <p className="muted">ไลฟ์นี้ไม่มีคำพูดให้เทียบ: {l.speechOff}</p>
        : l.waitingMinutes >= 1 ? <p className="muted">ยังถอดเสียงไม่ครบ เหลืออีก {num(Math.round(l.waitingMinutes))} นาที ตัวเลขด้านบนจะเปลี่ยนเองเมื่อถอดเสร็จ</p> : null}
    </section>
  );
}

/** When the total was read after the live, and when it is next: people buy from a live later, too. */
function ReadAt({ l: { later, againAt } }: { l: SalesLive }) {
  const next = againAt == null ? '' : againAt <= Date.now() ? 'ในอีกไม่กี่นาที' : when(againAt);
  if (!later && !next) return null;
  return <small className="muted">{later ? `ยอดเมื่อ ${when(later.at)}` : 'ยังไม่รวมที่ซื้อหลังไลฟ์จบ'}{next ? ` จะเช็กอีกครั้ง ${next}` : ''}</small>;
}

// ---- when, and with whom ----

type NameOf = (id: string) => string;
interface Row { key: string; label: string; tall?: boolean; of: (s: Slot) => number | null; text: (n: number) => string; most: string; also: string }

/** Sales, viewers, comments and who was on camera, one under the other on one clock. */
function Plan({ live, sales, people, nameOf, during, onPick }: { live: PastLive; sales: SalesLive | null; people: Person[]; nameOf: NameOf; during?: [number, number]; onPick: (s: [number, number]) => void }) {
  const [at, setAt] = useState<number | null>(null);
  const { recap } = live;
  const c = chart(live.from, live.to, recap, sales);
  const n = c.slots.length;
  const best = sales ? bestStretch(c) : null;
  const known = (of: (s: Slot) => number | null) => c.slots.some((s) => of(s) != null);
  const top = (of: (s: Slot) => number | null) => Math.max(1, ...c.slots.map((s) => of(s) ?? 0));
  const each = c.step / 60_000;
  const rows: Row[] = [];
  if (known((s) => s.sold)) rows.push({ key: 'sold', label: 'ยอดขาย', tall: true, of: (s) => s.sold, text: baht, most: `สูงสุด ${bahtShort(top((s) => s.sold))}`, also: `ใน ${each} นาที` });
  if (known((s) => s.viewers)) rows.push({ key: 'viewers', label: 'คนดู', of: (s) => s.viewers, text: (v) => `เฉลี่ย ${num(v)} คน`, most: `สูงสุด ${num(recap?.watched?.most ?? top((s) => s.viewers))} คน`, also: recap?.watched ? `เฉลี่ย ${num(recap.watched.average)} คน` : '' });
  if (recap?.comments) rows.push({ key: 'comments', label: 'คอมเมนต์', of: (s) => s.comments, text: (v) => `${num(v)} ข้อความ`, most: `${num(recap.comments)} ข้อความ`, also: recap.writers ? `จาก ${num(recap.writers)} คน` : '' });
  const stranger = live.hosts?.summary;
  const lanes = [
    ...people.map((p) => ({ key: p.id, name: nameOf(p.id), ms: p.ms, spans: p.spans, faint: false })),
    ...(stranger && stranger.unknownMs > 0 ? [{ key: '?', name: 'ไม่รู้จัก', ms: stranger.unknownMs, spans: stranger.unknownSpans, faint: true }] : []),
  ];
  if (!rows.length && !lanes.length) return null;
  const x = (t: number) => Math.min(100, Math.max(0, ((t - c.from) / (c.to - c.from)) * 100));
  const inside = (s: Slot, r?: { from: number; to: number } | null) => !!r && s.t >= r.from && s.t < r.to;
  const sold = (s: Slot) => (sales?.moments ?? []).filter((m) => m.at >= s.t && m.at < s.t + c.step).length;
  const whoAt = (a: number, z: number) => and(onDuring(people, a, z).slice(0, 3).map(nameOf));
  const title = (s: Slot) => `${clock(Math.max(s.t, live.from))}–${clock(Math.min(s.t + c.step, live.to))}`;
  const marks = ticks(c);
  const move = (e: KeyboardEvent<HTMLDivElement>) => {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    const here = [...e.currentTarget.children].indexOf(e.target as Element);
    if (!by || here < 0) return;
    e.preventDefault();
    (e.currentTarget.children[Math.min(n - 1, Math.max(0, here + by))] as HTMLElement).focus();
  };
  const who = best ? whoAt(best.from, best.to) : '';
  // Where the app did not watch the sales: before it began, or while it was closed.
  const blank: { i: number; n: number }[] = [];
  c.slots.forEach((s, i) => {
    const last = blank.at(-1);
    if (s.sold != null) return;
    if (last && last.i + last.n === i) last.n++;
    else blank.push({ i, n: 1 });
  });
  return (
    <section className="card lv-plan">
      <div>
        <h3>{best ? `ขายดีสุดช่วง ${clock(Math.max(best.from, live.from))}–${clock(Math.min(best.to, live.to))} ได้ ${baht(best.gmv)}` : recap?.watched ? `คนดูเยอะสุด ${num(recap.watched.most)} คน ตอน ${clock(recap.watched.mostAt)}` : 'ตลอดทั้งไลฟ์'}</h3>
        {who ? <span className="muted">ตอนนั้น {who} อยู่หน้ากล้อง</span> : null}
      </div>
      <div className="plan" onMouseLeave={() => setAt(null)}>
        <div className="plan-over" aria-hidden>{marks.map((t) => <i key={t} style={{ left: `${x(t)}%` }} />)}</div>
        {rows.map((r) => {
          const max = top(r.of);
          return (
            <div key={r.key} className="plan-row">
              <span>{r.label}</span>
              <div className={`plan-bars ${r.tall ? 'tall' : ''}`} aria-hidden>
                {r.key === 'sold' ? blank.filter((b) => b.n >= 3).map((b) => (
                  <small key={b.i} style={{ left: `${(b.i / n) * 100}%`, width: `${(b.n / n) * 100}%` }}>{b.i ? 'แอปไม่ได้ดู' : 'แอปยังไม่เริ่มดู'}</small>
                )) : null}
                {c.slots.map((s) => {
                  const v = r.of(s);
                  return <span key={s.t} className={v == null ? 'none' : ''}>{v ? <i className={r.key === 'sold' && inside(s, best) ? 'top' : ''} style={{ height: `max(3px, ${(Math.max(0, v) / max) * 100}%)` }} /> : null}</span>;
                })}
              </div>
              <span className="end"><b>{r.most}</b><small>{r.also}</small></span>
            </div>
          );
        })}
        {lanes.map((l) => (
          <div key={l.key} className={`plan-row lane-row ${l.faint ? 'muted' : ''}`}>
            <span className="truncate">{l.name}</span>
            <span className={`track ${l.faint ? 'faint' : ''}`}>{l.spans.map(([a, z]) => <i key={a} style={{ left: `${x(a)}%`, width: `${x(z) - x(a)}%` }} />)}</span>
            <span className="end"><b>{minutes(l.ms)}</b></span>
          </div>
        ))}
        <div className="plan-row"><span /><span className="plan-times">{marks.map((t) => <small key={t} style={{ left: `${x(t)}%` }}>{clock(t)}</small>)}</span><span /></div>
        <div className="plan-over hits" role="group" aria-label="แต่ละช่วงของไลฟ์ ใช้ลูกศรซ้ายขวาเลื่อน" onKeyDown={move}>
          {c.slots.map((s, i) => {
            const k = sold(s);
            const on = whoAt(s.t, s.t + c.step);
            return (
              <button key={s.t} type="button" tabIndex={i === (at ?? 0) ? 0 : -1} aria-disabled={!k} className={during?.[0] === s.t ? 'on' : ''}
                aria-label={[title(s), ...rows.map((r) => { const v = r.of(s); return `${r.label} ${v == null ? 'ไม่มีข้อมูล' : r.text(v)}`; }), on ? `หน้ากล้อง ${on}` : ''].filter(Boolean).join(' ')}
                onMouseEnter={() => setAt(i)} onFocus={() => setAt(i)} onBlur={() => setAt(null)} onClick={() => { if (k) onPick([s.t, s.t + c.step]); }} />
            );
          })}
          {at != null && c.slots[at] ? (
            <div className="plan-tip" aria-hidden style={at < n / 2 ? { left: `calc(${((at + 1) / n) * 100}% + 8px)` } : { right: `calc(${((n - at) / n) * 100}% + 8px)` }}>
              <b>{title(c.slots[at])}</b>
              {rows.map((r) => { const v = r.of(c.slots[at]); return <span key={r.key}><span>{r.label}</span><span>{v == null ? 'ไม่มีข้อมูล' : r.text(v)}</span></span>; })}
              {whoAt(c.slots[at].t, c.slots[at].t + c.step) ? <span><span>หน้ากล้อง</span><span>{whoAt(c.slots[at].t, c.slots[at].t + c.step)}</span></span> : null}
              {sold(c.slots[at]) ? <small>กดเพื่อดู {num(sold(c.slots[at]))} ครั้งที่ขายได้</small> : null}
            </div>
          ) : null}
        </div>
      </div>
      {rows.length ? <small className="muted">ชี้ที่กราฟเพื่อดูตัวเลขของแต่ละช่วง{sales?.moments.length ? ' กดเพื่อดูว่าช่วงนั้นขายอะไรได้' : ''}</small> : null}
      {recap ? <Facts l={recap} at={(t) => onDuring(people, t - 30_000, t + 30_000)} nameOf={nameOf} /> : null}
    </section>
  );
}

/** When most watched, left and wrote. */
function Facts({ l, at, nameOf }: { l: LiveRecap; at: (t: number) => string[]; nameOf: NameOf }) {
  const by = (ids: string[]) => (ids.length ? `ตอน ${and(ids.slice(0, 3).map(nameOf))} อยู่หน้ากล้อง` : '');
  const list = [
    l.watched ? ['คนดูเยอะสุด', clock(l.watched.mostAt), by(at(l.watched.mostAt))] : null,
    l.drop ? ['คนออกเยอะสุด', `${clock(l.drop[0])}–${clock(l.drop[1])}`, by(l.dropPeople)] : null,
    l.peak ? ['คอมเมนต์เยอะสุด', `${clock(l.peak[0])}–${clock(l.peak[1])}`, by(l.peakPeople)] : null,
  ].filter((x): x is string[] => !!x);
  if (!list.length) return null;
  return <div className="lv-facts">{list.map(([what, when, more]) => <div key={what}><span className="muted">{what}</span><b>{when}</b><small className="muted">{more}</small></div>)}</div>;
}

// ---- what sold ----

const SHORT = 5;

function Products({ l, onPick }: { l: SalesLive; onPick: (id: string) => void }) {
  const [all, setAll] = useState(false);
  const [idle, setIdle] = useState(false);
  const { sold, unsold } = products(l);
  const top = Math.max(1, sold[0]?.gmv ?? 1);
  const pinned = (p?: { times: number; minutes: number }) => (p ? `${num(p.times)} ครั้ง รวม ${minutes(p.minutes * 60_000)}` : 'ไม่ได้ปัก');
  return (
    <section className="card lv-products">
      <h3>สินค้าที่ขายได้ {num(sold.length)} อย่าง <span className="muted">รวม {num(sold.reduce((n, p) => n + p.n, 0))} ชิ้น</span></h3>
      <table>
        <thead><tr><th>สินค้า</th><th className="n">ขายได้</th><th className="n" colSpan={2}>ยอด</th><th className="n">ปักหมุด</th></tr></thead>
        <tbody>
          {(all ? sold : sold.slice(0, SHORT)).map((p) => (
            <tr key={p.id}>
              <td>{p.seen ? <button type="button" className="as-link" title={`${p.name} กดเพื่อดูว่าขายได้ตอนไหน`} onClick={() => onPick(p.id)}>{shortName(p.name)}</button> : <span title={p.name}>{shortName(p.name)}</span>}</td>
              <td className="n">{num(p.n)} ชิ้น{p.after ? <small className="muted block">หลังไลฟ์จบ {num(p.after)}</small> : null}</td>
              <td className="share"><span className="track"><i style={{ left: 0, width: `${(p.gmv / top) * 100}%` }} /></span></td>
              <td className="n"><b>{baht(p.gmv)}</b></td>
              <td className="n muted">{pinned(p.pin)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="row gap wrap">
        {sold.length > SHORT ? <button className="btn small" onClick={() => setAll(!all)}>{all ? 'ย่อ' : `ดูทั้ง ${num(sold.length)} อย่าง`}</button> : null}
        {unsold.length ? <button className="btn small" aria-expanded={idle} onClick={() => setIdle(!idle)}>{idle ? 'ซ่อนที่ปักแล้วขายไม่ได้' : `ปักหมุดแล้วขายไม่ได้ ${num(unsold.length)} อย่าง`}</button> : null}
      </div>
      {idle ? <ul className="lv-unsold">{unsold.map((p) => <li key={p.id}><span title={p.name}>{shortName(p.name)}</span><span className="muted">{pinned(p)}</span></li>)}</ul> : null}
    </section>
  );
}

/** Every time something sold, the dearest first, with the words that named it. */
function Sales({ box, l, handle, which, setWhich, setup }: { box: Ref<HTMLElement>; l: SalesLive; handle: string; which: Which; setWhich: (w: Which) => void; setup: string }) {
  const [all, setAll] = useState(false);
  const [clockwise, setClockwise] = useState(false);
  const { reason, product, during } = which;
  const rows = l.moments
    .filter((m) => (!reason || m.verdict === reason) && (!product || m.items.some((it) => it.id === product)) && (!during || (m.at >= during[0] && m.at < during[1])))
    .sort((a, b2) => (clockwise ? a.at - b2.at : worth(b2, product) - worth(a, product)));
  const have = (['said', 'pinned', 'own', 'unknown'] as Reason[]).filter((r) => l.moments.some((m) => m.verdict === r));
  const name = product ? l.moments.flatMap((m) => m.items).find((it) => it.id === product)?.name : undefined;
  const spoken = l.moments.some((m) => m.spoken);
  return (
    <section className="card lv-sales" ref={box}>
      <div className="row between wrap gap">
        <div>
          <h3>ขายได้ตอนไหน พูดว่าอะไร</h3>
          <span className="muted">{num(rows.length)} ครั้ง{during ? '' : ` รวม ${baht(rows.reduce((n, m) => n + worth(m, product), 0))}`} {clockwise ? 'เรียงตามเวลา' : 'ยอดสูงสุดอยู่บน'} </span>
          {rows.length > 1 ? <button className="link small" onClick={() => setClockwise(!clockwise)}>{clockwise ? 'เรียงตามยอด' : 'เรียงตามเวลา'}</button> : null}
        </div>
        {have.length > 1 ? <Pills label="ก่อนขายได้" value={reason ?? 'all'} onPick={(k) => setWhich({ ...which, reason: k === 'all' ? undefined : k })}
          items={[{ key: 'all', label: 'ทั้งหมด' }, ...have.map((r) => ({ key: r, label: REASON[r] }))]} /> : null}
      </div>
      {during || name ? <div className="row gap wrap">
        {during ? <button className="chip" aria-label="เลิกกรองตามเวลา" onClick={() => setWhich({ ...which, during: undefined })}>{clock(during[0])}–{clock(during[1])} ✕</button> : null}
        {name ? <button className="chip" aria-label="เลิกกรองตามสินค้า" onClick={() => setWhich({ ...which, product: undefined })}>{shortName(name)} ✕</button> : null}
      </div> : null}
      <div>{(all ? rows : rows.slice(0, SHORT)).map((m) => <Sale key={`${m.at}${m.verdict}`} m={m} of={product} handle={handle} room={l.room} />)}</div>
      {!rows.length ? <p className="muted">ไม่มีครั้งที่ตรงกับที่เลือก</p> : null}
      <div className="row between gap wrap">
        {rows.length > SHORT ? <button className="btn small" onClick={() => setAll(!all)}>{all ? 'ย่อ' : `ดูทั้ง ${num(rows.length)} ครั้ง`}</button> : <span />}
        {spoken ? <small className="muted">ข้อความถอดจากเสียงในเครื่องนี้ อาจมีคำผิด <a href={setup}>แก้คำที่ผิดบ่อย</a></small> : null}
      </div>
    </section>
  );
}

function Sale({ m, of, handle, room }: { m: SalesMoment; of?: string; handle: string; room: string }) {
  const [text, setText] = useState<string | null>(null);
  const read = async () => {
    if (text != null) return setText(null);
    try { setText(((await askSales({ op: 'said', handle, room, at: m.at })) as string | null) || 'ไม่มีข้อความของช่วงนี้แล้ว'); } catch (e) { toast(errMsg(e), 'error'); }
  };
  // What sold the most first; the product asked for before the others.
  const items = [...m.items].sort((a, b) => Number(b.id === of) - Number(a.id === of) || b.gmv - a.gmv);
  const why = m.verdict === 'pinned' && !m.heard ? 'ปักหมุดไว้ ไม่มีเสียงให้เทียบ' : m.verdict === 'pinned' ? 'ปักหมุดไว้ ไม่ได้ยินว่าพูดถึง' : m.verdict === 'unknown' ? 'ไม่มีเสียงให้เทียบ' : m.verdict === 'said' ? 'พูดถึงก่อนขาย' : 'ไม่ได้พูดถึงและไม่ได้ปักหมุด';
  return (
    <article className="sale">
      <span className="when">{clock(m.at)}</span>
      <div>
        {items.map((it) => <div key={it.id} title={it.name}><b>{shortName(it.name)}</b> <span className="muted">{num(it.n)} ชิ้น{items.length > 1 ? ` ${baht(it.gmv)}` : ''}</span></div>)}
        <small className="why-line"><i className={`key r-${m.verdict}`} />{why}{m.hosts.length ? ` ตอน ${and(m.hosts)} ไลฟ์` : ''}</small>
        {m.quote ? <blockquote>{m.quote.before}<mark>{m.quote.word}</mark>{m.quote.after}</blockquote> : null}
        {m.spoken ? <button className="link small" aria-expanded={text != null} onClick={read}>{text != null ? 'ซ่อนคำพูด' : 'อ่านที่พูดใน 3 นาทีก่อนขาย'}</button> : null}
        {text != null ? <div className="said-text">{m.pinned ? <small className="muted">ตอนนั้นปักหมุด {shortName(m.pinned)}</small> : null}<p>{text}</p></div> : null}
      </div>
      <b className="n">{baht(worth(m, of))}</b>
    </article>
  );
}

// ---- who ----

function People({ live, sales, people, nameOf, photo, onRecheck }: { live: PastLive; sales: SalesLive | null; people: Person[]; nameOf: NameOf; photo: (id: string) => string | undefined; onRecheck: () => void }) {
  const s = useData().hosts?.s ?? null;
  const h = live.hosts;
  const again = s && h && s.recheck.live === h.live ? s.recheck : null;
  if (!people.length && !h?.stale) return null;
  const by = sales?.moments.some((m) => m.hosts.length) ? soldWith(sales) : null;
  const then = people.flatMap((p) => p.then ?? []);
  const watched = then.some((p) => p.watching != null);
  const wrote = then.some((p) => p.comments > 0);
  return (
    <section className="card lv-people">
      <h3>ใครไลฟ์</h3>
      {again?.running ? <Notice>กำลังตรวจภาพใหม่ {num(again.done)} จาก {num(again.total)}</Notice>
        : again?.error ? <div className="alert error">{again.error}</div>
        : h?.stale && h.pictures > 0 ? <Notice action={<button className="btn" disabled={s?.recheck.running} onClick={onRecheck}>ตรวจใหม่</button>}>รายชื่อหรือรูปคนไลฟ์เปลี่ยนหลังไลฟ์นี้ ตรวจใหม่เพื่อใช้รายชื่อตอนนี้</Notice>
        : h?.stale ? <p className="muted">รายชื่อหรือรูปคนไลฟ์เปลี่ยนหลังไลฟ์นี้เริ่ม แก้เวลาย้อนหลังไม่ได้ เพราะไม่ได้เก็บภาพไว้</p> : null}
      {people.length ? (
        <table>
          <thead><tr><th>คนไลฟ์</th><th className="n">อยู่หน้ากล้อง</th>{by ? <th className="n">ขายได้ตอนอยู่</th> : null}{watched ? <th className="n">คนดูเฉลี่ย</th> : null}{wrote ? <th className="n">คอมเมนต์ต่อนาที</th> : null}</tr></thead>
          <tbody>
            {people.map((p) => (
              <tr key={p.id}>
                <td><span className="row gap"><Face src={photo(p.id)} size={36} /><b className="truncate">{nameOf(p.id)}</b></span></td>
                <td className="n">{minutes(p.ms)}</td>
                {by && sales ? <td className="n">{sawSales(sales, p.spans) ? <b>{baht(by.get(nameOf(p.id)) ?? 0)}</b> : '–'}</td> : null}
                {watched ? <td className="n">{p.then?.watching != null ? `${num(p.then.watching)} คน` : '–'}</td> : null}
                {wrote ? <td className="n">{p.then ? rate(p.then.perMinute) : '–'}{p.then?.perHundred != null ? <small className="muted block">{rate(p.then.perHundred)} ต่อคนดู 100 คน</small> : null}</td> : null}
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}
      {by && people.length > 1 ? <small className="muted">ถ้าอยู่หน้ากล้องพร้อมกัน ยอดช่วงนั้นนับให้ทุกคน</small> : null}
    </section>
  );
}

// ---- the customers ----

function Asked({ l, handle }: { l: LiveRecap; handle: string }) {
  const most = Math.max(1, ...l.topics.map((t) => t.n));
  if (!l.topics.length && !l.peak) return null;
  return (
    <section className="card lv-asked">
      <div>
        <h3>ลูกค้าถามเรื่องอะไร</h3>
        {l.topics.length ? <div className="lv-topics">{l.topics.slice(0, 6).map((t) => (
          <div key={t.key} className="recap-topic">
            <div className="row between gap"><span>{TOPIC[t.key] ?? t.key}</span><b>{num(t.n)} ครั้ง</b></div>
            <span className="track"><i style={{ left: 0, width: `${(t.n / most) * 100}%` }} /></span>
            {t.examples.length ? <small className="muted">{t.examples.map((e) => `“${e}”`).join(' ')}</small> : null}
          </div>
        ))}</div> : <p className="muted">ยังไม่มีคอมเมนต์ที่จัดกลุ่มได้</p>}
      </div>
      {l.peak ? <PeakShot handle={handle} peak={l.peak} /> : null}
    </section>
  );
}

/** The snapshot kept here from the busiest stretch. */
function PeakShot({ handle, peak }: { handle: string; peak: [number, number] }) {
  const [jpeg, setJpeg] = useState<string | null>(null);
  const [from, to] = peak;
  useEffect(() => {
    let live = true;
    (askHosts({ op: 'recapShot', handle, from, to }) as Promise<string | null>)
      .then((j) => { if (live) setJpeg(j); }, () => { if (live) setJpeg(null); });
    return () => { live = false; };
  }, [handle, from, to]);
  if (!jpeg) return null;
  return <figure><img src={`data:image/jpeg;base64,${jpeg}`} alt="" /><figcaption className="muted small">ช่วงที่คอมเมนต์เยอะสุด {clock(from)}–{clock(to)}</figcaption></figure>;
}

/** Questions ticked as answered, per live, on this computer. */
function useAnswered(live: string) {
  const key = `phang.answered.${live}`;
  const [done, setDone] = useState<string[]>(() => {
    try { return JSON.parse(localStorage.getItem(key) ?? '[]') as string[]; } catch { return []; }
  });
  const save = (next: string[]) => {
    setDone(next);
    try { localStorage.setItem(key, JSON.stringify(next.slice(-500))); } catch { /* full: kept until the page closes */ }
  };
  return { done, tick: (k: string) => save([...done, k]), reset: () => save([]) };
}

/** What was asked lately and not yet ticked, while the live is on. */
function Questions({ l }: { l: LiveRecap }) {
  const { done, tick, reset } = useAnswered(l.live);
  const open = l.questions.filter((q) => !done.includes(q.k));
  const ticked = l.questions.length - open.length;
  return (
    <section className="card">
      <div className="row between wrap gap">
        <h3>ลูกค้าเพิ่งถาม{open.length ? ` ${num(open.length)} ข้อ` : ''}</h3>
        {ticked ? <button className="btn small" onClick={reset}>แสดงข้อที่ตอบแล้วอีกครั้ง ({num(ticked)})</button> : null}
      </div>
      {open.length ? (
        <div className="recap-asks">
          {open.map((q) => (
            <div key={q.k} className="recap-ask">
              <span className="muted">{clock(q.at)}</span>
              <span className="grow">{q.t}<small className="muted">{q.topics.map((t) => TOPIC[t] ?? t).join(', ')}</small></span>
              <button className="btn small" onClick={() => tick(q.k)}>ตอบแล้ว</button>
            </div>
          ))}
        </div>
      ) : <p className="muted" style={{ margin: 0 }}>{l.questions.length ? 'ตอบครบทุกข้อแล้ว' : 'ยังไม่มีใครถามใน 30 นาทีที่ผ่านมา'}</p>}
    </section>
  );
}

/** Where each number comes from, in one place, for whoever asks. */
function Sources({ live, sales }: { live: PastLive; sales: SalesLive | null }) {
  const m = live.hosts?.summary;
  const odd = m ? [m.black ? `ไม่มีวิดีโอ ${num(m.black)} ครั้ง` : '', m.noFace ? `ไม่เห็นหน้าใคร ${num(m.noFace)} ครั้ง` : ''].filter(Boolean).join(' ') : '';
  return (
    <details className="lv-sources">
      <summary>ตัวเลขพวกนี้มาจากไหน</summary>
      <ul>
        {sales ? <li><b>ยอดขาย</b> มาจากหน้า LIVE dashboard ของ Partner Center ระหว่างไลฟ์ แล้วเช็กอีกครั้งหลังจบ 1 ชั่วโมงและตอนเช้าวันถัดไป เพราะ TikTok นับคนที่กดสินค้าในไลฟ์แล้วซื้อทีหลังด้วย ออเดอร์ที่ยกเลิกหรือคืนสินค้า TikTok ไม่ได้หักออก</li> : null}
        {sales ? <li><b>พูดถึงสินค้านั้น</b> คือได้ยินชื่อหรือยี่ห้อของสินค้าใน 3 นาทีก่อนขาย ไม่ได้แปลว่าขายได้เพราะพูด สินค้าที่พูดถึงเกือบตลอดไลฟ์จะเข้ากลุ่มนี้ง่ายกว่า</li> : null}
        {live.recap?.watched ? <li><b>คนดู</b> มาจากข้อมูลไลฟ์ของ TikTok ทุก 10 วินาที</li> : null}
        {live.recap?.topics.length ? <li><b>เรื่องที่ลูกค้าถาม</b> จัดกลุ่มจากคำในคอมเมนต์ หนึ่งข้อความอยู่ได้หลายเรื่อง จึงเป็นตัวเลขโดยประมาณ</li> : null}
        {m ? <li><b>เวลาคนไลฟ์</b> ดูจากวิดีโอสดทุก 3 วินาทีแล้วทิ้งภาพทันที หน้าถูกบังไม่เกิน 2 นาทียังนับต่อ ไลฟ์นี้ตรวจ {num(m.snapshots)} ครั้ง{odd ? ` ${odd}` : ''} ถ้าใช้คิดเงินหรือเวลางาน ควรมีคนตรวจซ้ำ</li> : null}
      </ul>
    </details>
  );
}
