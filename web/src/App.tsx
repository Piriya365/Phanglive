import { useEffect, useState } from 'react';
import { api, desktop, type System, type UpdateState } from './api';
import { DataProvider, accountTitle, useData } from './data';
import { Icon, Logo, Notice, Pills, Pop, Switch, Tile, Toaster, toast, usePoll } from './ui';
import { Intro } from './Intro';
import { Hat, Lights, Scene, christmas } from './Festive';
import { ChannelsPage } from './pages/Channels';
import { ChannelPage } from './pages/Channel';
import { VideosPage } from './pages/Videos';
import { HistoryPage } from './pages/History';
import { SettingsPage } from './pages/Settings';

// Hash routes: #/ · #/channel/<id>[/past[/<live>] | /setup/<section>] ·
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
  if (r[0] === 'replies' || (r[0] === 'settings' && r[1] === 'captures')) return [];
  if (r[0] === 'hosts') return ['history'];
  if (r[0] === 'comments') return [];
  return r;
}

export function go(path: string) {
  window.location.hash = '#/' + path.replace(/^\//, '');
}

const TABS = [
  { key: '', label: 'ช่อง' },
  { key: 'videos', label: 'คลิป' },
  { key: 'history', label: 'สรุป' },
];

export function App() {
  return (
    <>
      <DataProvider><Shell /></DataProvider>
      <Toaster />
      <Intro />
    </>
  );
}

function Shell() {
  const route = useRoute();
  const u = useUpdate();
  const sys = usePoll(() => api.system(), 5000);
  const xmas = !!sys.data?.festive && christmas();
  const section = route[0] === 'channel' ? '' : route[0] ?? '';

  let page = null;
  if (route[0] === 'channel' && route[1]) page = <ChannelPage key={route[1]} id={route[1]} tab={route[2] ?? ''} section={route[3] ?? ''} />;
  else if (section === 'videos') page = <VideosPage />;
  else if (section === 'history') page = <HistoryPage sessionId={route[1]} />;
  else if (section === 'settings') page = <SettingsPage section={route[1] ?? ''} festive={sys.data?.festive} reload={sys.reload} />;
  else if (section === '') page = <ChannelsPage />;

  return (
    <>
    {xmas ? <Scene /> : null}
    <div className={`shell ${xmas ? 'xmas' : ''}`}>
      <header className="topbar">
        <a className="brand" href="#/" aria-label="ผังไลฟ์"><Logo /><span>ผังไลฟ์</span>{xmas ? <Hat /> : null}</a>
        <Pills label="หน้า" items={TABS} value={section} href={(k) => `#/${k}`} />
        <div className="topbar-right">
          <UpdateButton u={u} />
          <Assistant />
          <a className={`btn icon ${section === 'settings' ? 'on' : ''}`} href="#/settings" aria-label="ตั้งค่า" title="ตั้งค่า">{Icon.sliders}</a>
        </div>
      </header>
      <main className="main">
        {xmas ? <Lights /> : null}
        <AskedUpdate s={u.state} />
        <Troubles sys={sys} />
        {page}
      </main>
    </div>
    </>
  );
}

/** The account the assistant goes into lives with, what it is doing, and its switch. */
function Assistant() {
  const d = useData();
  const { hub, helper, signedIn, cloud } = d;
  const own = d.channels.find((c) => c.id === helper?.id);
  const name = own ? (own.handle ? '@' + own.handle : own.name) : '';
  const inside = d.channels.filter((c) => c.hub && c.live);
  const top = !signedIn ? (helper?.hasCookie ? 'หลุดจากระบบ TikTok' : 'ผู้ช่วยยังไม่พร้อม') : !hub.enabled ? 'ผู้ช่วยปิดอยู่' : 'เข้าไลฟ์ด้วย';
  return (
    <div className={`assist ${!signedIn ? 'warn' : hub.enabled ? 'on' : ''}`}>
      <Pop className="assist-pop" button={(open, toggle) => (
        <button type="button" className="assist-who" aria-expanded={open} aria-label={`บัญชีของผู้ช่วย ${top} ${name}`} onClick={toggle}>
          {signedIn ? <Tile name={accountTitle(helper!)} photo={own?.photo} size={34} /> : <span className="tile warn-tile">{Icon.warn}</span>}
          <span><small>{top}</small><b>{signedIn ? name : 'เข้าสู่ระบบ TikTok'}</b></span>
        </button>
      )}>
        {(close) => (
          <div role="dialog" aria-label="บัญชีของผู้ช่วย">
            <h3>{!signedIn ? 'ผู้ช่วยยังเข้าไลฟ์ไม่ได้' : hub.enabled ? `ผู้ช่วยเข้าไลฟ์ด้วย ${name}` : 'ผู้ช่วยปิดอยู่'}</h3>
            <p className="muted">{!signedIn ? (helper?.hasCookie ? 'บัญชีนี้หลุดจากระบบ TikTok เข้าสู่ระบบใหม่ก่อน' : 'ต้องมีบัญชี TikTok หนึ่งบัญชีไว้เข้าไลฟ์แทนคุณ')
              : !hub.enabled ? `เมื่อเปิดสวิตช์ จะเข้าไลฟ์ด้วย ${name}`
              : inside.length ? `กำลังอยู่ใน ${inside.length} ไลฟ์` : 'ยังไม่มีช่องไหนไลฟ์ ช่องขึ้นเมื่อไรจะเข้าไปเอง'}</p>
            {hub.enabled && inside.length ? <div className="col" style={{ gap: 4, marginBottom: 14 }}>{inside.map((c) => <a key={c.id} className="assist-live" href={`#/channel/${c.id}`} onClick={close}><Tile name={c.name} icon={c.icon} photo={c.photo} size={30} /><span className="truncate">{c.name}</span></a>)}</div> : null}
            {cloud?.enabled ? <p className="muted small">{cloud.error ? `ยังส่งข้อมูลขึ้นเซิร์ฟเวอร์ไม่ได้ รอส่ง ${cloud.pending} รายการ` : cloud.pending ? `กำลังส่งข้อมูล ${cloud.pending} รายการ` : cloud.lastSentAt ? `ส่งข้อมูลขึ้นเซิร์ฟเวอร์ครบแล้ว เมื่อ ${cloud.lastSentAt.slice(0, 5)}` : 'ยังไม่มีข้อมูลต้องส่งขึ้นเซิร์ฟเวอร์'}</p> : null}
            {signedIn ? <a className="btn" href="#/settings/helper" onClick={close}>เปลี่ยนบัญชี</a>
              : <button className="btn primary" disabled={d.busy} onClick={() => { close(); d.signIn(helper?.id ?? ''); }}>เข้าสู่ระบบ TikTok</button>}
          </div>
        )}
      </Pop>
      <Switch on={hub.enabled} label="ผู้ช่วย" title={hub.enabled ? 'ปิดผู้ช่วย' : 'เปิดผู้ช่วย'} disabled={d.busy} onChange={d.switchOn} />
    </div>
  );
}

/** Only when something is wrong. */
function Troubles({ sys }: { sys: { data: System | null; error: string | null } }) {
  const { cloud, accounts } = useData();
  const list = [
    sys.error ? <Notice key="engine">ติดต่อเครื่องยนต์ของแอปไม่ได้ ถ้ายังไม่หาย ปิดแล้วเปิดแอปใหม่</Notice> : null,
    !sys.error && sys.data && !sys.data.ffmpegFound && accounts.some((a) => a.playlistId) ? <Notice key="ffmpeg" action={<a className="btn" href="#/settings/system">ดูวิธีแก้</a>}>ไม่พบ ffmpeg จึงเริ่มไลฟ์จากคลิปไม่ได้</Notice> : null,
    cloud?.enabled && cloud.error ? <Notice key="cloud">ยังส่งข้อมูลขึ้นเซิร์ฟเวอร์ไม่ได้ ({cloud.error}) รอส่ง {cloud.pending} รายการ จะส่งต่อเองเมื่อเชื่อมต่อได้</Notice> : null,
  ].filter(Boolean);
  return list.length ? <div className="troubles">{list}</div> : null;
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
    const busy = u && (u.phase === 'downloading' || u.phase === 'installing' || u.phase === 'checking' || u.askedAt);
    const t = setInterval(read, busy ? 1000 : 30000);
    return () => { alive = false; clearInterval(t); };
  }, [d, u?.phase, !!u?.askedAt]); // eslint-disable-line react-hooks/exhaustive-deps
  return {
    state: u,
    check: async () => {
      try {
        const s = await d!.updateCheck!();
        setU(s);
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

/** Another computer of the team asked for an update, and it is about to start. */
function AskedUpdate({ s }: { s: UpdateState | null }) {
  if (!s?.askedAt || s.phase !== 'available') return null;
  const left = Math.max(0, Math.round((s.askedAt - Date.now()) / 1000));
  return <div className="troubles"><Notice>เครื่องในทีมสั่งอัปเดตเป็น {s.asked} แอปจะปิดแล้วเปิดใหม่เองใน {left >= 60 ? `${Math.floor(left / 60)} นาที ` : ''}{left % 60} วินาที ถ้าพิมพ์อะไรค้างไว้ให้บันทึกก่อน</Notice></div>;
}

/** The release notes as short lines. */
const noteLines = (t: string) => t.split('\n').map((l) => l.replace(/^\s*(?:[-*•]|\d+\.|#+)\s*/, '').replace(/\*\*/g, '').trim()).filter(Boolean);

function UpdateButton({ u }: { u: Updater }) {
  const lives = useData().channels.filter((c) => c.live).length;
  const s = u.state;
  if (!s) return null;
  if (!['available', 'downloading', 'installing'].includes(s.phase)) {
    const checking = s.phase === 'checking';
    const can = s.phase !== 'unsupported';
    return (
      <Pop className="upd" button={(open, toggle) => (
        <button className={`btn upd-btn ${open ? 'on' : ''}`} aria-expanded={open} aria-label={`อัปเดต ตอนนี้เวอร์ชัน ${s.current}`} onClick={() => { if (!open && can && !checking) u.check(); toggle(); }}>
          {Icon.refresh}<span>อัปเดต</span>
        </button>
      )}>
        {() => (
          <div role="dialog" aria-label="อัปเดต">
            <h3>{checking ? 'กำลังตรวจหาเวอร์ชันใหม่' : s.phase === 'upToDate' ? 'เป็นเวอร์ชันล่าสุดแล้ว' : s.phase === 'error' ? 'ตรวจหาอัปเดตไม่ได้' : 'อัปเดต'}</h3>
            <p className="muted">ตอนนี้ใช้เวอร์ชัน {s.current}{s.error ? <><br />{s.error}</> : null}</p>
            {can ? <button className="btn" disabled={checking} onClick={u.check}>{checking ? 'กำลังตรวจ…' : 'ตรวจอีกครั้ง'}</button> : null}
          </div>
        )}
      </Pop>
    );
  }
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
              {s.asked ? <p className="muted">เครื่องในทีมสั่งอัปเดตแล้ว แอปจะอัปเดตเองเมื่อไม่มีไลฟ์</p> : null}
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
