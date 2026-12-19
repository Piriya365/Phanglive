import { useEffect, useState } from 'react';
import { api, desktop, type Account, type AccountOptions, type Product, type RoomState } from '../api';
import { formatDate } from '../format';
import { Badge, Empty, Icon, Pills, Switch, toast, usePoll } from '../ui';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Load + save one account's options; returns [options, save]. */
export function useOptions(accountId: string) {
  const { data, reload } = usePoll(() => api.options(accountId), 5000, [accountId]);
  const save = async (patch: Partial<AccountOptions>, msg = 'บันทึกแล้ว') => {
    try {
      await api.saveOptions(accountId, patch);
      if (msg) toast(msg);
      reload();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  return [data, save, reload] as const;
}

export function Toggle({ on, label, hint, onChange }: { on: boolean; label: string; hint?: string; onChange: (v: boolean) => void }) {
  return (
    <label className="switch-line toggle-line">
      <span>{label}{hint ? <span className="muted small block">{hint}</span> : null}</span>
      <Switch on={on} label={label} onChange={onChange} />
    </label>
  );
}

// ---------- tools while a live from this app is on ----------

export function LiveTools({ a, room }: { a: Account; room: RoomState }) {
  const [opts, save] = useOptions(a.id);
  const products = usePoll(() => api.products(a.id), 5000, [a.id]);
  const fresh = (at: string) => !!at && Date.now() - new Date(at).getTime() < 15000;
  // In the desktop app only the assistant goes into the live; the old Electron app also had a window of the channel's own account.
  const inRoom = fresh(room.keeperSeen) || (!!room.replyVia && fresh(room.hubSeen));
  const pin = async (p: Product, op: 'pin' | 'unpin') => {
    try {
      await api.roomPin(room.sessionId, p.productId, op);
      toast(op === 'pin' ? `สั่งปักหมุด ${p.title}` : `สั่งเลิกปัก ${p.title}`, 'info');
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  return (
    <section className="card col gap">
      <div className="stats-3">
        <div><span className="muted small">คนดูตอนนี้</span><b>{room.viewers.toLocaleString('th-TH')}</b></div>
        <div><span className="muted small">สูงสุด</span><b>{room.peakViewers.toLocaleString('th-TH')}</b></div>
        <div><span className="muted small">ยอดขาย</span><b>{room.gmvText || '–'}</b></div>
      </div>
      <div className="row gap wrap small">
        {!a.hasCookie ? <Badge tone="warn">{room.replyVia ? 'ช่องนี้ยังไม่ได้เชื่อม TikTok จึงปักหมุดและดูยอดขายไม่ได้' : 'ยังไม่ได้เชื่อม TikTok จึงอ่านแชท ตอบ และปักหมุดไม่ได้'}</Badge>
          : inRoom ? <Badge tone="ok">เชื่อมกับห้องไลฟ์แล้ว</Badge>
          : room.replyVia ? <Badge tone="warn">ผู้ช่วยกำลังเข้าห้องไลฟ์</Badge>
          : <Badge tone="warn">ผู้ช่วยไม่ได้ดูแลไลฟ์นี้ จึงไม่อ่านแชทและไม่ตอบ</Badge>}
        {room.repliesFailed ? <Badge tone="error">ส่งไม่สำเร็จ {room.repliesFailed}</Badge> : null}
        {room.aiStatus ? <span className="muted">AI: {room.aiStatus}</span> : null}
      </div>
      {opts ? (
        <div className="two-lines">
          <label className="switch-line">ตอบเมื่อตรงกับคำ<Switch on={opts.keywordReply} label="ตอบเมื่อตรงกับคำ" onChange={(v) => save({ keywordReply: v }, '')} /></label>
          <label className="switch-line">ตอบด้วย AI<Switch on={opts.aiReply} label="ตอบด้วย AI" onChange={(v) => save({ aiReply: v }, '')} /></label>
          <label className="switch-line">ปักหมุดตามผัง<Switch on={opts.autoPin} label="ปักหมุดตามผัง" onChange={(v) => save({ autoPin: v }, '')} /></label>
        </div>
      ) : null}
      {products.data?.length ? (
        <div>
          <b>สินค้าในตะกร้า</b>
          <div className="prod-list">
            {products.data.map((p) => (
              <div key={p.productId} className={`prod ${room.pinned === p.productId ? 'on' : ''}`}>
                {p.image ? <img src={p.image} alt="" /> : <div className="prod-ph">{Icon.pin}</div>}
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div className="truncate"><b>{p.title || p.productId}</b></div>
                  <div className="muted small">{p.price}</div>
                </div>
                {room.pinned === p.productId
                  ? <button className="btn small" onClick={() => pin(p, 'unpin')}>เลิกปัก</button>
                  : <button className="btn small" onClick={() => pin(p, 'pin')}>{Icon.pin} ปัก</button>}
              </div>
            ))}
          </div>
        </div>
      ) : null}
    </section>
  );
}

// ---------- products ----------

export function ProductsTab({ a }: { a: Account }) {
  const { data, reload } = usePoll(() => api.products(a.id), 5000, [a.id]);
  const [opts, save] = useOptions(a.id);
  const [busy, setBusy] = useState(false);
  const bridge = desktop();
  const doImport = async () => {
    if (!bridge) return;
    setBusy(true);
    toast('กำลังเปิดหน้าชุดสินค้าใน TikTok Shop เพื่อดึงรายการ…', 'info');
    try {
      const r = await bridge.importProducts(a.id);
      if (r.ok) toast(`นำเข้าสินค้า ${r.count} รายการ`);
      else toast(r.error ?? 'นำเข้าไม่สำเร็จ', 'error');
      reload();
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="col gap">
      <section className="card">
        <div className="row between wrap gap">
          <div>
            <h3>ตะกร้าสินค้าของบัญชีนี้</h3>
            <p className="muted small">ดึงจาก “ชุดสินค้า (Product set)” ใน TikTok Shop ของบัญชีที่เชื่อมไว้ ใช้เลือกสินค้าในผังปักหมุด ปักหมุดระหว่างไลฟ์ และให้ AI รู้จักสินค้า</p>
          </div>
          <div className="row gap">
            {bridge ? (
              <button className="btn primary" disabled={busy || !a.hasCookie} onClick={doImport}>{busy ? 'กำลังดึง…' : 'ดึงสินค้าจาก TikTok Shop'}</button>
            ) : null}
            {data?.length ? <button className="btn ghost danger-text" onClick={async () => { await api.clearProducts(a.id); reload(); }}>ล้างรายการ</button> : null}
          </div>
        </div>
        {!a.hasCookie ? <p className="error-text small">ไปที่ “เชื่อมต่อ TikTok” ก่อน</p> : null}
        {opts ? <Toggle on={opts.autoPin} label="ปักหมุดสินค้าบน TikTok ตามผังเวลาอัตโนมัติ" hint="เมื่อจุดปักหมุดในผังผูกกับสินค้าในตะกร้า แอปจะสั่งปัก/เลิกปักในไลฟ์จริงให้ตรงเวลา" onChange={(v) => save({ autoPin: v })} /> : null}
      </section>
      {data && data.length === 0 ? (
        <Empty icon={Icon.pin} title="ยังไม่มีสินค้า" text="กด “ดึงสินค้าจาก TikTok Shop” — ต้องมีชุดสินค้าในหน้า LIVE ของ TikTok Shop ก่อน" />
      ) : (
        <div className="table-wrap card flush">
          <table>
            <thead><tr><th style={{ width: 64 }}></th><th>สินค้า</th><th>ราคา</th><th>รหัส</th></tr></thead>
            <tbody>
              {data?.map((p) => (
                <tr key={p.productId}>
                  <td>{p.image ? <img className="prod-img" src={p.image} alt="" /> : null}</td>
                  <td><b>{p.title || '—'}</b></td>
                  <td>{p.price || '—'}</td>
                  <td className="mono small muted">{p.productId}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

// ---------- AI replies ----------

export function AITab({ a }: { a: Account }) {
  const [opts, save] = useOptions(a.id);
  const ai = usePoll(() => api.ai(), 5000);
  const [notes, setNotes] = useState('');
  const [banned, setBanned] = useState('');
  const [q, setQ] = useState('');
  const [ans, setAns] = useState<string[] | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (opts) {
      setNotes(opts.aiNotes);
      setBanned(opts.aiBanned);
    }
  }, [opts?.aiNotes, opts?.aiBanned]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!opts) return <p className="muted">กำลังโหลด…</p>;
  return (
    <div className="two-col">
      <section className="card">
        <h3>ตอบแชทด้วย AI</h3>
        {!ai.data?.hasKey ? <p className="error-text small">ยังไม่ได้ใส่ API key — ตั้งค่าที่หน้า “ตั้งค่าและระบบ” → การเชื่อมต่อ AI</p> : <p className="muted small">ใช้โมเดล {ai.data.model}</p>}
        <Toggle on={opts.aiReply} label="เปิดให้ AI ตอบคำถามที่ไม่ตรงกฎคำค้น" hint="ทุก 15 วินาที AI อ่านคำถามล่าสุด ตอบได้สูงสุด 3 ข้อ เว้นระยะ 5–8 วินาที และไม่ตอบหัวข้อเดิมซ้ำภายใน 3 นาที" onChange={(v) => save({ aiReply: v })} />
        <label className="field">
          <span>ข้อมูลร้าน / คำแนะนำให้ AI</span>
          <textarea rows={6} value={notes} maxLength={4000} onChange={(e) => setNotes(e.target.value)} placeholder="เช่น ส่งฟรีเมื่อซื้อครบ 299 · ส่งภายใน 1-2 วัน · ไซซ์เสื้อ S-XL อก 34-46 นิ้ว" />
        </label>
        <label className="field">
          <span>เรื่องที่ห้ามตอบ (คั่นด้วย ,)</span>
          <input value={banned} maxLength={1000} onChange={(e) => setBanned(e.target.value)} placeholder="เช่น ร้านคู่แข่ง, รักษาโรค, การเมือง" />
        </label>
        <div className="row end"><button className="btn primary" onClick={() => save({ aiNotes: notes, aiBanned: banned })}>บันทึก</button></div>
      </section>
      <section className="card">
        <h3>ลองถาม AI</h3>
        <div className="row gap">
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="เช่น เสื้อตัวนี้มีไซซ์ไหนบ้าง" />
          <button className="btn" disabled={busy || !q.trim()} onClick={async () => {
            setBusy(true);
            try {
              setAns((await api.tryAI(a.id, q)).replies.map((r) => r.reply));
            } catch (e) {
              toast(errMsg(e), 'error');
            } finally {
              setBusy(false);
            }
          }}>{busy ? 'กำลังถาม…' : 'ถาม'}</button>
        </div>
        {ans ? (
          ans.length ? (
            <div className="chat-demo">
              <div className="bubble viewer">{q}</div>
              {ans.map((x, i) => <div key={i} className="bubble shop">{x}</div>)}
            </div>
          ) : <p className="muted">AI เลือกไม่ตอบคำถามนี้ (ไม่เกี่ยวกับสินค้า/การสั่งซื้อ)</p>
        ) : null}
        <p className="muted small" style={{ marginTop: 12 }}>AI รู้จักสินค้าในหัวข้อ “สินค้า” และสินค้าที่ปักอยู่ คำตอบส่งผ่านแชทไลฟ์ของบัญชีนี้</p>
      </section>
    </div>
  );
}

// ---------- overlay ----------

const positions: { key: string; label: string }[] = [
  { key: 'tl', label: 'บนซ้าย' },
  { key: 'tr', label: 'บนขวา' },
  { key: 'center', label: 'กลาง' },
  { key: 'bl', label: 'ล่างซ้าย' },
  { key: 'br', label: 'ล่างขวา' },
];

export function OverlayTab({ a }: { a: Account }) {
  const [opts, save, reload] = useOptions(a.id);
  const bridge = desktop();
  const [manual, setManual] = useState('');
  const [stamp, setStamp] = useState(Date.now());
  if (!opts) return <p className="muted">กำลังโหลด…</p>;
  const ov = opts.overlay;
  const setImage = async (path: string) => {
    if (!path) return;
    try {
      await api.setOverlay(a.id, path);
      setStamp(Date.now());
      reload();
      toast('ตั้งภาพซ้อนแล้ว');
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  const posStyle: Record<string, React.CSSProperties> = {
    tl: { top: '4%', left: '5%' }, tr: { top: '4%', right: '5%' }, bl: { bottom: '4%', left: '5%' }, br: { bottom: '4%', right: '5%' },
    center: { top: '50%', left: '50%', transform: 'translate(-50%,-50%)' },
  };
  return (
    <div className="two-col">
      <section className="card">
        <h3>ภาพซ้อนบนไลฟ์ (โลโก้ / ป้ายโปร)</h3>
        <p className="muted small">วางรูปทับวิดีโอตลอดไลฟ์ เมื่อมีภาพซ้อน แอปจะส่งภาพแบบเข้ารหัสใหม่ให้อัตโนมัติ (ใช้ CPU มากขึ้น)</p>
        <div className="row gap wrap" style={{ margin: '8px 0' }}>
          {bridge ? <button className="btn primary" onClick={async () => setImage(await bridge.pickImage())}>เลือกรูป…</button> : (
            <>
              <input value={manual} onChange={(e) => setManual(e.target.value)} placeholder="/path/to/logo.png" />
              <button className="btn" onClick={() => setImage(manual)}>ตั้งรูป</button>
            </>
          )}
          {ov.path ? <button className="btn ghost danger-text" onClick={async () => { await api.clearOverlay(a.id); reload(); }}>เอาออก</button> : null}
        </div>
        <label className="field"><span>ตำแหน่ง</span>
          <div><Pills label="ตำแหน่งภาพ" value={ov.pos} items={positions} onPick={(k) => save({ overlay: { ...ov, pos: k as typeof ov.pos } }, '')} /></div>
        </label>
        <label className="field"><span>ขนาด {ov.scale}% ของความกว้างวิดีโอ</span>
          <input type="range" min={5} max={100} value={ov.scale} onChange={(e) => save({ overlay: { ...ov, scale: Number(e.target.value) } }, '')} />
        </label>
        <label className="field"><span>ความทึบ {ov.opacity}%</span>
          <input type="range" min={10} max={100} value={ov.opacity} onChange={(e) => save({ overlay: { ...ov, opacity: Number(e.target.value) } }, '')} />
        </label>
      </section>
      <section className="card">
        <h3>ตัวอย่าง</h3>
        <div className="ov-preview">
          {ov.path ? (
            <img src={`/api/accounts/${a.id}/overlay/image?t=${stamp}`} alt="" style={{ position: 'absolute', width: `${ov.scale}%`, opacity: ov.opacity / 100, ...posStyle[ov.pos] }} />
          ) : <span className="small" style={{ color: 'var(--up)' }}>ยังไม่มีภาพซ้อน</span>}
        </div>
        <p className="muted small">ตัวอย่างบนจอแนวตั้ง 9:16 — ภาพจริงขึ้นอยู่กับขนาดคลิป</p>
      </section>
    </div>
  );
}

// ---------- small option blocks reused in other tabs ----------

export function ProxyField({ a }: { a: Account }) {
  const [opts, save] = useOptions(a.id);
  const [v, setV] = useState('');
  useEffect(() => setV(opts?.proxyUrl ?? ''), [opts?.proxyUrl]);
  return (
    <section className="card">
      <h3>Proxy ของบัญชีนี้ (ไม่บังคับ)</h3>
      <p className="muted small">ใช้กับการเชื่อม TikTok ทุกอย่างของบัญชีนี้ (ล็อกอิน ตรวจ cookie แชท ปักหมุด ยอดขาย) ส่วนวิดีโอส่งตรงไม่ผ่าน proxy — เหมือนโหมดเริ่มต้นของต้นฉบับ</p>
      <div className="row gap">
        <input className="mono" value={v} onChange={(e) => setV(e.target.value)} placeholder="http://user:pass@host:port หรือ socks5://host:port" />
        <button className="btn" onClick={() => save({ proxyUrl: v })}>บันทึก</button>
      </div>
    </section>
  );
}

export function SilenceToggle({ a }: { a: Account }) {
  const [opts, save] = useOptions(a.id);
  if (!opts) return null;
  return (
    <section className="card">
      <Toggle on={opts.silenceStop} label="ปิดไลฟ์เองเมื่อเสียงเงียบนาน 3 นาที" hint="กันไลฟ์ภาพนิ่ง/ไม่มีเสียงค้างไว้ (ตรวจเสียงต่ำกว่า -50 dB ต่อเนื่อง 180 วินาที แบบเดียวกับต้นฉบับ)" onChange={(v) => save({ silenceStop: v })} />
    </section>
  );
}

export function KeywordReplyToggle({ a }: { a: Account }) {
  const [opts, save] = useOptions(a.id);
  if (!opts) return null;
  return <Toggle on={opts.keywordReply} label="ตอบแชทไลฟ์จริงด้วยกฎเหล่านี้" hint="ตอบหลังสุ่มรอ 0–7 วินาที กฎของเพลย์ลิสต์ที่กำลังเล่นมาก่อนกฎของบัญชี" onChange={(v) => save({ keywordReply: v })} />;
}

export function SessionExtras({ s }: { s: { chatCount: number; repliesSent: number; viewersPeak: number; gmv: string } }) {
  return (
    <>
      <div className="card stat"><span className="muted small">แชทจากผู้ชม</span><b>{s.chatCount}</b></div>
      <div className="card stat"><span className="muted small">ตอบไปแล้ว</span><b>{s.repliesSent}</b></div>
      <div className="card stat"><span className="muted small">คนดูสูงสุด</span><b>{s.viewersPeak}</b></div>
      <div className="card stat"><span className="muted small">ยอดขาย (GMV)</span><b>{s.gmv || '—'}</b></div>
    </>
  );
}

export { formatDate };
