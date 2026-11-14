import { useState } from 'react';
import { api, type Account } from '../api';
import { go } from '../App';
import { formatCountdown, formatUptime, secondsSince, secondsUntil } from '../format';
import { Badge, Empty, Icon, Modal, toast, useNow, usePoll } from '../ui';

export function accountTitle(a: Account): string {
  return a.name || a.nickname || (a.handle ? '@' + a.handle : 'บัญชีไม่มีชื่อ');
}

export function ConnectionBadge({ a }: { a: Account }) {
  if (!a.hasCookie) return <Badge tone="muted">ยังไม่เชื่อมต่อ TikTok</Badge>;
  if (a.cookieStatus === 'ok') return <Badge tone="ok">เชื่อมต่อแล้ว</Badge>;
  if (a.cookieStatus === 'expired') return <Badge tone="error">Cookie หมดอายุ</Badge>;
  return <Badge tone="warn">ยังยืนยันไม่ได้</Badge>;
}

export function LiveBadge({ a }: { a: Account }) {
  if (a.live?.state === 'live') return <Badge tone="live">● กำลังไลฟ์</Badge>;
  if (a.live?.state === 'starting') return <Badge tone="warn">กำลังเปิด…</Badge>;
  if (a.nextRestartAt) return <Badge tone="info">รอเปิดรอบใหม่</Badge>;
  return <Badge tone="muted">ออฟไลน์</Badge>;
}

/** What still blocks going live, in plain words. */
export function readiness(a: Account): string[] {
  const out: string[] = [];
  if (!a.playlistId) out.push('เลือกเพลย์ลิสต์');
  else if (a.clipCount === 0) out.push('เพิ่มคลิปในเพลย์ลิสต์');
  if (a.targetMode === 'rtmp' && (!a.rtmpUrl || !a.hasStreamKey)) out.push('ใส่ Server URL + Stream key');
  return out;
}

function AccountCard({ a, onChange }: { a: Account; onChange: () => void }) {
  const now = useNow();
  const [busy, setBusy] = useState(false);
  const live = a.live;
  const missing = readiness(a);

  async function toggle() {
    setBusy(true);
    try {
      if (live) {
        await api.stopLive(a.id);
        toast('สั่งปิดไลฟ์แล้ว');
      } else {
        const r = await api.startLive(a.id);
        toast('เปิดไลฟ์แล้ว');
        r.warnings?.forEach((w) => toast(w, 'info'));
      }
      onChange();
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={`card account-card ${live ? 'is-live' : ''}`}>
      <div className="row gap" style={{ alignItems: 'flex-start' }}>
        <div className="avatar">{(accountTitle(a)[0] ?? '?').toUpperCase()}</div>
        <div style={{ flex: 1, minWidth: 0 }}>
          <a className="card-title" href={`#/account/${a.id}`}>
            {accountTitle(a)}
          </a>
          <div className="muted small truncate">{a.handle ? '@' + a.handle : a.uid ? 'ID ' + a.uid : 'ยังไม่รู้ชื่อบัญชี TikTok'}</div>
        </div>
        <LiveBadge a={a} />
      </div>

      <div className="kv">
        <div>
          <span className="muted">เพลย์ลิสต์</span>
          <b className="truncate">{a.playlistName ? `${a.playlistName} · ${a.clipCount} คลิป` : '—'}</b>
        </div>
        <div>
          <span className="muted">ปลายทาง</span>
          <b>{a.targetMode === 'test' ? 'ไฟล์ทดสอบในเครื่อง' : a.rtmpUrl ? 'RTMP' : '—'}</b>
        </div>
      </div>

      {live ? (
        <div className="live-box">
          <div className="row between">
            <span className="mono big">{formatUptime(secondsSince(live.startedAt, now))}</span>
            <span className="muted small">
              คลิป {live.clipIndex + 1}/{live.clipCount} · รอบ {live.loops + 1}
            </span>
          </div>
          <div className="progress">
            <div style={{ width: `${live.clipDuration ? Math.min(100, (live.clipOffset / live.clipDuration) * 100) : 0}%` }} />
          </div>
          <div className="small truncate">{live.clipName}</div>
          {live.pinned ? (
            <div className="pin-now">{Icon.pin} ปักหมุดตอนนี้: <b>{live.pinned}</b></div>
          ) : live.nextPin ? (
            <div className="muted small">{Icon.pin} ถัดไป: {live.nextPin} ใน {formatCountdown(live.nextPinIn)}</div>
          ) : null}
        </div>
      ) : a.nextRestartAt ? (
        <div className="live-box muted">จะเปิดรอบใหม่ใน <b className="mono">{formatCountdown(secondsUntil(a.nextRestartAt, now))}</b></div>
      ) : missing.length ? (
        <div className="todo-box">ก่อนไลฟ์: {missing.join(' · ')}</div>
      ) : (
        <div className="ready-box">พร้อมไลฟ์</div>
      )}

      <div className="row gap" style={{ marginTop: 'auto' }}>
        <button className={`btn ${live ? 'danger' : 'primary'} grow`} disabled={busy || (!live && missing.length > 0)} onClick={toggle}>
          {live ? Icon.stop : Icon.play}
          {live ? 'ปิดไลฟ์' : a.nextRestartAt ? 'เปิดตอนนี้' : 'เริ่มไลฟ์'}
        </button>
        <button className="btn ghost" onClick={() => go(`account/${a.id}`)}>
          ตั้งค่า
        </button>
      </div>
      <div className="row between small" style={{ marginTop: 2 }}>
        <ConnectionBadge a={a} />
        {a.autoStopSeconds ? <span className="muted">AUTO ปิดเอง</span> : null}
      </div>
    </div>
  );
}

export function AccountsPage() {
  const { data, error, reload } = usePoll(() => api.accounts(), 2000);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const liveCount = data?.filter((a) => a.live).length ?? 0;

  async function create() {
    try {
      const a = await api.createAccount(name.trim());
      setAdding(false);
      setName('');
      go(`account/${a.id}`);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e), 'error');
    }
  }

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>บัญชีไลฟ์</h1>
          <p className="muted">ห้องควบคุมของทุกบัญชี — เริ่ม/ปิดไลฟ์ ดูคลิปที่กำลังเล่น และสินค้าที่ต้องปักหมุด</p>
        </div>
        <div className="row gap">
          {data ? (
            <span className="pill">
              บัญชี {data.length} · ไลฟ์อยู่ {liveCount}
            </span>
          ) : null}
          <button className="btn primary" onClick={() => setAdding(true)}>
            {Icon.plus} เพิ่มบัญชี
          </button>
        </div>
      </header>

      {error ? <div className="alert error">ติดต่อเครื่องยนต์ของแอปไม่ได้: {error}</div> : null}

      {data && data.length === 0 ? (
        <Empty
          icon={Icon.user}
          title="ยังไม่มีบัญชีไลฟ์"
          text="เพิ่มบัญชีแรก แล้วเชื่อมต่อ TikTok เลือกเพลย์ลิสต์ และใส่ Stream key เพื่อเริ่มไลฟ์"
          action={
            <button className="btn primary" onClick={() => setAdding(true)}>
              {Icon.plus} เพิ่มบัญชี
            </button>
          }
        />
      ) : (
        <div className="grid-cards">
          {data?.map((a) => <AccountCard key={a.id} a={a} onChange={reload} />)}
        </div>
      )}

      <section className="steps card">
        <h3>เริ่มใช้งานใน 4 ขั้น</h3>
        <ol>
          <li><b>คลังวิดีโอ</b> — เพิ่มคลิปที่อัดไว้ แล้วจัดเป็นเพลย์ลิสต์</li>
          <li><b>เพิ่มบัญชี</b> — เข้าสู่ระบบ TikTok ในหน้าต่างของแอป (เก็บ cookie ไว้ในเครื่องนี้เท่านั้น)</li>
          <li><b>ปลายทางสตรีม</b> — วาง Server URL และ Stream key จาก TikTok LIVE Studio/หน้า LIVE ของบัญชี</li>
          <li><b>เริ่มไลฟ์</b> — แอปเล่นคลิปวนตามผัง เตือนเวลาปักหมุดสินค้า และปิด/เปิดรอบใหม่ให้เอง</li>
        </ol>
      </section>

      {adding ? (
        <Modal title="เพิ่มบัญชีไลฟ์" onClose={() => setAdding(false)}>
          <label className="field">
            <span>ชื่อบัญชี (ไม่บังคับ)</span>
            <input autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="เช่น ร้านหลัก" onKeyDown={(e) => e.key === 'Enter' && create()} />
          </label>
          <p className="muted small">ถ้าเว้นว่าง จะใช้ชื่อที่แสดงใน TikTok หลังเชื่อมต่อ</p>
          <div className="row end gap" style={{ marginTop: 16 }}>
            <button className="btn ghost" onClick={() => setAdding(false)}>ยกเลิก</button>
            <button className="btn primary" onClick={create}>สร้างบัญชี</button>
          </div>
        </Modal>
      ) : null}
    </div>
  );
}
