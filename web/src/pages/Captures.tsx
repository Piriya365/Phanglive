import { useState } from 'react';
import { desktop, type CaptureLiveStatus, type CaptureSettings, type CaptureState } from '../api';
import { errMsg, onlyHelper, useData, type Channel } from '../data';
import { Notice, Pills, toast, usePoll } from '../ui';
import { Toggle } from './AccountExtras';
import { PickChannels } from './Comments';

const EVERY = [{ key: '15', label: '15 วินาที' }, { key: '30', label: '30 วินาที' }, { key: '60', label: '1 นาที' }, { key: '300', label: '5 นาที' }];
const KEEP = [{ key: '7', label: '7 วัน' }, { key: '30', label: '30 วัน' }, { key: '90', label: '90 วัน' }, { key: '0', label: 'ไม่ลบเอง' }];
const num = (n: number) => n.toLocaleString('th-TH');
const name = (list: typeof EVERY, v: number) => list.find((x) => x.key === String(v))?.label ?? '';

export async function openShots(handle: string) {
  const e = await desktop()!.openCaptures!(handle);
  if (e) toast(e, 'error');
}

/** One line about what is set, for the setup menu and for choosing channels to copy to. */
export function shotSummary(s: CaptureState): string {
  return s.enabled ? `ทุก ${name(EVERY, s.everySeconds)} · ${s.keepDays ? `เก็บ ${s.keepDays} วัน` : 'ไม่ลบเอง'}` : 'ไม่ถ่าย';
}

/** Snapshots of one channel's lives: on/off, how often, how long to keep them, where. A section of the channel's setup. */
export function ShotsSetup({ c }: { c: Channel }) {
  const d = useData();
  const b = desktop()!;
  const [copying, setCopying] = useState(false);
  const here = usePoll(async () => (c.handle ? await b.stored?.(c.handle) : null) ?? null, 2000, [c.handle]).data;
  const there = usePoll(async () => (c.handle && d.cloud?.enabled ? await b.stored?.(c.handle, true) : null) ?? null, 5000, [c.handle, d.cloud?.enabled]).data;
  if (!c.handle) return <Notice action={<a className="btn" href={`#/channel/${c.id}/setup`}>ใส่ชื่อ @</a>}>ใส่ชื่อ @ ของช่องก่อน จึงจะตั้งค่าการถ่ายภาพได้</Notice>;
  const s = d.shotSet?.(c.handle);
  if (!s) return <p className="muted">กำลังโหลด…</p>;
  const { cloud } = d;
  const live = d.shots.find((l) => l.handle.toLowerCase() === c.handle.toLowerCase());
  const save = (patch: Partial<CaptureSettings>, ok: string) => d.saveShots([c.handle], patch, ok);
  const appFolder = () => save({ customFolder: null }, 'กลับไปเก็บที่โฟลเดอร์ของแอปแล้ว');
  const pick = async () => {
    try {
      const r = await b.pickCaptureFolder!(c.handle);
      await d.reloadShots();
      if (r.error) toast(r.error, 'error');
      else if (!r.cancelled) toast('ภาพใหม่ของช่องนี้จะเก็บที่โฟลเดอร์นี้ (ภาพเดิมยังอยู่ที่เดิม)');
    } catch (e) { toast(errMsg(e), 'error'); }
  };
  const openSettings = async () => {
    const ok = await b.openPrivacySettings?.();
    if (!ok) toast('เปิดหน้าตั้งค่าไม่ได้ ไปที่ System Settings → Privacy & Security → Files and Folders', 'error');
  };
  const others = d.channels.filter((x) => x.id !== c.id && x.handle && !onlyHelper(x, d));
  return (
    <div className="col gap">
      <section className="card">
        <Toggle on={s.enabled} label="ถ่ายภาพหน้าไลฟ์อัตโนมัติ" hint="เก็บจำนวนคนดูและคอมเมนต์ ณ ตอนนั้น ทุกครั้งที่ช่องนี้ไลฟ์"
          onChange={(v) => save({ enabled: v }, v ? `เปิดการถ่ายภาพของ ${c.name} แล้ว` : `ปิดการถ่ายภาพของ ${c.name} แล้ว`)} />
        {s.enabled ? <ShotStatus l={live} joined={c.joined} /> : null}
        <div className="row wrap" style={{ gap: 28, margin: '18px 0 0' }}>
          <div className="field" style={{ margin: 0 }}>
            <span>ถ่ายทุก</span>
            <Pills label="ถ่ายทุก" items={EVERY} value={String(s.everySeconds)} disabled={!s.enabled} onPick={(k) => save({ everySeconds: Number(k) }, 'บันทึกแล้ว')} />
          </div>
          <div className="field" style={{ margin: 0 }}>
            <span>เก็บภาพไว้</span>
            <Pills label="เก็บภาพไว้" items={KEEP} value={String(s.keepDays)} onPick={(k) => save({ keepDays: Number(k) }, k === '0' ? 'บันทึกแล้ว ไม่ลบภาพเอง' : `บันทึกแล้ว ภาพของช่องนี้ที่เก่ากว่า ${k} วันจะถูกลบ`)} />
          </div>
        </div>
        <p className="muted small" style={{ margin: '16px 0 0' }}>ภาพละไม่ถึง 1 MB · ไลฟ์ 2 ชม. ที่ถ่ายทุก {name(EVERY, s.everySeconds)} ≈ {Math.round(7200 / s.everySeconds).toLocaleString('th-TH')} ภาพ · จอคอมต้องไม่ล็อกหรือดับ ภาพวิดีโอถึงจะติด</p>
      </section>

      <section className="card">
        <h3>ที่เก็บภาพ</h3>
        {cloud?.enabled ? (
          <>
            <p className="muted small" style={{ margin: '-6px 0 8px' }}>ภาพและคอมเมนต์ (ชื่อ, @ไอดี, ข้อความ, เวลา) ถูกส่งไปเก็บที่เซิร์ฟเวอร์ของผู้พัฒนาผังไลฟ์เสมอ ภาพบนเซิร์ฟเวอร์เก็บไว้ 90 วัน</p>
            <p className="small capture-sent">
              {cloud.error
                ? <><span className="dot warn" /> ยังส่งไม่ได้: {cloud.error} · รอส่ง {cloud.pending} รายการ (ส่งต่อเองเมื่อเชื่อมต่อได้)</>
                : <><span className={`dot ${cloud.lastSentAt ? 'ok' : 'muted'}`} /> {there ? `ตอนนี้บนเซิร์ฟเวอร์มีของช่องนี้ ${num(there.snapshots)} ภาพ ${num(there.comments ?? 0)} คอมเมนต์ (ที่เครื่องนี้ส่ง)` : 'ยังไม่รู้จำนวนบนเซิร์ฟเวอร์'}{cloud.lastSentAt ? ` · ส่งล่าสุด ${cloud.lastSentAt}` : ''}{cloud.pending ? ` · รอส่ง ${cloud.pending}` : ''}</>}
            </p>
            <Toggle on={s.keepLocal} label="เก็บสำเนาภาพไว้ในเครื่องนี้ด้วย" hint="ปิดไว้: ภาพอยู่ในเครื่องแค่จนกว่าจะส่งขึ้นเซิร์ฟเวอร์สำเร็จ แล้วลบออก"
              onChange={(v) => save({ keepLocal: v }, v ? 'ภาพใหม่ของช่องนี้จะเก็บในเครื่องด้วย' : 'ภาพใหม่ของช่องนี้จะเก็บบนเซิร์ฟเวอร์อย่างเดียว')} />
          </>
        ) : null}
        <div className="field" style={{ marginTop: 16, marginBottom: 0, opacity: cloud?.enabled && !s.keepLocal ? 0.5 : 1 }}>
          <span>โฟลเดอร์ในเครื่อง</span>
          <code className="small" style={{ wordBreak: 'break-all' }} title={s.folder}>{s.folder}</code>
          <span className="muted small" style={{ fontWeight: 400 }}>{s.customFolder ? 'โฟลเดอร์ที่คุณเลือก' : 'โฟลเดอร์ของแอป'} · ภาพของช่องนี้อยู่ในโฟลเดอร์ย่อย @{c.handle} แยกตามวัน{here ? ` · ตอนนี้มี ${num(here.snapshots)} ภาพ` : ''}</span>
        </div>
        <div className="row gap wrap" style={{ marginTop: 12, alignItems: 'center' }}>
          {b.openCaptures ? <button className="btn" onClick={async () => { const e = await b.openCaptures!(c.handle); if (e) toast(e, 'error'); }}>เปิดโฟลเดอร์ภาพ</button> : null}
          {b.pickCaptureFolder ? <button className="btn" onClick={pick}>เปลี่ยนโฟลเดอร์…</button> : null}
          {s.customFolder ? <button className="btn" onClick={appFolder}>ใช้โฟลเดอร์ของแอป</button> : null}
        </div>
        {live?.problem === 'permission' ? (
          <div className="capture-alert">
            <b>macOS ไม่อนุญาตให้บันทึกลงโฟลเดอร์ที่เลือก</b>
            <span>ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน (ไม่มีภาพหาย) ถ้าจะใช้โฟลเดอร์เดิม: เปิดสวิตช์ของ ผังไลฟ์ ในหน้าตั้งค่า</span>
            <div className="row gap wrap">
              {d.canOpenPrivacy ? <button className="btn small fill" onClick={openSettings}>เปิดหน้าตั้งค่าสิทธิ์</button> : null}
              <button className="btn small" onClick={appFolder}>ใช้โฟลเดอร์ของแอป</button>
            </div>
          </div>
        ) : live?.problem === 'missing' ? (
          <div className="capture-alert">
            <b>ไม่พบโฟลเดอร์ที่เลือก</b>
            <span>อาจถอดไดรฟ์ออกอยู่ ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน เสียบไดรฟ์กลับแล้วจะใช้โฟลเดอร์เดิมเอง</span>
          </div>
        ) : null}
      </section>

      {others.length ? <div><button className="btn" onClick={() => setCopying(true)}>ใช้การตั้งค่านี้กับช่องอื่น</button></div> : null}
      {copying ? (
        <PickChannels title="ใช้การตั้งค่าถ่ายภาพนี้กับช่องไหนบ้าง" channels={others} onClose={() => setCopying(false)}
          line={(x) => { const o = d.shotSet?.(x.handle); return o ? `${shotSummary(o)} · จะถูกแทนที่` : ''; }}
          note={`รวมโฟลเดอร์และสวิตช์เปิดปิด หลังจากนี้แต่ละช่องแก้แยกกันได้${s.keepDays ? ` ภาพของช่องที่เลือกที่เก่ากว่า ${s.keepDays} วันจะถูกลบ` : ''}`}
          onCopy={async (ids) => {
            const to = others.filter((x) => ids.includes(x.id)).map((x) => x.handle);
            if (await d.saveShots(to, { like: c.handle }, `ใช้การตั้งค่านี้กับอีก ${to.length} ช่องแล้ว`)) setCopying(false);
          }} />
      ) : null}
    </div>
  );
}

/** How the snapshots of this channel are going now. */
function ShotStatus({ l, joined }: { l?: CaptureLiveStatus; joined: boolean }) {
  const bad = l?.problem === 'elsewhere' || l?.problem === 'snapshot' || l?.problem === 'write';
  return (
    <div className="capture-live" style={{ marginTop: 10 }}>
      <span className={`dot ${bad ? 'warn' : l && !l.waiting && l.count > 0 ? 'ok' : 'muted'}`} />
      <span className="muted small">
        {!l ? (joined ? 'ยังไม่ได้ถ่าย จะเริ่มเมื่อช่องไลฟ์และผู้ช่วยเข้าห้องได้' : 'เปิด “เข้าไลฟ์เองเมื่อช่องขึ้น” ด้านบนก่อน จึงจะถ่ายได้')
          : l.problem === 'elsewhere' ? `TikTok พาหน้าไลฟ์ไปที่อื่น (${l.error ?? ''}) · หยุดถ่ายภาพ เก็บคอมเมนต์ และตอบ จนกว่าจะกลับมาที่ @${l.handle} · กำลังพากลับ`
          : l.waiting ? `รอช่องเริ่มไลฟ์ (ยังไม่ถ่าย)${l.count > 0 ? ` · ถ่ายไปแล้ว ${l.count} ภาพ ล่าสุด ${l.lastAt}` : ''}`
          : l.problem === 'snapshot' || l.problem === 'write' ? `ถ่ายไม่ได้: ${l.error ?? ''}`
          : l.count > 0 ? `ถ่ายล่าสุด ${l.lastAt} · รอบนี้ถ่ายไป ${l.count} ภาพ${l.video === false ? ' · ไม่มีภาพวิดีโอ (ไลฟ์ยังไม่เริ่ม หรือจอคอมล็อก/ดับอยู่)' : ''}${l.fallback ? ' · เก็บในโฟลเดอร์ของแอป' : ''}`
          : 'รอถ่ายภาพแรก…'}
      </span>
    </div>
  );
}
