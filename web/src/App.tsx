import { useEffect, useState } from 'react';
import { api, desktop, type UpdateState } from './api';
import { Icon, Logo, Toaster, toast, usePoll } from './ui';
import { AccountsPage } from './pages/Accounts';
import { AccountDetail } from './pages/AccountDetail';
import { VideosPage } from './pages/Videos';
import { HistoryPage } from './pages/History';
import { SettingsPage } from './pages/Settings';
import { ReplyHubPage } from './pages/ReplyHub';

// Hash routes: #/ · #/account/<id> · #/videos · #/replies/<tab> · #/history · #/history/<sid> · #/settings
function useRoute(): string[] {
  const read = () => (window.location.hash.replace(/^#\/?/, '') || '').split('/').filter(Boolean);
  const [r, setR] = useState(read);
  useEffect(() => {
    const on = () => setR(read());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return r;
}

export function go(path: string) {
  window.location.hash = '#/' + path.replace(/^\//, '');
}

const nav = [
  { key: '', label: 'บัญชีไลฟ์', icon: Icon.grid },
  { key: 'videos', label: 'คลังวิดีโอ', icon: Icon.film },
  { key: 'replies', label: 'ผู้ช่วยไลฟ์', icon: Icon.chat },
  { key: 'history', label: 'สรุปไลฟ์ย้อนหลัง', icon: Icon.chart },
];

export function App() {
  const route = useRoute();
  const section = route[0] === 'account' ? '' : route[0] ?? '';
  const sys = usePoll(() => api.system(), 5000);

  let page;
  if (route[0] === 'account' && route[1]) page = <AccountDetail id={route[1]} />;
  else if (route[0] === 'videos') page = <VideosPage />;
  else if (route[0] === 'history') page = <HistoryPage sessionId={route[1]} />;
  else if (route[0] === 'settings') page = <SettingsPage />;
  else if (route[0] === 'replies') page = <ReplyHubPage tab={route[1] ?? ''} />;
  else page = <AccountsPage />;

  const ready = sys.data?.ffmpegFound;
  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <Logo />
          <div>
            <div className="brand-name">ผังไลฟ์</div>
            <div className="brand-sub">จัดผังคลิป เปิดไลฟ์ต่อเนื่อง</div>
          </div>
        </div>
        <nav className="nav">
          {nav.map((n) => (
            <a key={n.key} href={`#/${n.key}`} className={`nav-item ${section === n.key ? 'active' : ''}`}>
              {n.icon}
              <span>{n.label}</span>
            </a>
          ))}
        </nav>
        <div className="sidebar-foot">
          <a href="#/settings" className={`nav-item small ${section === 'settings' ? 'active' : ''}`}>
            {Icon.gear}
            <span>ตั้งค่าและระบบ</span>
          </a>
          <div className="sys-line">
            <span className={`dot ${sys.data ? (ready ? 'ok' : 'warn') : 'muted'}`} />
            <span>{sys.data ? (ready ? 'ระบบสตรีม: พร้อม' : 'ระบบสตรีม: ไม่พบ ffmpeg') : 'กำลังเชื่อมต่อ…'}</span>
          </div>
          <UpdateBox />
          {sys.data && sys.data.liveCount > 0 ? (
            <div className="sys-line">
              <span className="dot live" />
              <span>กำลังไลฟ์ {sys.data.liveCount} ห้อง</span>
            </div>
          ) : null}
        </div>
      </aside>
      <main className="main">{page}</main>
      <Toaster />
    </div>
  );
}

// Auto-update (desktop app): version line, "new version" with an install button, progress.
function UpdateBox() {
  const d = desktop();
  const [u, setU] = useState<UpdateState | null>(null);
  useEffect(() => {
    if (!d?.updateState) return;
    let alive = true;
    const read = () => d.updateState!().then((s) => alive && setU(s)).catch(() => {});
    read();
    const busy = u && (u.phase === 'downloading' || u.phase === 'installing' || u.phase === 'checking');
    const t = setInterval(read, busy ? 1000 : 30000);
    return () => { alive = false; clearInterval(t); };
  }, [d, u?.phase]);
  if (!d?.updateState || !u) return null;
  const check = async () => {
    try {
      const s = await d.updateCheck!();
      setU(s);
      if (s.phase === 'upToDate') toast(`เป็นเวอร์ชันล่าสุดแล้ว (${s.current})`);
      else if (s.phase === 'error' && s.error) toast(s.error, 'error');
    } catch (e) { toast(String(e), 'error'); }
  };
  const install = async () => {
    try {
      const r = await d.updateInstall!();
      if (!r.ok) toast(r.error || 'อัปเดตไม่สำเร็จ', 'error');
      else setU({ ...u, phase: 'downloading', percent: 0 });
    } catch (e) { toast(String(e), 'error'); }
  };
  if (u.phase === 'available') {
    return (
      <div className="update-box">
        <div className="update-title">มีเวอร์ชันใหม่ {u.latest}</div>
        {u.notes ? <div className="update-notes" title={u.notes}>{u.notes}</div> : null}
        {u.error ? <div className="update-err">{u.error}</div> : null}
        <button className="btn small primary" onClick={install}>อัปเดตเลย</button>
      </div>
    );
  }
  if (u.phase === 'downloading' || u.phase === 'installing') {
    return (
      <div className="update-box">
        <div className="update-title">
          {u.phase === 'downloading' ? `กำลังดาวน์โหลด ${u.latest}${u.percent != null ? ` · ${u.percent}%` : ''}` : 'กำลังติดตั้ง… แอปจะเปิดใหม่เอง'}
        </div>
        {u.phase === 'downloading' && u.percent != null ? <div className="update-bar"><span style={{ width: `${u.percent}%` }} /></div> : null}
      </div>
    );
  }
  return (
    <div className="sys-line" title={u.phase === 'unsupported' || u.phase === 'error' ? u.error ?? '' : ''}>
      <span>เวอร์ชัน {u.current}</span>
      {u.phase === 'unsupported' ? null : (
        <button className="link-btn" disabled={u.phase === 'checking'} onClick={check}>
          {u.phase === 'checking' ? 'กำลังตรวจ…' : 'ตรวจหาอัปเดต'}
        </button>
      )}
    </div>
  );
}
