import { useState } from 'react';
import { api, type SessionRow } from '../api';
import { formatDate, formatUptime, thaiDuration } from '../format';
import { Badge, Empty, Icon, Pills, usePoll } from '../ui';
import { SessionExtras } from './AccountExtras';
import { TodayHours } from './Hosts';

const reasonLabel: Record<string, string> = {
  manual: 'ปิดเอง',
  auto_stop: 'ปิดตามเวลา',
  silence: 'เสียงเงียบนาน',
  shutdown: 'ปิดแอป',
  error: 'ขัดข้อง',
};

export function StateBadge({ s }: { s: SessionRow }) {
  if (s.state === 'live') return <Badge tone="live">ไลฟ์อยู่</Badge>;
  if (s.state === 'starting') return <Badge tone="warn">กำลังเปิด</Badge>;
  if (s.state === 'error') return <Badge tone="error">ขัดข้อง</Badge>;
  return <Badge tone="muted">{reasonLabel[s.endReason] ?? 'จบแล้ว'}</Badge>;
}

export function StageLog({ sessionId, live }: { sessionId: string; live?: boolean }) {
  const { data } = usePoll(() => api.session(sessionId), live ? 2000 : 0, [sessionId, live]);
  if (!data) return <p className="muted small">กำลังโหลด…</p>;
  return (
    <ol className="stage-log">
      {data.logs.map((l, i) => (
        <li key={i} className={`lvl-${l.level}`}>
          <span className="mono muted">{new Date(l.at).toLocaleTimeString('th-TH')}</span>
          <span>{l.level === 'pin' ? Icon.pin : null} {l.message}</span>
        </li>
      ))}
    </ol>
  );
}

export function SessionTable({ rows }: { rows: SessionRow[] }) {
  return (
    <div className="table-wrap card flush">
      <table>
        <thead>
          <tr>
            <th>เริ่ม</th>
            <th>ช่อง</th>
            <th>เพลย์ลิสต์</th>
            <th>ระยะเวลา</th>
            <th>คลิปที่เล่น</th>
            <th>เตือนปักหมุด</th>
            <th>สถานะ</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((s) => (
            <tr key={s.id} className="clickable" onClick={() => (window.location.hash = `#/history/${s.id}`)}>
              <td>{formatDate(s.startedAt)}</td>
              <td><b>{s.accountName}</b></td>
              <td className="truncate" style={{ maxWidth: 200 }}>{s.playlistName}</td>
              <td className="mono">{formatUptime(s.seconds)}</td>
              <td>{s.clipsPlayed}</td>
              <td>{s.pinsFired}</td>
              <td><StateBadge s={s} /></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function HistoryPage({ sessionId }: { sessionId?: string }) {
  if (sessionId) return <SessionDetail sid={sessionId} />;
  return <HistoryList />;
}

function HistoryList() {
  const [days, setDays] = useState(7);
  const sum = usePoll(() => api.summary(days), 5000, [days]);
  const rows = usePoll(() => api.sessions(), 5000);
  const max = Math.max(1, ...(sum.data?.series.map((d) => d.seconds) ?? [1]));
  return (
    <div className="page">
      <header className="page-head">
        <h1>สรุป</h1>
      </header>
      <TodayHours />
      <div className="row between wrap gap" style={{ marginBottom: 14 }}>
        <h2 style={{ margin: 0 }}>ไลฟ์จากแอปนี้</h2>
        <Pills label="ช่วงเวลา" value={String(days)} onPick={(k) => setDays(Number(k))} items={[{ key: '7', label: '7 วัน' }, { key: '30', label: '30 วัน' }]} />
      </div>
      <div className="stats">
        <div className="card stat"><span className="muted small">จำนวนไลฟ์</span><b>{sum.data?.sessions ?? '—'}</b></div>
        <div className="card stat"><span className="muted small">เวลาไลฟ์รวม</span><b>{sum.data ? thaiDuration(sum.data.seconds) : '—'}</b></div>
        <div className="card stat"><span className="muted small">คลิปที่เล่น</span><b>{sum.data?.clips ?? '—'}</b></div>
        <div className="card stat"><span className="muted small">เตือนปักหมุด</span><b>{sum.data?.pins ?? '—'}</b></div>
        <div className="card stat"><span className="muted small">ขัดข้อง</span><b className={sum.data?.errors ? 'error-text' : ''}>{sum.data?.errors ?? '—'}</b></div>
      </div>
      <section className="card">
        <h3>ชั่วโมงไลฟ์ต่อวัน</h3>
        <div className="bars">
          {sum.data?.series.map((d) => (
            <div key={d.date} className="bar-col" title={`${d.date}: ${thaiDuration(d.seconds)}`}>
              <div className="bar" style={{ height: `${(d.seconds / max) * 100}%` }} />
              <span className="small muted">{d.date.slice(8)}</span>
            </div>
          ))}
        </div>
      </section>
      <h3 style={{ margin: '24px 0 10px' }}>ไลฟ์ทั้งหมด</h3>
      {rows.data && rows.data.length === 0 ? (
        <Empty icon={Icon.chart} title="ยังไม่มีประวัติไลฟ์" text="เมื่อเริ่มไลฟ์ครั้งแรก สรุปจะขึ้นที่นี่" />
      ) : rows.data ? (
        <SessionTable rows={rows.data} />
      ) : null}
    </div>
  );
}

function SessionDetail({ sid }: { sid: string }) {
  const { data, error } = usePoll(() => api.session(sid), 3000, [sid]);
  if (error) return <div className="page"><div className="alert error">{error}</div></div>;
  if (!data) return <div className="page muted">กำลังโหลด…</div>;
  const s = data.session;
  return (
    <div className="page">
      <header className="page-head">
        <a className="btn icon" href="#/history" aria-label="กลับไปหน้าสรุป" title="กลับไปหน้าสรุป">{Icon.back}</a>
        <div className="grow">
          <h1>{s.accountName}</h1>
          <p className="muted">{formatDate(s.startedAt)} · {s.playlistName}</p>
        </div>
        <StateBadge s={s} />
      </header>
      <div className="stats four">
        <div className="card stat"><span className="muted small">ระยะเวลา</span><b>{formatUptime(s.seconds)}</b></div>
        <div className="card stat"><span className="muted small">คลิปที่เล่น</span><b>{s.clipsPlayed}</b></div>
        <div className="card stat"><span className="muted small">เตือนปักหมุด</span><b>{s.pinsFired}</b></div>
        <div className="card stat"><span className="muted small">จบเพราะ</span><b>{s.endedAt ? reasonLabel[s.endReason] ?? s.endReason : 'ยังไลฟ์อยู่'}</b></div>
        <SessionExtras s={s} />
      </div>
      <section className="card">
        <h3>บันทึกขั้นตอน</h3>
        <StageLog sessionId={sid} live={!s.endedAt} />
      </section>
    </div>
  );
}
