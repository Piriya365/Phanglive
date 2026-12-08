import { useEffect, useRef, useState } from 'react';
import { api, desktop, type Account, type AccountOptions, type Product } from '../api';
import { formatDate } from '../format';
import { Badge, Empty, Icon, toast, usePoll } from '../ui';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Load + save one account's options; returns [options, save]. */
export function useOptions(accountId: string) {
  const { data, reload } = usePoll(() => api.options(accountId), 0, [accountId]);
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
    <label className="switch-row toggle-line">
      <input type="checkbox" checked={on} onChange={(e) => onChange(e.target.checked)} />
      <span>
        <b>{label}</b>
        {hint ? <span className="muted small block">{hint}</span> : null}
      </span>
    </label>
  );
}

// ---------- live room panel (chat, viewers, sales, pins) ----------

const statusLabel: Record<string, string> = {
  queued: 'รอส่ง',
  sent: 'ส่งแล้ว',
  failed: 'ส่งไม่สำเร็จ',
  answered: 'ตอบแล้ว',
  skipped: 'ข้าม',
  'ai-queued': 'รอ AI',
};

export function LiveRoomPanel({ a, sessionId }: { a: Account; sessionId: string }) {
  const { data: room } = usePoll(() => api.room(sessionId), 1500, [sessionId]);
  const [opts, save] = useOptions(a.id);
  const products = usePoll(() => api.products(a.id), 0, [a.id]);
  const [text, setText] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);

  useEffect(() => {
    const el = list.current;
    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  }, [room?.chat.length]);

  if (!room) return null;
  const keeperOk = room.keeperSeen && Date.now() - new Date(room.keeperSeen).getTime() < 15000;
  const send = async () => {
    if (!text.trim()) return;
    try {
      await api.roomReply(sessionId, text);
      setText('');
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  const pin = async (p: Product, op: 'pin' | 'unpin') => {
    try {
      await api.roomPin(sessionId, p.productId, op);
      toast(op === 'pin' ? `สั่งปักหมุด ${p.title}` : `สั่งเลิกปัก ${p.title}`, 'info');
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };

  return (
    <section className="card room">
      <div className="room-stats">
        <div><span className="muted small">คนดูตอนนี้</span><b>{room.viewers.toLocaleString('th-TH')}</b></div>
        <div><span className="muted small">สูงสุด</span><b>{room.peakViewers.toLocaleString('th-TH')}</b></div>
        <div><span className="muted small">ยอดขาย (GMV)</span><b>{room.gmvText || '—'}</b></div>
        <div><span className="muted small">แชท / ตอบแล้ว</span><b>{room.chatCount} / {room.repliesSent}</b></div>
      </div>
      <div className="row gap wrap small" style={{ margin: '8px 0' }}>
        {!a.hasCookie ? (
          <Badge tone="warn">{room.replyVia ? 'บัญชีนี้ยังไม่ได้เชื่อม TikTok — ปักหมุด/ยอดขายใช้ไม่ได้' : 'ยังไม่ได้เชื่อม TikTok — อ่านแชท/ตอบ/ปักหมุดไม่ได้'}</Badge>
        ) : keeperOk ? (
          <Badge tone="ok">ตัวช่วยไลฟ์ทำงาน</Badge>
        ) : (
          <Badge tone="warn">กำลังเปิดตัวช่วยไลฟ์…</Badge>
        )}
        {room.roomId ? <span className="muted">ห้อง {room.roomId}</span> : <span className="muted">ยังไม่พบห้องไลฟ์บน TikTok</span>}
        {room.replyVia ? (
          room.hubNote ? <Badge tone="warn">{room.hubNote}</Badge>
          : room.hubSeen && Date.now() - new Date(room.hubSeen).getTime() < 30000 ? <Badge tone="ok">ตอบคอมเมนต์ด้วยบัญชีกลาง {room.replyVia}</Badge>
          : <Badge tone="info">บัญชีกลาง {room.replyVia} กำลังเข้าห้อง…</Badge>
        ) : null}
        {room.repliesFailed ? <Badge tone="error">ส่งไม่สำเร็จ {room.repliesFailed}</Badge> : null}
        {room.aiStatus ? <span className="muted">AI: {room.aiStatus}</span> : null}
      </div>
      {opts ? (
        <div className="row gap wrap">
          <Toggle on={opts.keywordReply} label="ตอบด้วยคำค้น" onChange={(v) => save({ keywordReply: v }, '')} />
          <Toggle on={opts.aiReply} label="ตอบด้วย AI" onChange={(v) => save({ aiReply: v }, '')} />
          <Toggle on={opts.autoPin} label="ปักหมุดตามผัง" onChange={(v) => save({ autoPin: v }, '')} />
        </div>
      ) : null}

      <div className="room-grid">
        <div>
          <div
            className="chat-list"
            ref={list}
            onScroll={(e) => {
              const el = e.currentTarget;
              atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
            }}
          >
            {room.chat.length === 0 ? <p className="muted small pad">ยังไม่มีแชท — ข้อความจากผู้ชมจะขึ้นที่นี่เมื่อตัวช่วยไลฟ์เชื่อมห้องได้</p> : null}
            {room.chat.map((m) => (
              <div key={m.id} className={`chat-line ${m.kind}`}>
                <span className="chat-user">{m.kind === 'reply' ? `ร้าน${m.source === 'ai' ? ' (AI)' : m.source === 'keyword' ? ' (คำค้น)' : m.source === 'script' ? ' (สคริป)' : m.source === 'promo' ? ' (ประกาศ)' : ''}${room.replyVia ? ' · ' + room.replyVia : ''}` : m.user}</span>
                <span className="chat-text">{m.text}</span>
                {m.status ? <span className={`chat-st st-${m.status}`} title={m.note}>{statusLabel[m.status] ?? m.status}{m.note && m.status !== 'failed' ? ` · ${m.note}` : ''}</span> : null}
              </div>
            ))}
          </div>
          <div className="row gap" style={{ marginTop: 8 }}>
            <input value={text} maxLength={150} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && send()} placeholder="พิมพ์ตอบในแชทไลฟ์ (ไม่เกิน 150 ตัว)" />
            <button className="btn primary" disabled={!text.trim()} onClick={send}>ส่ง</button>
          </div>
        </div>
        <div>
          <div className="row between"><b className="small">สินค้าในตะกร้า</b>{room.pinned ? <Badge tone="info">ปักอยู่: {products.data?.find((p) => p.productId === room.pinned)?.title ?? room.pinned}</Badge> : null}</div>
          <div className="prod-list">
            {(products.data ?? []).map((p) => (
              <div key={p.productId} className={`prod ${room.pinned === p.productId ? 'on' : ''}`}>
                {p.image ? <img src={p.image} alt="" /> : <div className="prod-ph">{Icon.pin}</div>}
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div className="truncate small"><b>{p.title || p.productId}</b></div>
                  <div className="muted small">{p.price}</div>
                </div>
                {room.pinned === p.productId ? (
                  <button className="btn small" onClick={() => pin(p, 'unpin')}>เลิกปัก</button>
                ) : (
                  <button className="btn small" onClick={() => pin(p, 'pin')}>{Icon.pin} ปัก</button>
                )}
              </div>
            ))}
            {products.data?.length === 0 ? <p className="muted small">ยังไม่มีสินค้า — นำเข้าที่แท็บ “สินค้า”</p> : null}
          </div>
        </div>
      </div>
    </section>
  );
}

// ---------- products ----------

export function ProductsTab({ a }: { a: Account }) {
  const { data, reload } = usePoll(() => api.products(a.id), 0, [a.id]);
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
        {!a.hasCookie ? <p className="error-text small">เชื่อมต่อ TikTok ในแท็บ “เชื่อมต่อ TikTok” ก่อน</p> : null}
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
  const ai = usePoll(() => api.ai(), 0);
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
        <p className="muted small" style={{ marginTop: 12 }}>AI รู้จักสินค้าในแท็บ “สินค้า” และสินค้าที่ปักอยู่ คำตอบส่งผ่านแชทไลฟ์ของบัญชีนี้</p>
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
          <div className="seg">{positions.map((p) => <button key={p.key} className={ov.pos === p.key ? 'on' : ''} onClick={() => save({ overlay: { ...ov, pos: p.key } }, '')}>{p.label}</button>)}</div>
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
          ) : <span className="muted small">ยังไม่มีภาพซ้อน</span>}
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
