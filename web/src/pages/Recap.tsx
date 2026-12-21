import { useEffect, useState } from 'react';
import { desktop, type LiveRecap, type RecapsState } from '../api';
import { errMsg, useData } from '../data';
import { Confirm, Face, Icon, toast, usePoll } from '../ui';
import { clock, minutes, namesOf, usePhotos } from './Hosts';

// What a live was like, ready by itself when it ends: who was on, when the comments came, what was asked.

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
const num = (n: number) => n.toLocaleString('th-TH');
const rate = (n: number) => n.toLocaleString('th-TH', { maximumFractionDigits: 1 });
const day = (t: number) => new Date(t).toLocaleDateString('th-TH', { weekday: 'short', day: 'numeric', month: 'short' });

/** A channel's lives, the latest open. */
export function Recaps({ handle }: { handle: string }) {
  const [all, setAll] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const [gone, setGone] = useState<string | null>(null);
  const { data, error, reload } = usePoll(() => desktop()!.hosts!({ op: 'recaps', handle, all }) as Promise<RecapsState>, 5000, [handle, all]);
  if (!data) return <section className="card muted">{error ?? 'กำลังโหลด…'}</section>;
  if (!data.lives.length) return <section className="card muted">สรุปจะขึ้นที่นี่เองหลังไลฟ์ครั้งถัดไป ถ้าผู้ช่วยเข้าไลฟ์ช่องนี้อยู่</section>;
  const open = picked ?? data.lives[0].live;
  return (
    <div className="col gap">
      {data.lives.map((l) => l.live === open
        ? <RecapCard key={l.live} l={l} handle={handle} onClose={data.lives.length > 1 ? () => setPicked('') : undefined} onRemove={() => setGone(l.live)} />
        : (
          <button key={l.live} className="card recap-line" aria-expanded={false} onClick={() => setPicked(l.live)}>
            <b>{day(l.from)} {clock(l.from)}–{l.on ? 'ตอนนี้' : clock(l.to)}</b>
            <span className="muted">{minutes(l.to - l.from)} · คอมเมนต์ {num(l.comments)}</span>
            {Icon.back}
          </button>
        ))}
      {data.more && !all ? <div><button className="btn" onClick={() => setAll(true)}>ดูสรุปก่อนหน้า</button></div> : null}
      {gone ? <Confirm title="ลบสรุปของไลฟ์นี้" text="ลบสรุปและข้อความคอมเมนต์ที่ใช้ทำสรุปออกจากเครื่องนี้ กู้คืนไม่ได้ เวลาของคนไลฟ์และคอมเมนต์บน Supabase ไม่ถูกลบ" confirmLabel="ลบ" danger onClose={() => setGone(null)}
        onConfirm={async () => {
          try { await desktop()!.hosts!({ op: 'removeRecap', live: gone }); toast('ลบแล้ว'); } catch (e) { toast(errMsg(e), 'error'); }
          setPicked(null);
          await reload();
        }} /> : null}
    </div>
  );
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
    <div>
      <div className="row between wrap gap">
        <h3>คำถามล่าสุด{open.length ? ` ${num(open.length)} ข้อ` : ''}</h3>
        {ticked ? <button className="btn small" onClick={reset}>แสดงข้อที่ตอบแล้วอีกครั้ง ({num(ticked)})</button> : null}
      </div>
      {open.length ? (
        <div className="recap-asks">
          {open.map((q) => (
            <div key={q.k} className="recap-ask">
              <span className="muted">{clock(q.at)}</span>
              <span className="grow">{q.t}<small className="muted">{q.topics.map((t) => TOPIC[t] ?? t).join(' · ')}</small></span>
              <button className="btn small" onClick={() => tick(q.k)}>ตอบแล้ว</button>
            </div>
          ))}
        </div>
      ) : <p className="muted" style={{ margin: 0 }}>{l.questions.length ? 'ตอบครบทุกข้อแล้ว' : 'ยังไม่มีใครถามใน 30 นาทีที่ผ่านมา'}</p>}
      <p className="muted small" style={{ margin: '6px 0 0' }}>คอมเมนต์ที่ถามราคา ตะกร้า ไซซ์ การส่ง ฯลฯ ใน 30 นาทีล่าสุด ใหม่สุดอยู่บน กด “ตอบแล้ว” เพื่อเอาออกจากรายการ (จำไว้ในเครื่องนี้)</p>
    </div>
  );
}

/** The snapshot kept here from the busiest stretch. */
function PeakShot({ handle, peak }: { handle: string; peak: [number, number] }) {
  const [jpeg, setJpeg] = useState<string | null>(null);
  const [from, to] = peak;
  useEffect(() => {
    let live = true;
    (desktop()!.hosts!({ op: 'recapShot', handle, from, to }) as Promise<string | null>)
      .then((j) => { if (live) setJpeg(j); }, () => { if (live) setJpeg(null); });
    return () => { live = false; };
  }, [handle, from, to]);
  if (!jpeg) return null;
  return <img className="recap-shot" src={`data:image/jpeg;base64,${jpeg}`} alt={`ภาพไลฟ์ช่วง ${clock(from)}–${clock(to)}`} />;
}

function RecapCard({ l, handle, onClose, onRemove }: { l: LiveRecap; handle: string; onClose?: () => void; onRemove: () => void }) {
  const s = useData().hosts?.s ?? null;
  const photo = usePhotos(s);
  const names = s ? namesOf(s) : new Map<string, string>();
  const people = l.people.filter((p) => names.has(p.id));
  const then = l.peakPeople.flatMap((id) => names.get(id) ?? []);
  const left = l.dropPeople.flatMap((id) => names.get(id) ?? []);
  const top = Math.max(1, ...l.bars.map((b) => b.n));
  const most = Math.max(1, ...l.bars.map((b) => b.v ?? 0));
  const inside = (b: { t: number }, s: [number, number] | null) => !!s && b.t < s[1] && b.t + l.step * 60000 > s[0];
  const asked = Math.max(1, ...l.topics.map((t) => t.n));
  // So many bars that not every time fits under them.
  const every = Math.ceil(l.bars.length / 8);
  return (
    <section className="card recap">
      <div className="row between wrap gap">
        <span><b>{day(l.from)} เวลา {clock(l.from)}–{l.on ? 'ตอนนี้' : clock(l.to)}</b> <span className="muted">· {minutes(l.to - l.from)}{l.on ? ' · ยังไลฟ์อยู่ ตัวเลขเพิ่มได้อีก' : ''}</span></span>
        <span className="row gap">
          {onClose ? <button className="btn small" aria-expanded onClick={onClose}>ย่อ</button> : null}
          {l.on ? null : <button className="icon-btn" onClick={onRemove} aria-label="ลบสรุปของไลฟ์นี้" title="ลบสรุปของไลฟ์นี้">{Icon.trash}</button>}
        </span>
      </div>
      {l.on ? <Questions l={l} /> : null}
      <div className="recap-grid">
        <div>
          <h3>ใครไลฟ์</h3>
          {people.length ? people.map((p) => (
            <div key={p.id} className="recap-who">
              <Face src={photo(p.id)} size={36} />
              <span className="grow">
                <span className="truncate">{names.get(p.id)}</span>
                <small className="muted">{[p.watching != null ? `คนดูเฉลี่ย ${num(p.watching)}` : '', `คอมเมนต์ ${rate(p.perMinute)}/นาที`, p.perHundred != null ? `${rate(p.perHundred)} ต่อคนดู 100 คน` : ''].filter(Boolean).join(' · ')}</small>
              </span>
              <b>{minutes(p.ms)}</b>
            </div>
          ))
            : <p className="muted">ไม่มีเวลาของคนในรายชื่อในไลฟ์นี้</p>}
        </div>
        <div>
          <h3>ลูกค้าถามเรื่องอะไร</h3>
          {l.topics.length ? l.topics.slice(0, 6).map((t) => (
            <div key={t.key} className="recap-topic">
              <div className="row between gap"><span>{TOPIC[t.key] ?? t.key}</span><b>{num(t.n)}</b></div>
              <span className="track"><i style={{ left: 0, width: `${(t.n / asked) * 100}%` }} /></span>
              {t.examples.length ? <small className="muted">{t.examples.map((e) => `“${e}”`).join(' ')}</small> : null}
            </div>
          )) : <p className="muted">ยังไม่มีคอมเมนต์ที่จัดกลุ่มได้</p>}
        </div>
      </div>
      {l.watched ? (
        <div>
          <h3>คนดูสูงสุด {num(l.watched.most)} คน <span className="muted">ตอน {clock(l.watched.mostAt)} · เฉลี่ย {num(l.watched.average)} คน</span></h3>
          {l.drop ? <p className="muted" style={{ margin: 0 }}>คนออกเยอะสุดช่วง <b>{clock(l.drop[0])}–{clock(l.drop[1])}</b>{left.length ? ` ตอน ${left.join(' และ ')} อยู่หน้ากล้อง` : ''}</p> : null}
          <div className="time-bars by-live" role="img" aria-label={`คนดูสูงสุด ${l.watched.most} คน ตอน ${clock(l.watched.mostAt)}`}>
            {l.bars.map((b, i) => (
              <span key={b.t} className={b.v ? 'has' : ''} data-tip={`${clock(b.t)}–${clock(b.t + l.step * 60000)} · ${b.v != null ? `เฉลี่ย ${num(b.v)} คน` : 'ไม่รู้จำนวน'}`}>
                <i className={inside(b, l.drop) ? 'low' : ''} style={{ height: b.v ? `max(3px, calc((100% - 21px) * ${b.v / most}))` : 0 }} />
                <small>{i % every ? '\u00a0' : clock(b.t)}</small>
              </span>
            ))}
          </div>
        </div>
      ) : null}
      <div>
        <h3>คอมเมนต์ {num(l.comments)} ข้อความ{l.writers ? ` จาก ${num(l.writers)} คน` : ''}{l.perMinute ? <span className="muted"> · {rate(l.perMinute)} ข้อความต่อนาที</span> : null}</h3>
        {l.peak ? <p className="muted" style={{ margin: 0 }}>เยอะสุดช่วง <b>{clock(l.peak[0])}–{clock(l.peak[1])}</b>{then.length ? ` ตอน ${then.join(' และ ')} อยู่หน้ากล้อง` : ''}</p> : null}
        {l.comments ? (
          <div className="time-bars by-live" role="img" aria-label={l.peak ? `คอมเมนต์เยอะสุดช่วง ${clock(l.peak[0])} ถึง ${clock(l.peak[1])}` : 'คอมเมนต์ตลอดไลฟ์'}>
            {l.bars.map((b, i) => (
              <span key={b.t} className={b.n ? 'has' : ''} data-tip={`${clock(b.t)}–${clock(b.t + l.step * 60000)} · ${num(b.n)} ข้อความ`}>
                <i className={inside(b, l.peak) ? 'top' : ''} style={{ height: b.n ? `max(3px, calc((100% - 21px) * ${b.n / top}))` : 0 }} />
                <small>{i % every ? '\u00a0' : clock(b.t)}</small>
              </span>
            ))}
          </div>
        ) : null}
        {l.peak ? <PeakShot handle={handle} peak={l.peak} /> : null}
      </div>
      <p className="muted small" style={{ margin: 0 }}>{l.watched ? 'จำนวนคนดูมาจากข้อมูลไลฟ์ของ TikTok ทุก 10 วินาที ช่วงที่ไม่มีข้อมูลจะไม่นับ · ' : ''}แอปจัดกลุ่มคำถามจากคำในคอมเมนต์ หนึ่งข้อความอยู่ได้หลายเรื่อง จึงเป็นตัวเลขโดยประมาณ</p>
    </section>
  );
}
