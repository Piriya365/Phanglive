import { useEffect, useState } from 'react';
import { api, desktop } from '../api';
import { accountTitle, errMsg, useData } from '../data';
import { Badge, Icon, Notice, Select, Switch, toast, usePoll } from '../ui';
import { Sections } from './Channel';
import { AICard, AuditCard, TelegramCard } from './SettingsExtras';

const ITEMS = [
  { key: 'helper', label: 'บัญชีของผู้ช่วย' },
  { key: 'telegram', label: 'แจ้งเตือนทาง Telegram' },
  { key: 'ai', label: 'AI ตอบแชท' },
  { key: 'look', label: 'หน้าตาแอป' },
  { key: 'system', label: 'ระบบและข้อมูล' },
  { key: 'about', label: 'แอปทำอะไรได้บ้าง' },
];

export function SettingsPage({ section, festive, reload }: { section: string; festive?: boolean; reload: () => Promise<void> }) {
  const on = ITEMS.some((i) => i.key === section) ? section : 'helper';
  return (
    <div className="page">
      <header className="page-head"><h1>ตั้งค่า</h1></header>
      <Sections items={ITEMS} value={on} href={(k) => `#/settings/${k}`}>
        {on === 'helper' ? <HelperCard /> : on === 'telegram' ? <TelegramCard /> : on === 'ai' ? <AICard /> : on === 'look' ? <LookCard festive={festive ?? true} reload={reload} /> : on === 'system' ? <SystemCards /> : <About />}
      </Sections>
    </div>
  );
}

/** The TikTok account the assistant joins lives with. */
function HelperCard() {
  const { hub, accounts, helper, signedIn, busy, save, signIn } = useData();
  const usable = accounts.filter((a) => a.hasCookie || a.id === hub.accountId);
  return (
    <section className="card">
      <h3>บัญชีของผู้ช่วย</h3>
      <p className="muted" style={{ marginTop: -6 }}>บัญชี TikTok ที่เข้าไปในไลฟ์แทนคุณในฐานะผู้ชม ใช้บัญชีเดียวกับทุกช่อง ไม่ต้องใช้ API key หรือ Stream key</p>
      {helper && !signedIn ? <Notice>{helper.hasCookie ? 'บัญชีนี้หลุดจากระบบ TikTok แล้ว เข้าสู่ระบบใหม่ก่อน ผู้ช่วยจึงจะเข้าไลฟ์ได้' : 'บัญชีนี้ยังไม่ได้เข้าสู่ระบบ TikTok'}</Notice> : null}
      {usable.length ? (
        <div className="field"><span>เข้าไลฟ์ด้วย</span>
          <Select label="เข้าไลฟ์ด้วย" value={hub.accountId} disabled={busy} placeholder="เลือกบัญชี" onPick={(k) => save({ accountId: k }, 'เปลี่ยนบัญชีของผู้ช่วยแล้ว')}
            items={usable.map((a) => ({ key: a.id, label: accountTitle(a), hint: a.handle ? `@${a.handle}` : undefined }))} />
        </div>
      ) : null}
      <div className="row gap wrap" style={{ marginTop: 14 }}>
        {helper && !signedIn ? <button className="btn primary" disabled={busy} onClick={() => signIn(helper.id)}>เข้าสู่ระบบ TikTok</button> : null}
        <button className={`btn ${usable.length ? '' : 'primary'}`} disabled={busy} onClick={() => signIn('')}>{Icon.plus} เข้าสู่ระบบด้วยบัญชีใหม่</button>
        {helper ? <a className="btn ghost" href={`#/channel/${helper.id}/setup/tiktok`}>รายละเอียดการเชื่อมต่อ</a> : null}
      </div>
    </section>
  );
}

function LookCard({ festive, reload }: { festive: boolean; reload: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const pick = async (on: boolean) => {
    setBusy(true);
    try { await api.saveSettings({ festive: on ? '' : 'off' }); await reload(); } catch (e) { toast(errMsg(e), 'error'); }
    setBusy(false);
  };
  return (
    <section className="card">
      <h3>หน้าตาแอป</h3>
      <label className="switch-line">
        <span><b>ธีมคริสต์มาส</b><br /><span className="muted">หิมะตก ไฟประดับ และต้นคริสต์มาส แสดงเฉพาะเดือนธันวาคม</span></span>
        <Switch on={festive} label="ธีมคริสต์มาส" disabled={busy} onChange={pick} />
      </label>
    </section>
  );
}

function SystemCards() {
  const sys = usePoll(() => api.system(), 5000);
  const [path, setPath] = useState('');
  useEffect(() => setPath(sys.data?.ffmpegPath ?? ''), [sys.data?.ffmpegPath]);
  const bridge = desktop();
  return (
    <div className="col gap">
      <section className="card">
        <h3>โปรแกรมส่งภาพ (ffmpeg)</h3>
        <div className="kv">
          <div><span className="muted">สถานะ</span>{sys.data ? sys.data.ffmpegFound ? <Badge tone="ok">พร้อม</Badge> : <Badge tone="error">ไม่พบ</Badge> : '—'}</div>
          <div><span className="muted">ffmpeg</span><b className="mono small truncate">{sys.data?.ffmpeg || '—'}</b></div>
          <div><span className="muted">ffprobe</span><b className="mono small truncate">{sys.data?.ffprobe || '—'}</b></div>
        </div>
        <label className="field">
          <span>ระบุที่อยู่ ffmpeg เอง (ไม่บังคับ)</span>
          <input className="mono" value={path} onChange={(e) => setPath(e.target.value)} placeholder="/opt/homebrew/bin/ffmpeg" />
        </label>
        <div className="row end">
          <button className="btn primary" onClick={async () => { await api.saveSettings({ ffmpeg_path: path }); toast('บันทึกแล้ว'); sys.reload(); }}>บันทึก</button>
        </div>
      </section>
      <section className="card">
        <h3>ข้อมูลในเครื่อง</h3>
        <div className="kv">
          <div><span className="muted">เวอร์ชัน</span><b>ผังไลฟ์ {sys.data?.version ?? '—'}</b></div>
          <div><span className="muted">ที่เก็บข้อมูล</span><b className="mono small truncate">{sys.data?.dataDir ?? '—'}</b></div>
        </div>
        <p className="muted small">ฐานข้อมูล คลิป ภาพตัวอย่าง และกุญแจเข้ารหัส cookie/Stream key อยู่ในโฟลเดอร์นี้ทั้งหมด</p>
        {bridge ? (
          <div className="row gap wrap">
            <button className="btn" onClick={() => bridge.openDataFolder()}>เปิดโฟลเดอร์ข้อมูล</button>
            <button className="btn" onClick={async () => { const e = await bridge.openDataFolder(true); if (e) toast('เปิดโฟลเดอร์ log ไม่ได้', 'error'); }}>เปิดโฟลเดอร์ log</button>
          </div>
        ) : null}
        <p className="muted small" style={{ marginBottom: 0 }}>log บอกว่าแอปทำอะไรและติดปัญหาตอนไหน เก็บวันละไฟล์ ย้อนหลัง 14 วัน ไม่มี Stream key หรือรหัสผ่าน</p>
      </section>
      <AuditCard />
    </div>
  );
}

function About() {
  return (
    <section className="card">
      <h3>แอปทำอะไรได้บ้าง</h3>
      <ol className="changes">
        {CHANGES.map((c) => <li key={c.title}><b>{c.title}</b><span className="muted">{c.text}</span></li>)}
      </ol>
    </section>
  );
}

const CHANGES: { title: string; text: string }[] = [
  {
    title: 'ยังใช้ไม่ได้ในรุ่นนี้',
    text: 'ดึง Server URL / Stream key จาก TikTok ให้อัตโนมัติ (ต้องคัดลอกมาวางเอง) · ดึงสินค้าจาก TikTok Shop · ปักหมุดสินค้าบน TikTok ให้เอง (แอปเตือนเวลาให้ปักเอง) · ยอดขาย (GMV) · ตอบคอมเมนต์ด้วยบัญชีของร้านเอง (ใช้ผู้ช่วยแทน)',
  },
  {
    title: 'อ่านแชทและตอบอัตโนมัติ',
    text: 'ระหว่างไลฟ์ ผู้ช่วยอ่านแชทและจำนวนคนดู แล้วตอบตามสคริปต์หรือกฎคำค้น (สุ่มรอ 0–7 วินาที) หรือให้ AI ตอบคำถามสินค้า (รอบละ 15 วินาที สูงสุด 3 คำตอบ)',
  },
  {
    title: 'กันเครื่องหลับระหว่างไลฟ์',
    text: 'มีช่องกำลังไลฟ์อยู่ เครื่องจะไม่หลับเอง ถ้าช่องนั้นเปิดจับเวลาคนไลฟ์ จอจะไม่ดับด้วย ส่วนการพับฝาโน้ตบุ๊กหรือสั่ง Sleep เอง เครื่องยังหลับตามปกติ และตอนเปิดรอช่องที่ยังไม่ไลฟ์ แอปไม่ได้กันไว้',
  },
  {
    title: 'Telegram, ภาพซ้อน, เตรียมคลิป, กฎต่อเพลย์ลิสต์, proxy',
    text: 'แจ้งเตือนเริ่ม/ปิด/ขัดข้องทาง Telegram · วางโลโก้ทับไลฟ์ · แปลงคลิปให้ส่งต่อตรงได้ · กฎตอบแชทแยกต่อเพลย์ลิสต์ · proxy ต่อบัญชี · ปิดไลฟ์เมื่อเสียงเงียบ 3 นาที · เตือนก่อนปิดแอปตอนไลฟ์ · บันทึกการใช้งานและไฟล์วินิจฉัย',
  },
  {
    title: 'แก้การเข้าสู่ระบบ TikTok',
    text: 'หน้าต่างล็อกอินเคยส่งชื่อแอปเป็นตัวอักษรไทย (ซึ่งใช้ในข้อมูลที่ส่งไป TikTok ไม่ได้) และรอบก่อนเปลี่ยนเป็นปลอมตัวเป็น Chrome ทำให้ TikTok ตัดการล็อกอินทิ้ง ตอนนี้ใช้รูปแบบเดียวกับแอปต้นฉบับ ปุ่ม Google / Facebook / Apple เปิดในหน้าต่างเดียวกัน และถ้าล็อกอินเสร็จแล้วปิดหน้าต่างเอง แอปก็ยังบันทึกการเข้าสู่ระบบให้',
  },
  {
    title: 'ตรวจ cookie แม่นขึ้น',
    text: 'ใช้กติกาเดียวกับแอปต้นฉบับ: ผ่านเมื่อ TikTok ตอบชื่อบัญชีกลับมา, หมดอายุเมื่อถูกพาไปหน้า login หรือมีคำว่า session/expired และถ้าไม่ชัดจะถามซ้ำอีกที่หนึ่ง (รอคำตอบสูงสุด 15 วินาที)',
  },
  {
    title: 'ตอบแชทตามกฎเดิมของต้นฉบับ',
    text: 'คำค้นยาวได้ 64 ตัว ข้อความตอบ 500 ตัว ต้องมีตัวอักษรจริง กฎแรกที่ตรงชนะ และจะไม่ตอบข้อความที่เป็นคำตอบของร้านเอง (กันร้านตอบตัวเองวนไป)',
  },
  {
    title: 'ผังปักหมุด',
    text: 'สินค้าเดียวกันใส่ได้ครั้งเดียวต่อคลิป เวลาต้องอยู่ก่อนคลิปจบ เตือนปักตรงวินาทีที่ตั้งทุกครั้งที่คลิปเล่น และถ้าเวลาเลิกปักเลยตอนคลิปจบ สินค้าจะปักค้างไว้ (แบบเดียวกับต้นฉบับ)',
  },
  {
    title: 'หน้าคลิปรับเฉพาะ .mp4',
    text: 'ชื่อไฟล์ยาวได้ไม่เกิน 255 ตัวอักษร ตรงกับแอปต้นฉบับ',
  },
  {
    title: 'ค่าส่งภาพแบบเข้ารหัสใหม่',
    text: 'ภาพ 4500k (สูงสุด 6000k, บัฟเฟอร์ 9000k) คีย์เฟรมทุก 60 เฟรม เสียง AAC 128k ส่วนแบบส่งต่อไฟล์ตรงใช้ -c copy เหมือนต้นฉบับ',
  },
  {
    title: 'ไลฟ์ไม่หลุดง่าย',
    text: 'ถ้าการส่งภาพหยุดเอง แอปจะต่อใหม่ให้ทันที รอ 1 วินาทีแล้วค่อยๆ เพิ่มจนสูงสุด 30 วินาที ได้ถึง 8 ครั้งติดกัน (ส่งภาพได้นานเกิน 10 วินาทีจะนับใหม่) ถ้ายังไม่ได้จะหยุดไลฟ์และปิดการเปิดรอบใหม่อัตโนมัติพร้อมบอกเหตุผล',
  },
  {
    title: 'เตือนเมื่อเปิดไลฟ์พร้อมกันเกิน 3 ห้อง',
    text: 'เตือนตอนเปิดห้องที่ 4 แบบเดียวกับต้นฉบับ เพราะเปิดหลายห้องพร้อมกันเสี่ยงถูก TikTok ระงับ',
  },
  {
    title: 'ปิดไลฟ์นุ่มขึ้น',
    text: 'สั่งให้ ffmpeg ปิดเองก่อน แล้วรอ 5 วินาทีจึงบังคับปิด',
  },
  {
    title: 'ตั้งเวลาอัตโนมัติ',
    text: 'ปิดเองได้ 1 นาที – 24 ชม. และพักก่อนเปิดรอบใหม่ 30 วินาที – 24 ชม. (ยืนยันจากโค้ดต้นฉบับ)',
  },
];
