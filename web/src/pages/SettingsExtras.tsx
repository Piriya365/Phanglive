import { useEffect, useState } from 'react';
import { api } from '../api';
import { formatDate } from '../format';
import { Badge, toast, usePoll } from '../ui';
import { Toggle } from './AccountExtras';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

const eventLabels: Record<string, string> = {
  started: 'เริ่มไลฟ์',
  stopped: 'ปิดไลฟ์',
  auto_stopped: 'ปิดเองเมื่อครบเวลา',
  silence_stopped: 'ปิดเพราะเสียงเงียบ',
  errored: 'ไลฟ์ขัดข้อง',
  restart_failed: 'เปิดรอบใหม่ไม่สำเร็จ',
};

export function TelegramCard() {
  const { data, reload } = usePoll(() => api.telegram(), 5000);
  const [token, setToken] = useState('');
  const [chats, setChats] = useState<{ id: string; title: string; type: string }[] | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) toast(ok);
      reload();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
    }
  };
  if (!data) return null;
  return (
    <section className="card">
      <div className="row between"><h3>แจ้งเตือนผ่าน Telegram</h3>{data.configured ? <Badge tone="ok">เชื่อมแล้ว</Badge> : <Badge tone="muted">ยังไม่เชื่อม</Badge>}</div>
      <ol className="small muted" style={{ paddingLeft: 18, margin: '0 0 8px' }}>
        <li>คุยกับ @BotFather ใน Telegram → /newbot → คัดลอก Bot token มาวาง</li>
        <li>ส่งข้อความอะไรก็ได้หาบอท (หรือเพิ่มบอทเข้ากลุ่ม) แล้วกด “หาแชท”</li>
      </ol>
      <div className="row gap">
        <input type="password" value={token} onChange={(e) => setToken(e.target.value)} placeholder={data.botName ? `@${data.botName} (บันทึกแล้ว — วางใหม่เพื่อเปลี่ยน)` : 'Bot token'} autoComplete="off" />
        <button className="btn" disabled={busy || !token.trim()} onClick={() => run(async () => { await api.saveTelegram({ token }); setToken(''); }, 'บันทึก Bot token แล้ว')}>บันทึก</button>
      </div>
      {data.botName ? (
        <div className="row gap wrap" style={{ marginTop: 10 }}>
          <span className="small">ส่งไปที่: <b>{data.chatTitle || data.chatId || '—'}</b></span>
          <button className="btn small" disabled={busy} onClick={() => run(async () => setChats((await api.discoverTelegram()).chats))}>หาแชท</button>
          <button className="btn small" disabled={busy || !data.configured} onClick={() => run(() => api.testTelegram(), 'ส่งข้อความทดสอบแล้ว')}>ส่งทดสอบ</button>
          <button className="btn small ghost danger-text" disabled={busy} onClick={() => run(() => api.saveTelegram({ unlink: true }), 'ยกเลิกการเชื่อมแล้ว')}>ยกเลิกการเชื่อม</button>
        </div>
      ) : null}
      {chats ? (
        <div className="rule-list" style={{ marginTop: 8 }}>
          {chats.length === 0 ? <p className="muted small">ยังไม่พบแชท — ส่งข้อความหาบอทก่อน แล้วกดหาแชทอีกครั้ง</p> : null}
          {chats.map((c) => (
            <button key={c.id} className="pl-row" onClick={() => run(async () => { await api.saveTelegram({ chatId: c.id, chatTitle: c.title }); setChats(null); }, `จะแจ้งเตือนไปที่ ${c.title}`)}>
              <b>{c.title || c.id}</b> <span className="muted small">{c.type}</span>
            </button>
          ))}
        </div>
      ) : null}
      <div className="row gap wrap" style={{ marginTop: 10 }}>
        {Object.keys(eventLabels).map((k) => (
          <Toggle key={k} on={data.events[k] !== false} label={eventLabels[k]} onChange={(v) => run(() => api.saveTelegram({ events: { ...data.events, [k]: v } }))} />
        ))}
      </div>
    </section>
  );
}

export function AICard() {
  const { data, reload } = usePoll(() => api.ai(), 5000);
  const [base, setBase] = useState('');
  const [model, setModel] = useState('');
  const [key, setKey] = useState('');
  useEffect(() => {
    if (data) {
      setBase(data.baseUrl);
      setModel(data.model);
    }
  }, [data?.baseUrl, data?.model]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!data) return null;
  return (
    <section className="card">
      <div className="row between"><h3>การเชื่อมต่อ AI (ตอบแชท)</h3>{data.hasKey ? <Badge tone="ok">มี API key</Badge> : <Badge tone="muted">ยังไม่มี key</Badge>}</div>
      <p className="muted small">ใช้บริการที่รองรับรูปแบบ OpenAI (OpenAI, OpenRouter ฯลฯ) — key เข้ารหัสเก็บในเครื่องนี้ ค่าใช้จ่ายคิดกับบัญชีของคุณเอง</p>
      <label className="field"><span>ที่อยู่บริการ</span><input className="mono" value={base} onChange={(e) => setBase(e.target.value)} placeholder="https://api.openai.com/v1" /></label>
      <label className="field"><span>โมเดล</span><input className="mono" value={model} onChange={(e) => setModel(e.target.value)} placeholder="gpt-4.1-mini" /></label>
      <label className="field"><span>API key</span><input type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={data.hasKey ? 'บันทึกแล้ว — วางใหม่เพื่อเปลี่ยน' : 'sk-…'} autoComplete="off" /></label>
      <div className="row end">
        <button className="btn primary" onClick={async () => {
          try {
            const patch: Record<string, string> = { baseUrl: base, model };
            if (key.trim()) patch.key = key.trim();
            await api.saveAI(patch);
            setKey('');
            toast('บันทึกการเชื่อมต่อ AI แล้ว');
            reload();
          } catch (e) {
            toast(errMsg(e), 'error');
          }
        }}>บันทึก</button>
      </div>
    </section>
  );
}

const actionLabel: Record<string, string> = {
  'account.create': 'สร้างบัญชี', 'account.update': 'แก้บัญชี', 'account.delete': 'ลบบัญชี', 'account.options': 'แก้ตัวเลือกบัญชี',
  'tiktok.cookie.set': 'เชื่อม TikTok', 'tiktok.cookie.clear': 'ลบ cookie', 'live.start': 'เริ่มไลฟ์', 'live.stop': 'ปิดไลฟ์',
  'playlist.create': 'สร้างเพลย์ลิสต์', 'playlist.delete': 'ลบเพลย์ลิสต์', 'products.import': 'นำเข้าสินค้า', 'overlay.set': 'ตั้งภาพซ้อน',
  'video.prepare': 'เตรียมคลิป', 'telegram.update': 'ตั้งค่า Telegram', 'telegram.unlink': 'ยกเลิก Telegram', 'ai.update': 'ตั้งค่า AI',
};

export function AuditCard() {
  const { data } = usePoll(() => api.audit(), 5000);
  return (
    <section className="card">
      <div className="row between">
        <h3>บันทึกการใช้งาน</h3>
        <a className="btn small" href="/api/diagnostics.zip" download>ส่งออกข้อมูลวินิจฉัย (.zip)</a>
      </div>
      <p className="muted small">ไฟล์วินิจฉัยมีประวัติไลฟ์ ขั้นตอน และบันทึกนี้ — ไม่มี cookie, Stream key หรือ API key</p>
      <div className="stage-log" style={{ maxHeight: 300 }}>
        {data?.map((x, i) => (
          <li key={i}><span className="mono muted">{formatDate(x.at)}</span><span><b>{actionLabel[x.action] ?? x.action}</b> {x.detail}</span></li>
        ))}
        {data?.length === 0 ? <p className="muted small">ยังไม่มีรายการ</p> : null}
      </div>
    </section>
  );
}
