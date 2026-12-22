import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { api, desktop, type Account, type CaptureLiveStatus, type CapturePatch, type CaptureState, type CloudStatus, type HostLive, type ReplyHub, type Say } from './api';
import { toast, usePoll } from './ui';
import { useHosts, type HostsTool } from './pages/Hosts';

// What every page needs: the channels (this app's accounts and the ones added by @name, in one
// list), the assistant, who is on camera. Polled once, here.

export const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function accountTitle(a: Account): string {
  return a.name || a.nickname || (a.handle ? '@' + a.handle : 'บัญชีไม่มีชื่อ');
}

/** What still blocks going live, in plain words, with the setup section that fixes it. */
export function missing(a: Account): { text: string; section: string }[] {
  const out: { text: string; section: string }[] = [];
  if (!a.playlistId) out.push({ text: 'เลือกเพลย์ลิสต์', section: 'clips' });
  else if (a.clipCount === 0) out.push({ text: 'เพิ่มคลิปในเพลย์ลิสต์', section: 'clips' });
  if (a.targetMode === 'rtmp' && (!a.rtmpUrl || !a.hasStreamKey)) out.push({ text: 'ใส่ Server URL + Stream key', section: 'target' });
  return out;
}

export interface Channel {
  id: string;
  name: string;
  /** Without @; '' when not known. */
  handle: string;
  /** Picture chosen in the app; 'letter' = the first letter; none = the TikTok picture. */
  icon?: string;
  /** Its TikTok picture. */
  photo?: string;
  /** The seller's favourite: listed first. */
  star: boolean;
  /** Goes live from this app. */
  account?: Account;
  /** The assistant joins its lives. */
  joined: boolean;
  live: boolean;
  /** When the live started (ms), if known. */
  since?: number;
  sessionId?: string;
  /** The assistant's side of the live. */
  hub?: ReplyHub['live'][number];
  /** What the shop says in its lives. */
  say: Say;
  shot?: CaptureLiveStatus;
  /** Who is on camera in this live. */
  host?: HostLive;
}

/** The channel's @name, unless it is already shown as the channel's name. */
export const atOf = (c: Channel) => (!c.handle ? 'ยังไม่ได้ใส่ชื่อ @ ของช่อง' : c.name.toLowerCase() === '@' + c.handle.toLowerCase() ? '' : '@' + c.handle);

export interface Data {
  hub: ReplyHub;
  accounts: Account[];
  channels: Channel[];
  hosts: HostsTool | null;
  /** Channels (lower case) whose sales are followed; null: not in this app. */
  sales: string[] | null;
  shots: CaptureLiveStatus[];
  /** How a channel's snapshots are set; only in the desktop app. */
  shotSet?: (handle: string) => CaptureState;
  saveShots: (handles: string[], patch: CapturePatch, ok: string) => Promise<boolean>;
  reloadShots: () => Promise<void>;
  /** There is a system page where the app is allowed to use a folder. */
  canOpenPrivacy: boolean;
  cloud: CloudStatus | null;
  /** The account the assistant joins lives with. */
  helper?: Account;
  /** …is signed in to TikTok. */
  signedIn: boolean;
  busy: boolean;
  save: (patch: Record<string, unknown>, ok?: string) => Promise<boolean>;
  /** Sign in to TikTok with `accountId`, or with a new account when empty, and use it. */
  signIn: (accountId: string) => Promise<void>;
  switchOn: (on: boolean) => void;
  reload: () => Promise<void>;
  /** Looks a channel's TikTok picture up again; only in the desktop app. */
  findPhoto?: (handle: string) => Promise<boolean>;
}

const SILENT: Say = { promo: { enabled: false, lines: '', everyMin: 120, everyMax: 120, mode: 'fixed', order: 'sequence' }, promoLines: [], promoProblems: [], script: '', lines: [], problems: [], mention: false, noReplies: false };

const Ctx = createContext<Data | null>(null);
export const useData = () => useContext(Ctx)!;

const fresh = (iso: string) => !!iso && Date.now() - new Date(iso).getTime() < 30000;

export function DataProvider({ children }: { children: ReactNode }) {
  const hubP = usePoll(() => api.replyHub(), 2000);
  const accP = usePoll(() => api.accounts(), 2000);
  const shotP = usePoll(async () => (await desktop()?.captureStatus?.()) ?? null, 2000);
  const photoP = usePoll(async () => (await desktop()?.avatars?.('')) ?? {}, 20000);
  const hosts = useHosts();
  const salesP = usePoll(async () => ((await desktop()?.sales?.({ op: 'state' })) as { channels: string[] } | undefined)?.channels.map((h) => h.replace(/^@/, '').toLowerCase()) ?? null, 15000);
  const [busy, setBusy] = useState(false);
  const hub = hubP.data;
  const accounts = accP.data;

  // The app looks up a new channel's picture by itself: show it as soon as it is in, not at the next slow look.
  const bare = [...(hub?.extra ?? []).map((x) => x.handle), ...(accounts ?? []).map((x) => x.handle || hub?.handles[x.id] || '')]
    .map((h) => h.toLowerCase()).filter((h) => h && photoP.data && !photoP.data[h]).sort().join();
  useEffect(() => {
    if (!bare) return;
    const until = Date.now() + 3 * 60_000;
    const t = setInterval(() => { if (Date.now() < until) photoP.reload(); else clearInterval(t); }, 1500);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bare]);

  if (!hub || !accounts) {
    const e = hubP.error || accP.error;
    return e
      ? <div className="page"><div className="alert error">ติดต่อเครื่องยนต์ของแอปไม่ได้: {e}</div></div>
      : <div className="page muted">กำลังโหลด…</div>;
  }

  const reload = async () => { await Promise.all([hubP.reload(), accP.reload()]); };
  const shots = shotP.data?.lives ?? [];
  const helper = accounts.find((a) => a.id === hub.accountId);
  const signedIn = !!helper && helper.hasCookie && helper.cookieStatus !== 'expired';

  const save: Data['save'] = async (patch, ok) => {
    setBusy(true);
    try {
      await api.saveReplyHub(patch);
      if (ok) toast(ok);
      await hubP.reload();
      return true;
    } catch (e) {
      toast(errMsg(e), 'error');
      return false;
    } finally {
      setBusy(false);
    }
  };

  const set = shotP.data?.settings;
  const saveShots: Data['saveShots'] = async (handles, patch, ok) => {
    try {
      await desktop()!.captureSettings!({ ...patch, for: handles });
      toast(ok);
      return true;
    } catch (e) {
      toast(errMsg(e), 'error');
      return false;
    } finally {
      await shotP.reload();
    }
  };

  // TikTok's own sign-in is the only "key" the assistant needs.
  const signIn: Data['signIn'] = async (accountId) => {
    const b = desktop();
    if (!b) return toast('เข้าสู่ระบบ TikTok ได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
    setBusy(true);
    try {
      const id = accountId || (await api.createAccount('บัญชีผู้ช่วย')).id;
      toast('เข้าสู่ระบบ TikTok ในหน้าต่างที่เปิดขึ้น แล้วรอสักครู่', 'info');
      const r = await b.loginTikTok(id);
      if (!r.ok) throw new Error(r.error ?? 'เข้าสู่ระบบไม่สำเร็จ');
      await api.verify(id).catch(() => null);
      await api.saveReplyHub({ accountId: id });
      toast('เข้าสู่ระบบแล้ว ผู้ช่วยจะเข้าไลฟ์ด้วยบัญชีนี้');
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      await reload();
      setBusy(false);
    }
  };

  const find = desktop()?.avatars;
  const findPhoto: Data['findPhoto'] = find && (async (handle) => {
    try {
      await find(handle);
      await photoP.reload();
      return true;
    } catch (e) {
      toast(errMsg(e), 'error');
      return false;
    }
  });

  const base = (id: string, handle: string) => {
    const live = hub.live.find((l) => l.accountId === id);
    const shot = live && shots.find((s) => s.sessionId === live.sessionId);
    const host = handle ? hosts?.s?.lives.find((l) => l.now && l.handle.toLowerCase() === handle.toLowerCase()) : undefined;
    return { icon: hub.icons?.[id], photo: photoP.data?.[handle.toLowerCase()], star: !!hub.stars?.includes(id), joined: hub.channels.includes(id), say: hub.says[id] ?? SILENT, hub: live, shot, host };
  };
  const channels: Channel[] = [
    ...accounts.map((a): Channel => {
      const handle = a.handle || hub.handles[a.id] || '';
      return {
        id: a.id, name: accountTitle(a), handle, account: a, ...base(a.id, handle),
        live: !!a.live, since: a.live ? new Date(a.live.startedAt).getTime() : undefined, sessionId: a.live?.sessionId,
      };
    }),
    ...hub.extra.map((x): Channel => {
      const b = base(x.id, x.handle);
      const live = !!b.hub && (b.shot ? !!b.shot.onAir : fresh(b.hub.hubSeen));
      const since = b.shot?.startedAt ? new Date(b.shot.startedAt).getTime() : b.host?.summary.start;
      return { id: x.id, name: x.name, handle: x.handle, ...b, live, since: live ? since : undefined, sessionId: b.hub?.sessionId };
    }),
  ];

  const place = (c: Channel) => { const at = hub.order?.indexOf(c.id) ?? -1; return at < 0 ? Infinity : at; };
  channels.sort((a, b) => Number(b.star) - Number(a.star) || (place(a) === place(b) ? 0 : place(a) - place(b)));

  const posts = channels.some((c) => c.joined && ((!c.say.noReplies && c.say.lines.length > 0) || (c.say.promo.enabled && c.say.promoLines.length > 0)));
  const switchOn = (on: boolean) => {
    if (on && !signedIn) { toast('เข้าสู่ระบบ TikTok ให้ผู้ช่วยก่อน', 'info'); window.location.hash = '#/settings/helper'; return; }
    save({ enabled: on }, on ? (posts ? 'เปิดผู้ช่วยแล้ว' : 'เปิดผู้ช่วยแล้ว จะเก็บแชทและถ่ายภาพ ไม่ส่งข้อความใด ๆ') : 'ปิดผู้ช่วยแล้ว');
  };

  return (
    <Ctx.Provider value={{ hub, accounts, channels, hosts, sales: salesP.data, shots, shotSet: set && ((h) => set.own[h.toLowerCase()] ?? set.shared), saveShots, reloadShots: shotP.reload, canOpenPrivacy: !!shotP.data?.canOpenSettings, cloud: shotP.data?.cloud ?? null, helper, signedIn, busy, save, signIn, switchOn, reload, findPhoto }}>
      {children}
    </Ctx.Provider>
  );
}

/** The assistant's own account, when it is nothing but that: it belongs in the settings, not among the channels. */
export function onlyHelper(c: Channel, d: Data): boolean {
  return c.id === d.hub.accountId && !c.joined && !c.live && !!c.account && !c.account.playlistId && !c.account.hasStreamKey;
}

/** A button that opens the live's screen beside the app, with sound. */
export async function watch(c: Channel) {
  const b = desktop();
  if (!b?.monitorLive) return toast('ดูจอสดได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
  const r = await b.monitorLive(c.handle);
  if (!r.ok) toast(r.error ?? 'เปิดจอสดไม่ได้', 'error');
  else if (!c.live) toast(`ถ้า ${c.name} ยังไม่ขึ้นไลฟ์ TikTok อาจแสดงไลฟ์ของช่องอื่นแทน`, 'info');
}

export async function watchAll() {
  const b = desktop();
  if (!b?.monitorWall) return toast('ดูจอสดได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
  const r = await b.monitorWall();
  if (!r.ok) toast(r.error ?? 'เปิดจอสดไม่ได้', 'error');
}

/** Which message a live gets next (0-based), and in how many seconds (-1: not counting). */
export function nextMessage(c: Channel) {
  const { promo, promoLines } = c.say;
  const n = promoLines.length;
  if (!n || !c.hub) return null;
  const at = c.hub.promoCount % n;
  return { at, text: promoLines[at], in: promo.enabled ? c.hub.promoNextIn : -1 };
}
