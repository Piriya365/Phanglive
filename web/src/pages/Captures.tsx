import { useEffect, useState } from 'react';
import { desktop, type CaptureLiveStatus, type CaptureSettings, type CaptureState, type CloudStatus } from '../api';
import { errMsg } from '../data';
import { Pills, toast } from '../ui';
import { Toggle } from './AccountExtras';

const EVERY = [{ key: '15', label: '15 วินาที' }, { key: '30', label: '30 วินาที' }, { key: '60', label: '1 นาที' }, { key: '300', label: '5 นาที' }];
const KEEP = [{ key: '7', label: '7 วัน' }, { key: '30', label: '30 วัน' }, { key: '90', label: '90 วัน' }, { key: '0', label: 'ไม่ลบเอง' }];

// Live snapshots (desktop app only): on/off, how often, how long to keep them, where.
export function CaptureCard() {
  const d = desktop();
  const [s, setS] = useState<CaptureState | null>(null);
  const [lives, setLives] = useState<CaptureLiveStatus[]>([]);
  const [canSettings, setCanSettings] = useState(false);
  const [cloud, setCloud] = useState<CloudStatus | null>(null);
  useEffect(() => {
    d?.captureSettings?.().then(setS).catch(() => {});
  }, [d]);
  useEffect(() => {
    if (!d?.captureStatus) return;
    let alive = true;
    const read = () => d.captureStatus!().then((r) => { if (alive) { setLives(r.lives); setCanSettings(r.canOpenSettings); setCloud(r.cloud ?? null); } }).catch(() => {});
    read();
    const t = setInterval(read, 5000);
    return () => { alive = false; clearInterval(t); };
  }, [d]);
  if (!d?.captureSettings || !s) return null;
  const openSettings = async () => {
    const ok = await d.openPrivacySettings?.();
    if (!ok) toast('เปิดหน้าตั้งค่าไม่ได้ ไปที่ System Settings → Privacy & Security → Files and Folders', 'error');
  };
  const denied = lives.some((l) => l.problem === 'permission');
  const missing = lives.some((l) => l.problem === 'missing');
  const save = async (patch: Partial<CaptureSettings>, ok: string) => {
    try { setS(await d.captureSettings!(patch)); toast(ok); } catch (e) { toast(errMsg(e), 'error'); }
  };
  const pick = async () => {
    try {
      const r = await d.pickCaptureFolder!();
      setS(r);
      if (r.error) toast(r.error, 'error');
      else if (!r.cancelled) toast('ภาพใหม่จะเก็บที่โฟลเดอร์นี้ (ภาพเดิมยังอยู่ที่เดิม)');
    } catch (e) { toast(errMsg(e), 'error'); }
  };
  return (
    <section className="card">
      <h3>ถ่ายภาพหน้าไลฟ์</h3>
      <Toggle on={s.enabled} label="ถ่ายภาพหน้าไลฟ์อัตโนมัติ" hint="เก็บจำนวนคนดูและคอมเมนต์ ณ ตอนนั้น ของทุกไลฟ์ที่ผู้ช่วยเข้าอยู่"
        onChange={(v) => save({ enabled: v }, v ? 'เปิดการถ่ายภาพแล้ว' : 'ปิดการถ่ายภาพแล้ว')} />
      <div className="row wrap" style={{ gap: 28, margin: '14px 0' }}>
        <div className="field" style={{ margin: 0 }}>
          <span>ถ่ายทุก</span>
          <Pills label="ถ่ายทุก" items={EVERY} value={String(s.everySeconds)} disabled={!s.enabled} onPick={(k) => save({ everySeconds: Number(k) }, 'บันทึกแล้ว')} />
        </div>
        <div className="field" style={{ margin: 0 }}>
          <span>เก็บภาพไว้</span>
          <Pills label="เก็บภาพไว้" items={KEEP} value={String(s.keepDays)} onPick={(k) => save({ keepDays: Number(k) }, k === '0' ? 'บันทึกแล้ว — ไม่ลบภาพเอง' : `บันทึกแล้ว — ภาพที่เก่ากว่า ${k} วันจะถูกลบ`)} />
        </div>
      </div>
      {cloud?.enabled ? (
        <div className="capture-cloud">
          <b>ส่งขึ้นเซิร์ฟเวอร์</b>
          <span className="muted small">ภาพหน้าไลฟ์และคอมเมนต์ (ชื่อ, @ไอดี, ข้อความ, เวลา) ของทุกช่องถูกส่งไปเก็บที่เซิร์ฟเวอร์ของผู้พัฒนาผังไลฟ์เสมอ ภาพบนเซิร์ฟเวอร์เก็บไว้ 90 วัน</span>
          <span className="small">
            {cloud.error
              ? <><span className="dot warn" /> ยังส่งไม่ได้: {cloud.error} · รอส่ง {cloud.pending} รายการ (ส่งต่อเองเมื่อเชื่อมต่อได้)</>
              : <><span className={`dot ${cloud.lastSentAt ? 'ok' : 'muted'}`} /> {cloud.lastSentAt ? `ส่งล่าสุด ${cloud.lastSentAt}` : 'ยังไม่มีอะไรต้องส่ง'} · ส่งแล้ว {cloud.sentSnapshots} ภาพ · {cloud.sentComments} คอมเมนต์{cloud.pending ? ` · รอส่ง ${cloud.pending}` : ''}</>}
          </span>
          <Toggle on={s.keepLocal} label="เก็บสำเนาภาพไว้ในเครื่องนี้ด้วย" hint="ปิดไว้: ภาพอยู่ในเครื่องแค่จนกว่าจะส่งขึ้นเซิร์ฟเวอร์สำเร็จ แล้วลบออก"
            onChange={(v) => save({ keepLocal: v }, v ? 'ภาพใหม่จะเก็บในเครื่องด้วย' : 'ภาพใหม่จะเก็บบนเซิร์ฟเวอร์อย่างเดียว')} />
        </div>
      ) : null}
      <div className="field" style={{ marginTop: 8, marginBottom: 0, opacity: cloud?.enabled && !s.keepLocal ? 0.5 : 1 }}>
        <span>เก็บภาพที่</span>
        <code className="small" style={{ wordBreak: 'break-all' }} title={s.folder}>{s.folder}</code>
        <span className="muted small">{s.customFolder ? 'โฟลเดอร์ที่คุณเลือก' : 'โฟลเดอร์ของแอป'} · แยกโฟลเดอร์ตามช่อง (@ไอดี) และวันที่</span>
      </div>
      <div className="row gap wrap" style={{ marginTop: 8, alignItems: 'center' }}>
        {d.openCaptures ? <button className="btn small" onClick={async () => { const e = await d.openCaptures!(''); if (e) toast(e, 'error'); }}>เปิดโฟลเดอร์ภาพ</button> : null}
        {d.pickCaptureFolder ? <button className="btn small" onClick={pick}>เปลี่ยนโฟลเดอร์…</button> : null}
        {s.customFolder ? <button className="btn small" onClick={() => save({ customFolder: null }, 'กลับไปเก็บที่โฟลเดอร์ของแอปแล้ว')}>ใช้โฟลเดอร์ของแอป</button> : null}
      </div>
      {denied ? (
        <div className="capture-alert">
          <b>macOS ไม่อนุญาตให้บันทึกลงโฟลเดอร์ที่เลือก</b>
          <span>ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน (ไม่มีภาพหาย) ถ้าจะใช้โฟลเดอร์เดิม: เปิดสวิตช์ของ ผังไลฟ์ ในหน้าตั้งค่า</span>
          <div className="row gap wrap">
            {canSettings ? <button className="btn small fill" onClick={openSettings}>เปิดหน้าตั้งค่าสิทธิ์</button> : null}
            <button className="btn small" onClick={() => save({ customFolder: null }, 'กลับไปเก็บที่โฟลเดอร์ของแอปแล้ว')}>ใช้โฟลเดอร์ของแอป</button>
          </div>
        </div>
      ) : missing ? (
        <div className="capture-alert">
          <b>ไม่พบโฟลเดอร์ที่เลือก</b>
          <span>อาจถอดไดรฟ์ออกอยู่ ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน เสียบไดรฟ์กลับแล้วจะใช้โฟลเดอร์เดิมเอง</span>
        </div>
      ) : null}
      {s.enabled ? (
        <div className="capture-lives">
          {lives.length === 0 ? (
            <span className="muted small">ยังไม่มีไลฟ์ที่กำลังถ่าย: จะเริ่มเมื่อช่องไลฟ์และผู้ช่วยเข้าห้องได้</span>
          ) : lives.map((l) => (
            <div key={l.sessionId} className="capture-live">
              <span className={`dot ${l.problem === 'elsewhere' || l.problem === 'snapshot' || l.problem === 'write' ? 'warn' : l.waiting ? 'muted' : l.count > 0 ? 'ok' : 'muted'}`} />
              <span className="capture-handle">@{l.handle || 'ไลฟ์'}</span>
              <span className="muted small">
                {l.problem === 'elsewhere'
                  ? `TikTok พาหน้าไลฟ์ไปที่อื่น (${l.error ?? ''}) · หยุดถ่ายภาพ เก็บคอมเมนต์ และตอบ จนกว่าจะกลับมาที่ @${l.handle} · กำลังพากลับ`
                  : l.waiting
                  ? `รอช่องเริ่มไลฟ์ (ยังไม่ถ่าย)${l.count > 0 ? ` · ถ่ายไปแล้ว ${l.count} ภาพ ล่าสุด ${l.lastAt}` : ''}`
                  : l.problem === 'snapshot' || l.problem === 'write'
                  ? `ถ่ายไม่ได้: ${l.error ?? ''}`
                  : l.count > 0
                    ? `ถ่ายล่าสุด ${l.lastAt} · ${l.count} ภาพ${l.video === false ? ' · ไม่มีภาพวิดีโอ (ไลฟ์ยังไม่เริ่ม หรือจอคอมล็อก/ดับอยู่)' : ''}${l.fallback ? ' · เก็บในโฟลเดอร์ของแอป' : ''}`
                    : 'รอถ่ายภาพแรก…'}
              </span>
            </div>
          ))}
        </div>
      ) : null}
      <p className="muted small" style={{ margin: '6px 0 0' }}>ภาพละไม่ถึง 1 MB · ไลฟ์ 2 ชม. ที่ถ่ายทุก 30 วินาที ≈ 240 ภาพ · จอคอมต้องไม่ล็อกหรือดับ ภาพวิดีโอถึงจะติด</p>
    </section>
  );
}
