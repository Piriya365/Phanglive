// Thin client for the local engine. Same origin: the engine serves this UI.

export interface System {
  version: string; dataDir: string; ffmpeg: string; ffmpegFound: boolean; ffprobe: string; ffmpegPath: string; liveCount: number;
  /** The Christmas look is wanted (it only shows in December). */
  festive: boolean;
}

export interface LiveStatus {
  sessionId: string;
  accountId: string;
  state: 'starting' | 'live';
  startedAt: string;
  clipIndex: number;
  clipCount: number;
  clipName: string;
  clipOffset: number;
  clipDuration: number;
  loops: number;
  pinned: string;
  nextPin: string;
  nextPinIn: number;
}

export interface Account {
  id: string;
  name: string;
  nickname: string;
  handle: string;
  uid: string;
  hasCookie: boolean;
  cookieStatus: 'none' | 'unknown' | 'ok' | 'expired';
  verifiedAt: string;
  rtmpUrl: string;
  hasStreamKey: boolean;
  title: string;
  playlistId: string;
  encodeMode: 'copy' | 'encode';
  targetMode: 'rtmp' | 'test';
  autoStopSeconds: number | null;
  autoRestartSeconds: number | null;
  createdAt: string;
  live: LiveStatus | null;
  nextRestartAt: string;
  clipCount: number;
  playlistName: string;
}

export interface AccountOptions {
  proxyUrl: string;
  keywordReply: boolean;
  aiReply: boolean;
  aiNotes: string;
  aiBanned: string;
  autoPin: boolean;
  silenceStop: boolean;
  overlay: { path: string; pos: string; scale: number; opacity: number };
}

export interface Product {
  accountId: string;
  productId: string;
  title: string;
  price: string;
  image: string;
}

export interface ChatMsg {
  id: string;
  user: string;
  uniqueId?: string;
  text: string;
  at: string;
  kind: 'viewer' | 'reply';
  source?: string;
  status?: string;
  note?: string;
}

export interface RoomState {
  sessionId: string;
  roomId: string;
  viewers: number;
  totalUsers: number;
  peakViewers: number;
  gmv: number;
  gmvText: string;
  gmvAt: string;
  pinned: string;
  aiStatus: string;
  keeperSeen: string;
  chat: ChatMsg[];
  chatCount: number;
  repliesSent: number;
  repliesFailed: number;
  pendingReplies: number;
  replyVia: string;
  hubSeen: string;
  hubNote: string;
}

export interface HubLine {
  line: number;
  keywords: string[];
  replies: string[];
}

export interface HubProblem {
  line: number;
  message: string;
}

/** What the shop says in the lives of one channel. */
export interface Say {
  promo: { enabled: boolean; lines: string; everyMin: number; everyMax: number; mode: 'random' | 'fixed'; order: 'random' | 'sequence' };
  promoLines: string[];
  promoProblems: HubProblem[];
  script: string;
  lines: HubLine[];
  problems: HubProblem[];
  mention: boolean;
  noReplies: boolean;
}

export interface ReplyHub {
  enabled: boolean;
  accountId: string;
  account: { id: string; name: string; handle: string; nickname: string; hasCookie: boolean; cookieStatus: string } | null;
  channels: string[];
  handles: Record<string, string>;
  /** Channel id → the picture picked for it (see `TILES`). */
  icons: Record<string, string>;
  /** Channel ids as the seller put them; the rest come after. */
  order: string[];
  /** Channel ids with a star: always first. */
  stars: string[];
  extra: { id: string; name: string; handle: string; addedAt: string }[];
  monitor: { id: string; name: string; handle: string; external: boolean; live: boolean }[];
  /** Channel id → what is said there; every channel has one. */
  says: Record<string, Say>;
  promoSample: string;
  promoMinFloor: number;
  promoMaxCeil: number;
  gapSeconds: number;
  gapMin: number;
  gapMax: number;
  sample: string;
  live: {
    external: boolean;
    accountId: string;
    sessionId: string;
    handle: string;
    nickname: string;
    chatCount: number;
    repliesSent: number;
    repliesFailed: number;
    pending: number;
    hubSeen: string;
    hubNote: string;
    promoCount: number;
    promoNextIn: number;
  }[];
}

export interface HubTestRow {
  comment: string;
  keyword?: string;
  line?: number;
  reply?: string;
  skipped?: string;
}

export interface TelegramCfg {
  configured: boolean;
  botName: string;
  chatId: string;
  chatTitle: string;
  events: Record<string, boolean>;
}

export interface AICfg {
  baseUrl: string;
  model: string;
  hasKey: boolean;
}

export interface Video {
  id: string;
  filename: string;
  path: string;
  sizeBytes: number;
  duration: number;
  width: number;
  height: number;
  vcodec: string;
  acodec: string;
  hasThumb: boolean;
  missing: boolean;
  usedIn: number;
  createdAt: string;
  prepareState: string;
  prepareError: string;
}

export interface PinCue {
  id?: string;
  product: string;
  offsetSeconds: number;
  durationSeconds: number;
  productId?: string;
}

export interface PlaylistItem {
  id: string;
  videoId: string;
  filename: string;
  duration: number;
  hasThumb: boolean;
  cues: PinCue[];
}

export interface Playlist {
  id: string;
  name: string;
  createdAt: string;
  items: PlaylistItem[];
  duration: number;
  usedBy: string[];
}

export interface Rule {
  id: string;
  keyword: string;
  response: string;
  matchType: 'contains' | 'exact';
  enabled: boolean;
}

export interface SessionRow {
  id: string;
  accountId: string;
  accountName: string;
  playlistName: string;
  state: 'starting' | 'live' | 'stopped' | 'error';
  startedAt: string;
  endedAt: string;
  endReason: string;
  clipsPlayed: number;
  pinsFired: number;
  seconds: number;
  chatCount: number;
  repliesSent: number;
  viewersPeak: number;
  gmv: string;
}

export interface SessionLog {
  at: string;
  level: string;
  stage: string;
  message: string;
}

export interface Summary {
  days: number;
  sessions: number;
  seconds: number;
  errors: number;
  clips: number;
  pins: number;
  series: { date: string; seconds: number }[];
}

export interface ApiResult {
  status: number;
  finalUrl: string;
  contentType: string;
  loggedOut: boolean;
  body: string;
  truncated: boolean;
  elapsedMs: number;
}

export class ApiError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

/** Sent to the window when something was changed: every page on screen asks again. */
export const CHANGED = 'phang-changed';
let telling: ReturnType<typeof setTimeout> | undefined;
export function changed() {
  clearTimeout(telling);
  telling = setTimeout(() => window.dispatchEvent(new Event(CHANGED)), 50);
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  if (method !== 'GET') changed();
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    const e = data?.error;
    throw new ApiError(e?.code ?? 'UNKNOWN', e?.message ?? `ทำรายการไม่สำเร็จ (HTTP ${res.status})`);
  }
  return data as T;
}

export const api = {
  system: () => call<System>('GET', '/system'),
  saveSettings: (s: Record<string, string>) => call('PUT', '/settings', s),

  accounts: () => call<{ items: Account[] }>('GET', '/accounts').then((r) => r.items),
  account: (id: string) => call<Account>('GET', `/accounts/${id}`),
  createAccount: (name: string) => call<Account>('POST', '/accounts', { name }),
  updateAccount: (id: string, patch: Record<string, unknown>) => call<Account>('PUT', `/accounts/${id}`, patch),
  deleteAccount: (id: string) => call<void>('DELETE', `/accounts/${id}`),
  setCookie: (id: string, cookie: string) =>
    call<{ account: Account; status?: string; profile?: { nickname: string; handle: string } | null; http?: ApiResult }>('POST', `/accounts/${id}/cookie`, { cookie, verify: true }),
  clearCookie: (id: string) => call<Account>('DELETE', `/accounts/${id}/cookie`),
  verify: (id: string) =>
    call<{ account: Account; status: string; profile: { nickname: string; handle: string; uid: string } | null; http: ApiResult }>('POST', `/accounts/${id}/verify`),
  apiCall: (id: string, url: string, withCookie = true) => call<ApiResult>('POST', `/accounts/${id}/api-call`, { url, withCookie }),
  startLive: (id: string) => call<{ sessionId: string; warnings: string[] | null }>('POST', `/accounts/${id}/live`),
  stopLive: (id: string) => call<void>('DELETE', `/accounts/${id}/live`),

  rules: (id: string) => call<{ items: Rule[] }>('GET', `/accounts/${id}/keyword-rules`).then((r) => r.items),
  createRule: (id: string, r: Partial<Rule>) => call<Rule>('POST', `/accounts/${id}/keyword-rules`, r),
  updateRule: (r: Rule) => call<Rule>('PUT', `/keyword-rules/${r.id}`, r),
  deleteRule: (rid: string) => call<void>('DELETE', `/keyword-rules/${rid}`),
  testRules: (id: string, message: string) => call<{ match: Rule | null }>('POST', `/accounts/${id}/keyword-test`, { message }),

  sessions: (accountId?: string) =>
    call<{ items: SessionRow[] }>('GET', `/sessions${accountId ? `?account=${accountId}` : ''}`).then((r) => r.items),
  summary: (days: number) => call<Summary>('GET', `/sessions/summary?days=${days}`),
  session: (sid: string) => call<{ session: SessionRow; logs: SessionLog[] }>('GET', `/sessions/${sid}`),

  videos: () => call<{ items: Video[]; totalBytes: number }>('GET', '/videos'),
  importVideos: (paths: string[], copy: boolean) =>
    call<{ results: { path: string; id?: string; error?: string }[] }>('POST', '/videos/import', { paths, copy }),
  deleteVideo: (vid: string) => call<void>('DELETE', `/videos/${vid}`),

  options: (id: string) => call<AccountOptions>('GET', `/accounts/${id}/options`),
  saveOptions: (id: string, patch: Partial<AccountOptions>) => call<AccountOptions>('PUT', `/accounts/${id}/options`, patch),
  setOverlay: (id: string, path: string) => call<AccountOptions>('POST', `/accounts/${id}/overlay`, { path }),
  clearOverlay: (id: string) => call<AccountOptions>('DELETE', `/accounts/${id}/overlay`),
  products: (id: string) => call<{ items: Product[] }>('GET', `/accounts/${id}/products`).then((r) => r.items),
  allProducts: () => call<{ items: Product[] }>('GET', '/products').then((r) => r.items),
  clearProducts: (id: string) => call<void>('DELETE', `/accounts/${id}/products`),
  room: (sid: string) => call<RoomState>('GET', `/live/${sid}/room`),
  roomReply: (sid: string, text: string) => call('POST', `/live/${sid}/reply`, { text }),
  roomPin: (sid: string, productId: string, op: 'pin' | 'unpin') => call('POST', `/live/${sid}/pin`, { productId, op }),
  playlistRules: (pid: string) => call<{ items: Rule[] }>('GET', `/playlists/${pid}/keyword-rules`).then((r) => r.items),
  createPlaylistRule: (pid: string, r: Partial<Rule>) => call<Rule>('POST', `/playlists/${pid}/keyword-rules`, r),
  telegram: () => call<TelegramCfg>('GET', '/telegram'),
  saveTelegram: (patch: Record<string, unknown>) => call<TelegramCfg>('PUT', '/telegram', patch),
  discoverTelegram: () => call<{ chats: { id: string; title: string; type: string }[] }>('POST', '/telegram/discover'),
  testTelegram: () => call('POST', '/telegram/test'),
  ai: () => call<AICfg>('GET', '/ai'),
  saveAI: (patch: Record<string, unknown>) => call<AICfg>('PUT', '/ai', patch),
  tryAI: (accountId: string, question: string) => call<{ replies: { reply: string; topic: string }[] }>('POST', '/ai/try', { accountId, question }),
  replyHub: () => call<ReplyHub>('GET', '/reply-hub'),
  saveReplyHub: (patch: Record<string, unknown>) => call<ReplyHub>('PUT', '/reply-hub', patch),
  addHubChannel: (c: { kind: 'app' | 'external'; name: string; handle: string; owned?: boolean }) => call<ReplyHub>('POST', '/reply-hub/channels', c),
  editHubChannel: (id: string, c: { name: string; handle: string; owned?: boolean }) => call<ReplyHub>('PUT', `/reply-hub/channels/${id}`, c),
  removeHubChannel: (id: string) => call<ReplyHub>('DELETE', `/reply-hub/channels/${id}`),
  testReplyHub: (channel: string, comments: string, script?: string, name?: string) =>
    call<{ results: HubTestRow[]; problems: HubProblem[]; lineCount: number }>('POST', '/reply-hub/test', { channel, comments, script, name }),
  checkPromo: (promoLines: string) =>
    call<{ promoProblems: HubProblem[]; promoCount: number }>('POST', '/reply-hub/test', { comments: '', promoLines }),
  promoNow: (channel: string) => call<{ sent: number; waiting: number }>('POST', '/reply-hub/promo/now', { channel }),
  audit: () => call<{ items: { at: string; action: string; detail: string }[] }>('GET', '/audit').then((r) => r.items),
  prepareVideo: (vid: string) => call('POST', `/videos/${vid}/prepare`),

  playlists: () => call<{ items: Playlist[] }>('GET', '/playlists').then((r) => r.items),
  createPlaylist: (name: string) => call<{ id: string }>('POST', '/playlists', { name }),
  renamePlaylist: (pid: string, name: string) => call('PUT', `/playlists/${pid}`, { name }),
  deletePlaylist: (pid: string) => call<void>('DELETE', `/playlists/${pid}`),
  addItems: (pid: string, videoIds: string[]) => call<void>('POST', `/playlists/${pid}/items`, { videoIds }),
  reorder: (pid: string, itemIds: string[]) => call<void>('PUT', `/playlists/${pid}/order`, { itemIds }),
  removeItem: (iid: string) => call<void>('DELETE', `/playlist-items/${iid}`),
  putCues: (iid: string, cues: PinCue[]) => call<{ cues: PinCue[] }>('PUT', `/playlist-items/${iid}/pin-cues`, { cues }),
};

// The desktop shell (Electron preload) — undefined in a plain browser.
export interface DesktopBridge {
  pickVideos: () => Promise<string[]>;
  loginTikTok: (accountId: string) => Promise<{ ok: boolean; error?: string; cookieCount?: number }>;
  logoutTikTok: (accountId: string) => Promise<void>;
  importProducts: (accountId: string) => Promise<{ ok: boolean; count?: number; error?: string }>;
  pickImage: () => Promise<string>;
  showReplyHub?: (sessionId: string) => Promise<{ ok: boolean; visible?: boolean; error?: string }>;
  monitorLive?: (handle: string) => Promise<{ ok: boolean; error?: string }>;
  monitorWall?: () => Promise<{ ok: boolean; count?: number; error?: string }>;
  fetchStreamKey: (accountId: string) => Promise<{ ok: boolean; server?: string; keyHint?: string; error?: string; partial?: boolean }>;
  /** Opens the app's data folder, or with `true` the folder of its log files. */
  openDataFolder: (logs?: boolean) => Promise<string | void>;
  openExternal: (url: string) => Promise<void>;
  /** Opens the folder of live snapshots (one every 30 s); returns "" or an error text. New in the Tauri build. */
  openCaptures?: (handle: string) => Promise<string>;
  /** Changes the snapshot settings of the channels in `for` (@names); with `like`, they are first set like that channel. */
  captureSettings?: (patch: CapturePatch & { for: string[] }) => Promise<CaptureState>;
  /** Folder dialog for where a channel's snapshots go; nothing changes when cancelled or not writable. New in the Tauri build. */
  pickCaptureFolder?: (handle: string) => Promise<CaptureState & { cancelled?: boolean; error?: string; permission?: boolean }>;
  /** How each live's snapshots are going. New in the Tauri build. */
  captureStatus?: () => Promise<{
    lives: CaptureLiveStatus[]; canOpenSettings: boolean; cloud?: CloudStatus;
    /** Per channel (lower-case @name); the others follow `shared`. */
    settings?: { shared: CaptureState; own: Record<string, CaptureState> };
  }>;
  /** How many snapshots are in a channel's folder now, or with `server` how many it has there (and comments). Null: can't be told. */
  stored?: (handle: string, server?: boolean) => Promise<{ snapshots: number; comments?: number } | null>;
  /** The last snapshot of a live: base64 JPEG, where the video is in it (shares: left, top, width, height), ms since 1970. */
  lastSnapshot?: (sessionId: string) => Promise<{ jpeg: string; area: [number, number, number, number] | null; at: number } | null>;
  /** The channels' TikTok pictures: lower-case @name → data address. With a @name, that one is looked up again first. */
  avatars?: (handle: string) => Promise<Record<string, string>>;
  /** Opens the system page where the app is allowed to use a folder (macOS); whether it could. */
  openPrivacySettings?: () => Promise<boolean>;
  /** Saves every comment of a live as CSV (save dialog). New in the Tauri build. */
  saveComments?: (sessionId: string, handle: string) => Promise<{ ok: boolean; path?: string; count?: number; cancelled?: boolean; error?: string }>;
  /** Who is on camera (the "คนไลฟ์" page). New in the Tauri build. */
  hosts?: (request: HostsRequest) => Promise<unknown>;
  /** What sold when in a followed live (Partner Center), and following a channel. New in the Tauri build. */
  sales?: (request: SalesRequest) => Promise<unknown>;
  /** Auto-update (Tauri build): current state, check now, install the version on offer. */
  updateState?: () => Promise<UpdateState>;
  updateCheck?: () => Promise<UpdateState>;
  updateInstall?: () => Promise<{ ok: boolean; error?: string }>;
}

export type SalesRequest =
  | { op: 'state' /** answers { channels: string[] }: the ones followed */ }
  | { op: 'channel'; /** answers SalesChannel */ handle: string; /** the room of the live to send whole; none given: the newest, '': none */ open?: string; /** every live, not only the latest */ all?: boolean }
  | { op: 'said'; /** answers string | null: what was said before the sale at `at` */ handle: string; room: string; at: number }
  | { op: 'follow'; handle: string; on: boolean }
  /** Turn sound into text after the live, not during it (a slow computer). */
  | { op: 'speechLater'; on: boolean }
  | { op: 'words'; fixes: SalesFix[]; hints: string[] }
  /** `logOut`: forgets the Partner Center login on this computer; nothing is kept of new lives until the next one. */
  | { op: 'showLogin' | 'logOut' | 'openSpeechSettings' }
  | { op: 'forget'; handle: string; /** only this live */ room?: string }
  /** Opens the live's GMV page of Partner Center in a window. */
  | { op: 'showDashboard'; room: string };

export interface SalesMoment {
  at: number;
  items: SalesItem[];
  gmv: number;
  pinned: string | null;
  heard: boolean;
  /** In the 3 minutes before, each of `items` was: spoken of, only pinned, neither, or no sound to
   *  tell from. What sold in the same minute for another reason is one of its own (same `at`). */
  verdict: 'said' | 'pinned' | 'own' | 'unknown';
  /** There is text of what was said before it (op `said`). */
  spoken: boolean;
  /** Where the host named the product `of` (its id). */
  quote: { of: string; before: string; word: string; after: string } | null;
  /** Who was on camera when it sold (empty if not known). */
  hosts: string[];
}

/** A live in the list. `gmv`: all of it, as Partner Center showed it last (also after the live). */
export interface SalesBrief { room: string; from: number; to: number; ended: boolean; gmv: number }

export interface SalesLive {
  file: string;
  handle: string;
  room: string;
  from: number;
  to: number;
  ended: boolean;
  gmv: number;
  items: number;
  heardMinutes: number;
  /** Sound kept for after the live that is not text yet. */
  waitingMinutes: number;
  speechOff: string | null;
  moments: SalesMoment[];
  /** The whole live's GMV on Partner Center's last look, and when the app began to watch. */
  gmvLive: number;
  gmvAtStart: number;
  watchedFrom: number;
  /** How much the GMV rose in each 5 minutes (start of each, baht) while the app watched. */
  trend: [number, number][];
  /** When the app did not watch in between, from and to. */
  away: [number, number][];
  viewers: number;
  peakViewers: number;
  /** Every product pinned in the live, longest pinned first. */
  pinned: SalesPin[];
  /** The live read again after it was over: what is bought later from its links counts too. */
  later: SalesLater | null;
  /** When that is done next; null: no more. */
  againAt: number | null;
}

export interface SalesItem { id: string; name: string; n: number; gmv: number }

export interface SalesLater {
  /** When it was read, and when the live was over. */
  at: number;
  over: number;
  /** Baht bought after the live (they are in `gmvLive`); 0 also when nobody watched as it ended,
   *  so that what came since may have sold during the live. */
  gmv: number;
  /** How many pieces that is (0: not known), and which, if known. */
  n: number;
  items: SalesItem[];
  /** All that was bought from the live, by product. */
  products: SalesItem[];
}

export interface SalesPin {
  id: string;
  name: string;
  times: number;
  minutes: number;
  /** Sold while pinned (as the app saw it). */
  soldN: number;
  soldGmv: number;
  /** Pinned for some time while the app watched. */
  watched: boolean;
}

/** A word the recognizer writes wrong, and what was said. */
export interface SalesFix {
  from: string;
  to: string;
}

export interface SalesChannel {
  on: boolean;
  /** This computer can turn speech into text (macOS), and what the seller answered when asked. */
  speech: boolean;
  speechAccess: 'allowed' | 'ask' | 'denied';
  /** Why sound does not become text now (it is kept, and tried again later); null: it does. */
  speechProblem: string | null;
  /** Turn sound into text only after the live (this computer, every channel). */
  speechLater: boolean;
  /** Words put right in what was said, and words given to the recognizer (every channel). */
  fixes: SalesFix[];
  hints: string[];
  /** Partner Center wants a login. */
  login: boolean;
  /** It was logged in at the last look, maybe before this start. */
  loggedIn: boolean;
  listedAt: number;
  /** Followed and on air now. */
  live: boolean;
  /** Newest first. */
  lives: SalesBrief[];
  /** The one asked for. */
  open: SalesLive | null;
  /** Older lives are kept but not sent. */
  more: boolean;
}

export type HostsRequest =
  | { op: 'state'; /** every live, not only the latest */ all: boolean }
  | { op: 'channel'; handle: string; on: boolean }
  | { op: 'times'; /** answers [from, to][] over every live of the channel kept here */ host: string; handle: string }
  | { op: 'addHost'; name: string; consent: boolean; /** the channel they are looked for on */ handle: string }
  | { op: 'hostChannel'; host: string; handle: string; on: boolean }
  | { op: 'removeHost'; host: string }
  | { op: 'addPhoto'; host: string; /** base64 */ jpeg: string }
  | { op: 'removePhoto' | 'photo'; photo: string }
  | { op: 'recheck' | 'removeLive' | 'removeRecap'; live: string }
  | { op: 'recaps'; /** answers RecapsState */ handle: string; all: boolean }
  | { op: 'recapShot'; /** answers a base64 JPEG kept here from between from and to (ms), or null */ handle: string; from: number; to: number }
  | { op: 'syncStart'; consent: boolean }
  | { op: 'syncJoin'; code: string; consent: boolean }
  | { op: 'syncStop'; /** delete the shared list, for every computer */ wipe: boolean };

/** What a live was like; written down while it is on. Times are ms since 1970. */
export interface LiveRecap {
  live: string;
  from: number;
  to: number;
  on: boolean;
  comments: number;
  /** How many people wrote them. */
  writers: number;
  /** Minutes a bar. */
  step: number;
  /** `v`: how many watched on average, when the live data said. */
  bars: { t: number; n: number; v?: number }[];
  /** The stretch with the most comments. */
  peak: [number, number] | null;
  /** Most asked first. */
  topics: { key: string; n: number; examples: string[] }[];
  /** Comments a minute, the whole live. */
  perMinute: number;
  /** How many watched, when the live data said. */
  watched: { most: number; mostAt: number; average: number } | null;
  /** The stretch that lost the most of those watching. */
  drop: [number, number] | null;
  /** While it is on: what was asked in the last 30 minutes, newest first. */
  questions: { k: string; at: number; t: string; topics: string[] }[];
  /** Who was on camera, longest first, whichever computer saw them, with what it was like then; and during `peak` and `drop`. */
  people: { id: string; ms: number; spans: [number, number][]; comments: number; perMinute: number; watching: number | null; perHundred: number | null }[];
  peakPeople: string[];
  dropPeople: string[];
}
export interface RecapsState { lives: LiveRecap[]; more: boolean }

/** Times are ms since 1970. */
export interface HostLive {
  live: string;
  handle: string;
  /** What the last look at the video showed, when the live is on now. */
  now?: { t: number; hosts: string[]; unknown: number; black: boolean; why?: string | null } | null;
  /** The channel's people or their photos changed after this live was looked at. */
  stale: boolean;
  /** Older lives: snapshots still on this computer (they can be looked at again). */
  pictures: number;
  summary: {
    start: number; end: number; ms: number; snapshots: number; black: number; noFace: number; most: number;
    people: { id: string; ms: number; spans: [number, number][] }[];
    unknownMs: number; unknownSpans: [number, number][]; unknownMost: number;
  };
}

export interface HostsState {
  channels: string[];
  /** `channels`: lower case, where this person is looked for. */
  hosts: { id: string; name: string; consentAt: string; photos: string[]; channels: string[] }[];
  /** Each channel's latest ones. */
  lives: HostLive[];
  /** Channels (lower case) with older lives than these. */
  more: string[];
  /** Time on camera (ms) today, in the last 7 days and this month, on every computer with the same list; `handle` in lower case. */
  hours: { handle: string; host: string; today: number; week: number; month: number }[];
  /** The pieces behind `hours` from midnight on. */
  today: { handle: string; host: string; spans: [number, number][] }[];
  recheck: { live: string; done: number; total: number; running: boolean; error?: string | null };
  error?: string | null;
  /** The same list on several computers. */
  sync: {
    available: boolean;
    /** Null: off. */
    code: string | null;
    lastAt: number | null;
    error: string | null;
    /** Another computer deleted the shared list. */
    ended: boolean;
    /** Photos still to come. */
    waiting: number;
    /** Other computers whose times are counted too. */
    computers: number;
  };
}

export interface UpdateState {
  phase: 'idle' | 'checking' | 'upToDate' | 'available' | 'downloading' | 'installing' | 'error' | 'unsupported';
  current: string;
  latest?: string | null;
  notes?: string | null;
  percent?: number | null;
  error?: string | null;
  /** The version another computer with the sync code asked this one to install. */
  asked?: string | null;
  /** When that starts (ms since 1970), once it is about to. */
  askedAt?: number | null;
}

/** One channel's snapshot settings. */
export interface CaptureSettings {
  enabled: boolean;
  everySeconds: number;
  /** 0 = keep until the seller deletes them. */
  keepDays: number;
  /** The folder the seller picked; null = the app's own folder. Can only be cleared (null) here. */
  customFolder: string | null;
  /** Keep a copy of each snapshot on this computer (they always go to the cloud when it is on). */
  keepLocal: boolean;
}

/** Sending snapshots and comments to the developer's Supabase. */
export interface CloudStatus {
  enabled: boolean;
  pending: number;
  sentSnapshots: number;
  sentComments: number;
  lastSentAt?: string | null;
  error?: string | null;
}

export interface CaptureLiveStatus {
  handle: string;
  sessionId: string;
  count: number;
  lastAt?: string | null;
  /** Whether the last snapshot had the live video in it. */
  video?: boolean | null;
  /** The last snapshot went to the app's folder because the picked one failed. */
  fallback: boolean;
  problem?: 'permission' | 'missing' | 'write' | 'snapshot' | 'elsewhere' | null;
  /** A channel added by @handle that is not live now: no snapshots until it is. */
  waiting?: boolean;
  /** The live plays but TikTok sends this page no chat. */
  noChat?: boolean;
  /** The channel is live now. */
  onAir?: boolean;
  /** When the app first saw this broadcast; only for channels added by @handle. */
  startedAt?: string | null;
  error?: string | null;
}

export type CapturePatch = Partial<CaptureSettings> & { like?: string };
export type CaptureState = CaptureSettings & { /** Where snapshots go now. */ folder: string };

declare global {
  interface Window {
    phang?: DesktopBridge;
  }
}

export const desktop = (): DesktopBridge | undefined => window.phang;
