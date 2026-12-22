import { useState } from 'react';
import { changed, desktop, type SalesChannel, type SalesFix } from '../api';
import { errMsg, type Channel } from '../data';
import { Confirm, Icon, Notice, Switch, toast, usePoll } from '../ui';
import { clock } from './Hosts';
import { Alerts } from './Lives';

// Following a channel's sales (TikTok Shop Partner Center) and what its host says: a section of
// the channel's setup. What comes of it is in the summary of each live (Lives.tsx).

export function SalesSetup({ c }: { c: Channel }) {
  const sales = desktop()?.sales;
  const { data, error, reload } = usePoll(async () => (c.handle ? ((await sales!({ op: 'channel', handle: c.handle, open: '' })) as SalesChannel) : null), 5000, [c.handle]);
  const [busy, setBusy] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  if (!sales) return null;
  if (!c.handle) return <Notice action={<a className="btn" href={`#/channel/${c.id}/setup`}>ใส่ชื่อ @</a>}>ใส่ชื่อ @ ของช่องก่อน จึงจะเก็บยอดขายได้</Notice>;
  if (!data) return <p className="muted">{error ?? 'กำลังโหลด…'}</p>;
  const turn = async (p: Promise<unknown>) => {
    setBusy(true);
    try { await p; changed(); await reload(); } catch (e) { toast(errMsg(e), 'error'); }
    setBusy(false);
  };
  const { on } = data;
  return (
    <div className="col gap">
      <section className="card">
        <label className="switch-line">
          <span><b>เก็บยอดขายจาก Partner Center</b><span className="muted small block">ตอนช่องนี้ไลฟ์ แอปจดว่าสินค้าไหนขายได้ตอนไหน และตอนนั้นปักหมุดอะไรอยู่ ต้องมีบัญชี Partner Center (MCN) ที่ดูยอดช่องนี้ได้ ยอดขาย ชื่อคนหน้ากล้อง และคำพูดที่ถอดเป็นข้อความ เก็บในเครื่องนี้และส่งไปเก็บที่เซิร์ฟเวอร์ของผู้พัฒนาผังไลฟ์ด้วย เสียงไม่ถูกส่ง</span></span>
          <Switch on={on} label="เก็บยอดขายจาก Partner Center" disabled={busy} onChange={(v) => turn(sales({ op: 'follow', handle: c.handle, on: v }))} />
        </label>
        {on && !data.login && (data.live || data.listedAt) ? (
          <p className="muted small" style={{ margin: '12px 0 0' }}>
            {data.live ? <>กำลังเก็บยอดของไลฟ์ตอนนี้ <a href={`#/channel/${c.id}/past`}>ดูสรุป</a></>
              : `ดูรายชื่อไลฟ์ใน Partner Center ล่าสุด ${clock(data.listedAt)} ไม่เห็นช่องนี้ ถ้าช่องนี้ไลฟ์อยู่ บัญชี MCN นี้อาจดูยอดช่องนี้ไม่ได้`}
          </p>
        ) : null}
        <Account data={data} reload={reload} />
      </section>
      <Alerts s={data} />
      {on && !data.speech ? <p className="muted">เครื่องนี้ถอดเสียงไม่ได้ (ทำได้เฉพาะบน Mac) สรุปจะมีแค่ยอดขายกับสินค้าที่ปักหมุด</p> : null}
      {on && data.speech ? (
        <>
          <h2 style={{ margin: '8px 0 0' }}>คำพูดก่อนขาย</h2>
          <section className="card col gap">
            <p className="muted" style={{ margin: 0 }}>
              แอปถอดเสียงคนไลฟ์เป็นข้อความในเครื่องนี้ เพื่อดูว่าก่อนขายได้พูดถึงสินค้านั้นไหม
              {data.speechAccess === 'ask' ? ' Mac จะถามก่อนว่าให้ผังไลฟ์ถอดเสียงไหม ให้กด “อนุญาต” (ถามใหม่ทุกครั้งที่อัปเดตแอป)' : ''}
            </p>
            <label className="switch-line">
              <span><b>ถอดเสียงหลังจบไลฟ์</b><span className="muted small block">สำหรับเครื่องช้า ระหว่างไลฟ์เก็บแค่เสียงไว้ จบแล้วค่อยถอดเป็นข้อความ สรุปจะครบช้าลง ใช้กับทุกช่องในเครื่องนี้</span></span>
              <Switch on={data.speechLater} label="ถอดเสียงหลังจบไลฟ์" disabled={busy} onChange={(v) => turn(sales({ op: 'speechLater', on: v }))} />
            </label>
            <Words fixes={data.fixes} hints={data.hints} onSaved={reload} />
          </section>
        </>
      ) : null}
      {data.lives.length ? (
        <section className="card row between gap wrap">
          <span><b>ยอดขายที่เก็บไว้ {data.lives.length}{data.more ? '+' : ''} ไลฟ์</b><span className="muted small block">ลบทีละไลฟ์ได้ในหน้าสรุปของไลฟ์นั้น</span></span>
          <button className="btn danger-line" disabled={data.live} onClick={() => setForgetting(true)}>ลบทั้งหมด</button>
        </section>
      ) : null}
      {forgetting ? (
        <Confirm title="ลบยอดขายที่เก็บไว้ของช่องนี้" danger confirmLabel="ลบทั้งหมด" onClose={() => setForgetting(false)}
          text="ยอดขาย สินค้าที่ปักหมุด ข้อความที่ถอดจากเสียง และเสียงที่ยังไม่ได้ถอดของทุกไลฟ์ช่องนี้ในเครื่องนี้จะหายไป กู้คืนไม่ได้ ข้อมูลใน Partner Center และที่ส่งขึ้น Supabase แล้วไม่ถูกลบ"
          onConfirm={async () => {
            try { await sales({ op: 'forget', handle: c.handle }); changed(); await reload(); toast('ลบแล้ว'); } catch (e) { toast(errMsg(e), 'error'); }
          }} />
      ) : null}
    </div>
  );
}

/** The Partner Center login of this computer, one for all channels: shown while the channel is
 *  followed, and after that for as long as the login is still here. */
function Account({ data, reload }: { data: SalesChannel; reload: () => Promise<void> }) {
  const [leaving, setLeaving] = useState(false);
  const ask = async (op: 'showLogin' | 'logOut') => {
    try { await desktop()!.sales!({ op }); await reload(); } catch (e) { toast(errMsg(e), 'error'); }
  };
  const inside = data.loggedIn && !data.login;
  if (!data.on && !inside) return null;
  return (
    <div className="row between gap wrap account">
      <span>
        <b>บัญชี Partner Center</b>
        <span className="muted small block">
          {inside ? 'ล็อกอินอยู่ ใช้ด้วยกันทุกช่องในเครื่องนี้'
            : data.login ? 'ยังไม่ได้ล็อกอิน ยอดขายจะเข้าหลังล็อกอินบัญชี MCN ที่ดูยอดช่องนี้ได้'
            : 'กำลังเช็กว่าล็อกอินอยู่ไหม ถ้านานเกิน 1 นาที กดเปิดหน้าล็อกอินดูได้'}
        </span>
      </span>
      {inside ? <button className="btn" onClick={() => setLeaving(true)}>ออกจากระบบ</button>
        : <button className={data.login ? 'btn primary' : 'btn'} onClick={() => ask('showLogin')}>เปิดหน้าล็อกอิน</button>}
      {leaving ? (
        <Confirm title="ออกจากระบบ Partner Center" danger confirmLabel="ออกจากระบบ" onClose={() => setLeaving(false)}
          text="แอปจะหยุดเก็บยอดขายของทุกช่องในเครื่องนี้ รวมไลฟ์ที่กำลังออนแอร์ จนกว่าจะล็อกอินใหม่ ยอดที่เก็บไว้แล้วไม่หาย"
          onConfirm={() => ask('logOut')} />
      ) : null}
    </div>
  );
}

type Row = SalesFix & { key: number };
let rowKey = 0;
const rows = (fs: SalesFix[]): Row[] => fs.map((f) => ({ ...f, key: ++rowKey }));

/** The words the recognizer gets wrong (put right in what is shown) and the words it is told to
 *  expect, besides each live's products. Every channel on this computer. */
function Words({ fixes, hints, onSaved }: { fixes: SalesFix[]; hints: string[]; onSaved: () => unknown }) {
  const [open, setOpen] = useState(false);
  const [fx, setFx] = useState<Row[]>([]);
  const [hs, setHs] = useState<string[]>(hints);
  const [word, setWord] = useState('');
  const [busy, setBusy] = useState(false);
  const start = () => { setFx(rows(fixes.length ? fixes : [{ from: '', to: '' }])); setHs(hints); setWord(''); setOpen(true); };
  const setRow = (key: number, k: keyof SalesFix, v: string) => setFx(fx.map((f) => (f.key === key ? { ...f, [k]: v } : f)));
  // A word with nothing to put in its place would be taken out of every text.
  const half = fx.some((f) => !!f.from.trim() !== !!f.to.trim());
  const addWord = () => {
    const w = word.trim();
    if (w && !hs.includes(w)) setHs([...hs, w]);
    setWord('');
  };
  const save = async () => {
    setBusy(true);
    try {
      const done = fx.filter((f) => f.from.trim() && f.to.trim()).map(({ from, to }) => ({ from, to }));
      await desktop()?.sales?.({ op: 'words', fixes: done, hints: word.trim() && !hs.includes(word.trim()) ? [...hs, word.trim()] : hs });
      await onSaved();
      setOpen(false);
      toast('บันทึกแล้ว ใช้กับข้อความทั้งหมด รวมไลฟ์ที่ผ่านมา');
    } catch (e) { toast(errMsg(e), 'error'); }
    setBusy(false);
  };
  if (!open) {
    return (
      <div className="row between gap">
        <span><b>คำที่ถอดเสียงผิด</b><span className="muted small block">แก้ให้อยู่ {fixes.length} คำ และบอกตัวถอดเสียงไว้ก่อน {hints.length} คำ ใช้กับทุกช่องในเครื่องนี้</span></span>
        <button className="btn" onClick={start}>แก้คำ</button>
      </div>
    );
  }
  return (
    <div className="col gap sales-words">
      <div>
        <b>แก้คำที่ถอดผิดบ่อย</b>
        <span className="muted small block">แอปจะเปลี่ยนให้ทั้งตอนแสดงและตอนดูว่าพูดถึงสินค้าไหม ใช้กับทุกช่องในเครื่องนี้ รวมไลฟ์ที่ผ่านมา</span>
      </div>
      {fx.map((f) => (
        <div key={f.key} className="row gap">
          <input value={f.from} onChange={(e) => setRow(f.key, 'from', e.target.value)} placeholder="ที่ถอดผิด เช่น เฮเด" aria-label="คำที่ถอดผิด" />
          <span className="muted">เป็น</span>
          <input value={f.to} onChange={(e) => setRow(f.key, 'to', e.target.value)} placeholder="ที่ถูก เช่น ไฮเดย์" aria-label="คำที่ถูก" />
          <button className="icon-btn" aria-label="ลบคำนี้" title="ลบคำนี้" onClick={() => setFx(fx.filter((x) => x.key !== f.key))}>{Icon.trash}</button>
        </div>
      ))}
      {half ? <div className="small error-text">ใส่ให้ครบทั้งคำที่ถอดผิดและคำที่ถูก</div> : null}
      <div><button className="btn small" onClick={() => setFx([...fx, ...rows([{ from: '', to: '' }])])}>{Icon.plus} เพิ่มคำ</button></div>
      <div>
        <b>คำที่ร้านพูดบ่อย</b>
        <span className="muted small block">บอกตัวถอดเสียงไว้ก่อน เช่น ชื่อสี ชื่อรุ่น ชื่อโปร คำสั้นๆ 1–2 คำได้ผลดีสุด ชื่อสินค้าที่ปักหมุดในไลฟ์ใส่ให้เองแล้ว มีผลกับเสียงที่ถอดหลังจากนี้</span>
      </div>
      {hs.length ? <div className="row gap wrap">{hs.map((h) => <button key={h} type="button" className="chip" aria-label={`ลบ ${h}`} title="ลบคำนี้" onClick={() => setHs(hs.filter((x) => x !== h))}>{h} ✕</button>)}</div> : null}
      <div className="row gap">
        <input value={word} onChange={(e) => setWord(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') addWord(); }} placeholder="เช่น สเปซเกรย์" aria-label="คำที่ร้านพูดบ่อย" />
        <button className="btn" onClick={addWord}>เพิ่ม</button>
      </div>
      <div className="row gap">
        <button className="btn primary" disabled={busy || half} onClick={save}>บันทึก</button>
        <button className="btn ghost" disabled={busy} onClick={() => setOpen(false)}>ยกเลิก</button>
      </div>
    </div>
  );
}
