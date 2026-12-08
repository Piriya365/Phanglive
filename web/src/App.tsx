import { useEffect, useState } from 'react';
import { api } from './api';
import { Icon, Logo, Toaster, usePoll } from './ui';
import { AccountsPage } from './pages/Accounts';
import { AccountDetail } from './pages/AccountDetail';
import { VideosPage } from './pages/Videos';
import { HistoryPage } from './pages/History';
import { SettingsPage } from './pages/Settings';
import { ReplyHubPage } from './pages/ReplyHub';

// Hash routes: #/ · #/account/<id> · #/videos · #/replies · #/history · #/history/<sid> · #/settings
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
  { key: 'replies', label: 'คอมเมนต์อัตโนมัติ', icon: Icon.chat },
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
  else if (route[0] === 'replies') page = <ReplyHubPage />;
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
