import { useEffect, useState } from 'react';
import { api, desktop, type UpdateState } from './api';
import { DataProvider, useData } from './data';
import { Icon, Logo, Pills, Pop, Switch, Toaster, toast, usePoll } from './ui';
import { ChannelsPage } from './pages/Channels';
import { ChannelPage } from './pages/Channel';
import { VideosPage } from './pages/Videos';
import { HistoryPage } from './pages/History';
import { SettingsPage } from './pages/Settings';
import { CommentsPage } from './pages/Comments';
import { HostsPage } from './pages/Hosts';

// Hash routes: #/ · #/channel/<id>[/past | /setup/<section>] · #/hosts · #/comments[/replies] ·
// #/videos · #/history[/<sid>] · #/settings/<section>
function useRoute(): string[] {
  const read = () => renamed((window.location.hash.replace(/^#\/?/, '') || '').split('/').filter(Boolean));
  const [r, setR] = useState(read);
  useEffect(() => {
    const on = () => setR(read());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return r;
}

/** Addresses from before the pages were rearranged. */
function renamed(r: string[]): string[] {
  if (r[0] === 'account') return ['channel', ...r.slice(1)];
  if (r[0] === 'replies') return r[1] === 'captures' ? ['settings', 'captures'] : r[1] ? [r[1]] : [];
  return r;
}

export function go(path: string) {
  window.location.hash = '#/' + path.replace(/^\//, '');
}

const TABS = [
  { key: '', label: 'ช่อง' },
  { key: 'hosts', label: 'คนไลฟ์' },
  { key: 'comments', label: 'คอมเมนต์' },
  { key: 'videos', label: 'คลิป' },
  { key: 'history', label: 'สรุป' },
];

export function App() {
  return (
    <>
      <DataProvider><Shell /></DataProvider>
      <Toaster />
    </>
  );
}

function Shell() {
  const route = useRoute();
  const d = useData();
  const u = useUpdate();
  const section = route[0] === 'channel' ? '' : route[0] ?? '';
  const tabs = TABS.filter((t) => t.key !== 'hosts' || d.hosts);

  let page = null;
  if (route[0] === 'channel' && route[1]) page = <ChannelPage key={route[1]} id={route[1]} tab={route[2] ?? ''} section={route[3] ?? ''} />;
  else if (section === 'videos') page = <VideosPage />;
  else if (section === 'history') page = <HistoryPage sessionId={route[1]} />;
  else if (section === 'settings') page = <SettingsPage section={route[1] ?? ''} />;
  else if (section === '') page = <ChannelsPage />;

  return (
    <div className="shell">
      <header className="topbar">
        <a className="brand" href="#/" aria-label="ผังไลฟ์"><Logo /><span>ผังไลฟ์</span></a>
        <Pills label="หน้า" items={tabs} value={section} href={(k) => `#/${k}`} />
        <div className="topbar-right">
          <UpdateButton u={u} />
          <label className="assist" title={d.hub.enabled ? 'ผู้ช่วยเข้าไลฟ์ของช่องที่เลือกไว้ เก็บแชท จับเวลา และส่งข้อความ' : 'ผู้ช่วยปิดอยู่ จะไม่เข้าไลฟ์ช่องไหน'}>
            <span className={d.hub.enabled ? '' : 'muted'}>{d.hub.enabled ? 'ผู้ช่วยทำงานอยู่' : 'ผู้ช่วยปิดอยู่'}</span>
            <Switch on={d.hub.enabled} label="ผู้ช่วย" disabled={d.busy} onChange={d.switchOn} />
          </label>
          <a className={`btn icon ${section === 'settings' ? 'on' : ''}`} href="#/settings" aria-label="ตั้งค่า" title="ตั้งค่า">{Icon.sliders}</a>
        </div>
      </header>
      <main className="main">
        {page}
        {/* Always there, so that text not saved yet survives a look at another page. */}
        <div hidden={section !== 'comments'}><CommentsPage tab={route[1] ?? ''} /></div>
        {d.hosts ? <div hidden={section !== 'hosts'}><HostsPage /></div> : null}
      </main>
      <BottomBar u={u} />
    </div>
  );
}

function BottomBar({ u }: { u: Updater }) {
  const { hub, helper, signedIn, cloud } = useData();
  const sys = usePoll(() => api.system(), 5000);
  const st = u.state;
  return (
    <footer className="botbar">
      {signedIn
        ? <a className="bot" href="#/settings/helper"><span className={`dot ${hub.enabled ? 'ok' : ''}`} />เข้าไลฟ์ด้วย {helper!.handle ? '@' + helper!.handle : helper!.name || 'บัญชีที่เลือกไว้'}</a>
        : <a className="bot warn" href="#/settings/helper">{Icon.warn}{helper?.hasCookie ? 'ผู้ช่วยหลุดจากระบบ TikTok' : 'ยังไม่ได้เข้าสู่ระบบ TikTok'}</a>}
      {cloud?.enabled ? (
        cloud.error ? <a className="bot warn" href="#/settings/captures" title={cloud.error}>{Icon.warn}ยังส่งข้อมูลไม่ได้ รอส่ง {cloud.pending} รายการ</a>
          : cloud.pending ? <a className="bot" href="#/settings/captures"><span className="dot warn" />กำลังส่งข้อมูล {cloud.pending} รายการ</a>
          : cloud.lastSentAt ? <a className="bot" href="#/settings/captures"><span className="dot ok" />ส่งข้อมูลครบแล้ว เมื่อ {cloud.lastSentAt.slice(0, 5)}</a> : null
      ) : null}
      {sys.error ? <span className="bot warn">{Icon.warn}ติดต่อเครื่องยนต์ของแอปไม่ได้</span>
        : sys.data && !sys.data.ffmpegFound ? <a className="bot warn" href="#/settings/system">{Icon.warn}ไม่พบ ffmpeg จึงเริ่มไลฟ์จากคลิปไม่ได้</a> : null}
      <span className="bot-end">
        <span title={st?.phase === 'unsupported' || st?.phase === 'error' ? st.error ?? '' : ''}>เวอร์ชัน {st?.current ?? sys.data?.version ?? '—'}{st?.phase === 'upToDate' ? ' ล่าสุดแล้ว' : ''}</span>
        {st && ['idle', 'checking', 'upToDate', 'error'].includes(st.phase)
          ? <button className="link-btn" disabled={st.phase === 'checking'} onClick={u.check}>{st.phase === 'checking' ? 'กำลังตรวจ…' : 'ตรวจหาอัปเดต'}</button> : null}
      </span>
    </footer>
  );
}

// ---- auto-update (desktop app) ----

interface Updater { state: UpdateState | null; check: () => void; install: () => void }

function useUpdate(): Updater {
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
  }, [d, u?.phase]); // eslint-disable-line react-hooks/exhaustive-deps
  return {
    state: u,
    check: async () => {
      try {
        const s = await d!.updateCheck!();
        setU(s);
        if (s.phase === 'upToDate') toast(`เป็นเวอร์ชันล่าสุดแล้ว (${s.current})`);
        else if (s.phase === 'available') toast(`มีเวอร์ชันใหม่ ${s.latest} กดปุ่มอัปเดตที่แถบบน`, 'info');
        else if (s.phase === 'error' && s.error) toast(s.error, 'error');
      } catch (e) { toast(String(e), 'error'); }
    },
    install: async () => {
      try {
        const r = await d!.updateInstall!();
        if (!r.ok) toast(r.error || 'อัปเดตไม่สำเร็จ', 'error');
        else if (u) setU({ ...u, phase: 'downloading', percent: 0 });
      } catch (e) { toast(String(e), 'error'); }
    },
  };
}

/** The release notes as short lines. */
const noteLines = (t: string) => t.split('\n').map((l) => l.replace(/^\s*(?:[-*•]|\d+\.|#+)\s*/, '').replace(/\*\*/g, '').trim()).filter(Boolean);

function UpdateButton({ u }: { u: Updater }) {
  const lives = useData().channels.filter((c) => c.live).length;
  const s = u.state;
  if (!s || !['available', 'downloading', 'installing'].includes(s.phase)) return null;
  const working = s.phase !== 'available';
  return (
    <Pop className="upd" button={(open, toggle) => (
      <button className="btn update" aria-expanded={open} aria-label={`อัปเดต ${s.latest}`} onClick={toggle}>
        {Icon.down2}<span>{s.phase === 'downloading' ? `กำลังโหลด ${s.percent ?? 0}%` : s.phase === 'installing' ? 'กำลังติดตั้ง' : `อัปเดต ${s.latest}`}</span>
      </button>
    )}>
      {(close) => (
        <div role="dialog" aria-label={`มีเวอร์ชันใหม่ ${s.latest}`}>
          <h3>{s.phase === 'installing' ? 'กำลังติดตั้ง แอปจะเปิดใหม่เอง' : working ? `กำลังดาวน์โหลด ${s.latest}` : `มีเวอร์ชันใหม่ ${s.latest}`}</h3>
          {working ? (
            <>
              <div className="upd-bar"><span style={{ width: `${s.phase === 'installing' ? 100 : s.percent ?? 0}%` }} /></div>
              <p className="muted small">ใช้งานต่อได้ระหว่างดาวน์โหลด เสร็จแล้วแอปจะปิดและเปิดใหม่เอง</p>
            </>
          ) : (
            <>
              {s.notes ? <ul>{noteLines(s.notes).map((l, i) => <li key={i}>{l}</li>)}</ul> : null}
              {s.error ? <div className="alert error small">{s.error}</div> : null}
              {lives ? <div className="notice" style={{ marginBottom: 16 }}>{Icon.warn}<span>ไลฟ์อยู่ {lives} ช่อง อัปเดตได้เมื่อไลฟ์จบ เพราะแอปต้องปิดแล้วเปิดใหม่</span></div> : null}
              <div className="row gap">
                <button className="btn primary grow" disabled={lives > 0} onClick={u.install}>{lives ? 'รอไลฟ์จบก่อน' : 'อัปเดตแล้วเปิดใหม่'}</button>
                <button className="btn" onClick={close}>ปิด</button>
              </div>
            </>
          )}
        </div>
      )}
    </Pop>
  );
}
