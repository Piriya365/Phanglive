import { useState } from 'react';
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
        ? <RecapCard key={l.live} l={l} onClose={data.lives.length > 1 ? () => setPicked('') : undefined} onRemove={() => setGone(l.live)} />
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

function RecapCard({ l, onClose, onRemove }: { l: LiveRecap; onClose?: () => void; onRemove: () => void }) {
  const s = useData().hosts?.s ?? null;
  const photo = usePhotos(s);
  const names = s ? namesOf(s) : new Map<string, string>();
  const people = l.people.filter((p) => names.has(p.id));
  const then = l.peakPeople.flatMap((id) => names.get(id) ?? []);
  const top = Math.max(1, ...l.bars.map((b) => b.n));
  const most = Math.max(1, ...l.topics.map((t) => t.n));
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
      <div className="recap-grid">
        <div>
          <h3>ใครไลฟ์</h3>
          {people.length ? people.map((p) => <div key={p.id} className="recap-who"><Face src={photo(p.id)} size={36} /><span className="truncate">{names.get(p.id)}</span><b>{minutes(p.ms)}</b></div>)
            : <p className="muted">ไม่มีเวลาของคนในรายชื่อในไลฟ์นี้</p>}
        </div>
        <div>
          <h3>ลูกค้าถามเรื่องอะไร</h3>
          {l.topics.length ? l.topics.slice(0, 6).map((t) => (
            <div key={t.key} className="recap-topic">
              <div className="row between gap"><span>{TOPIC[t.key] ?? t.key}</span><b>{num(t.n)}</b></div>
              <span className="track"><i style={{ left: 0, width: `${(t.n / most) * 100}%` }} /></span>
              {t.examples.length ? <small className="muted">{t.examples.map((e) => `“${e}”`).join(' ')}</small> : null}
            </div>
          )) : <p className="muted">ยังไม่มีคอมเมนต์ที่จัดกลุ่มได้</p>}
        </div>
      </div>
      <div>
        <h3>คอมเมนต์ {num(l.comments)} ข้อความ{l.writers ? ` จาก ${num(l.writers)} คน` : ''}</h3>
        {l.peak ? <p className="muted" style={{ margin: 0 }}>เยอะสุดช่วง <b>{clock(l.peak[0])}–{clock(l.peak[1])}</b>{then.length ? ` ตอน ${then.join(' และ ')} อยู่หน้ากล้อง` : ''}</p> : null}
        {l.comments ? (
          <div className="time-bars by-live" role="img" aria-label={l.peak ? `คอมเมนต์เยอะสุดช่วง ${clock(l.peak[0])} ถึง ${clock(l.peak[1])}` : 'คอมเมนต์ตลอดไลฟ์'}>
            {l.bars.map((b, i) => (
              <span key={b.t} className={b.n ? 'has' : ''} data-tip={`${clock(b.t)}–${clock(b.t + l.step * 60000)} · ${num(b.n)} ข้อความ`}>
                <i className={l.peak && b.t < l.peak[1] && b.t + l.step * 60000 > l.peak[0] ? 'top' : ''} style={{ height: b.n ? `max(3px, calc((100% - 21px) * ${b.n / top}))` : 0 }} />
                <small>{i % every ? '\u00a0' : clock(b.t)}</small>
              </span>
            ))}
          </div>
        ) : null}
      </div>
      <p className="muted small" style={{ margin: 0 }}>แอปจัดกลุ่มคำถามจากคำในคอมเมนต์ หนึ่งข้อความอยู่ได้หลายเรื่อง จึงเป็นตัวเลขโดยประมาณ</p>
    </section>
  );
}
