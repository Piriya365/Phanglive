import { useState } from 'react';
import { api, desktop, type RecapsState, type SalesChannel, type SessionRow } from '../api';
import { onlyHelper, useData } from '../data';
import { formatDate, formatUptime, thaiDuration } from '../format';
import { baht, joinLives } from '../live';
import { Badge, Empty, Icon, Pills, Tile, usePoll } from '../ui';
import { SessionExtras } from './AccountExtras';
import { TodayHours, clock, minutes } from './Hosts';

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
  const { accounts } = useData();
  const rows = usePoll(() => api.sessions(), 5000);
  // Most shops only watch lives from a phone here: nothing about sending lives out unless it is used.
  const sends = !!rows.data?.length || accounts.some((a) => a.playlistId);
  return (
    <div className="page">
      <header className="page-head">
        <h1>สรุป</h1>
      </header>
      <LatestLives />
      <TodayHours />
      {sends ? <FromHere rows={rows.data ?? []} /> : null}
    </div>
  );
}

const day = (t: number) => new Date(t).toLocaleDateString('th-TH', { weekday: 'short', day: 'numeric', month: 'short' });
const LATEST = 8;

/** The latest lives of every channel, each a way in to its own summary. */
function LatestLives() {
  const d = useData();
  const b = desktop();
  const channels = d.channels.filter((c) => c.handle && !onlyHelper(c, d));
  const kept = usePoll(async () => Promise.all(channels.map(async ({ handle }) => {
    const [recaps, sales] = await Promise.all([
      b?.hosts ? (b.hosts({ op: 'recaps', handle, all: false }) as Promise<RecapsState>) : null,
      b?.sales ? (b.sales({ op: 'channel', handle, open: '' }) as Promise<SalesChannel>) : null,
    ]);
    return { handle, recaps: recaps?.lives ?? [], sold: sales?.lives ?? [] };
  })), 60000, [channels.map((c) => c.handle).join()]);
  const lives = channels.flatMap((c) => {
    const k = kept.data?.find((x) => x.handle === c.handle);
    const h = c.handle.toLowerCase();
    return k ? joinLives(k.recaps, (d.hosts?.s?.lives ?? []).filter((l) => l.handle.toLowerCase() === h), k.sold).map((l) => ({ c, l })) : [];
  }).sort((x, y) => y.l.from - x.l.from).slice(0, LATEST);
  if (kept.data && !lives.length) return <div style={{ marginBottom: 36 }}><Empty icon={Icon.chart} title="ยังไม่มีสรุป" text="สรุปของแต่ละไลฟ์จะขึ้นที่นี่เองเมื่อช่องที่ผู้ช่วยเข้าไปดูไลฟ์ครั้งถัดไป" /></div>;
  if (!lives.length) return null;
  return (
    <section style={{ marginBottom: 36 }}>
      <h2 style={{ marginBottom: 14 }}>ไลฟ์ล่าสุด</h2>
      <div className="card latest">
        {lives.map(({ c, l }) => (
          <a key={c.id + l.room} href={`#/channel/${c.id}/past/${encodeURIComponent(l.room)}`}>
            <Tile name={c.name} icon={c.icon} photo={c.photo} size={36} />
            <span className="who"><b className="truncate">{c.name}</b><span className="muted">{day(l.from)} {l.on ? `กำลังไลฟ์ ตั้งแต่ ${clock(l.from)}` : `${clock(l.from)}–${clock(l.to)}`}</span></span>
            <span className="muted">{minutes(l.to - l.from)}</span>
            <b className="sold">{l.gmv ? baht(l.gmv) : ''}</b>
            {Icon.back}
          </a>
        ))}
      </div>
    </section>
  );
}

/** The lives this app sent out itself. */
function FromHere({ rows }: { rows: SessionRow[] }) {
  const [days, setDays] = useState(7);
  const sum = usePoll(() => api.summary(days), 5000, [days]);
  const max = Math.max(1, ...(sum.data?.series.map((d) => d.seconds) ?? [1]));
  return (
    <>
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
      {rows.length ? <SessionTable rows={rows} /> : <Empty icon={Icon.chart} title="ยังไม่มีประวัติไลฟ์" text="เมื่อเริ่มไลฟ์ครั้งแรก สรุปจะขึ้นที่นี่" />}
    </>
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
