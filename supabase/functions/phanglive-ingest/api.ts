// ผังไลฟ์ ingest API, without the database and storage behind it (see index.ts), so it can be tested.
//
// The desktop app sends live snapshots and comments here. No user login: each install has a random
// device id and secret. The first request of a device registers it (only the secret's SHA-256 is
// kept); after that the secret must match.
//
//   x-phang-device: <uuid>          Authorization: Bearer <64 hex secret>
//
//   POST /v1/hello                       {platform, appVersion}            → {device, registered}
//   POST /v1/comments                    {handle, live:{key, startedAt}, comments:[…]} → {inserted}
//   POST /v1/hosts                       {handle, live:{key, startedAt}, people:[{key, name, seconds, spans:[{from,to}]}]}
//        everyone's time so far in this live; replaces what was there       → {people}
//   PUT  /v1/snapshot?handle=&live=&startedAt=&takenAt=&local=YYYY-MM-DD/HH-MM-SS&video=1|0
//        body: the JPEG                                                    → {path, duplicate}
//   GET  /v1/stored?handle=              what is there now of this channel from this device
//                                        (what someone deleted is not counted)  → {snapshots, comments}

export interface Comment {
  key: string;
  at: string;
  kind: string;
  nickname: string;
  uniqueId: string;
  text: string;
  status: string;
}

/** One person's time on camera in a live (key `unknown`: everybody not on the list). */
export interface Person {
  key: string;
  name: string;
  seconds: number;
  spans: { from: string; to: string }[];
}

export interface Store {
  /** The device's stored secret hash, or null when it is new. */
  deviceHash(id: string): Promise<string | null>;
  /** Registers a device; false when too many new devices were registered lately. */
  register(id: string, hash: string, platform: string, appVersion: string): Promise<boolean>;
  seen(id: string, platform: string | null, appVersion: string | null): Promise<void>;
  /** The live's row id (creating its channel and live rows as needed). */
  live(device: string, handle: string, key: string, startedAt: string | null): Promise<number>;
  /** Inserts comments, skipping ones already there; how many were new. */
  comments(live: number, rows: Comment[]): Promise<number>;
  /** Puts these people in the place of the live's earlier ones; nobody = removes them. */
  hosts(device: string, handle: string, key: string, startedAt: string | null, people: Person[]): Promise<void>;
  /** Comments / snapshots this device sent in the last minute. */
  recent(device: string): Promise<{ comments: number; snapshots: number }>;
  /** Records a snapshot; false when it was already there. */
  snapshot(live: number, takenAt: string, path: string, bytes: number, video: boolean | null): Promise<boolean>;
  /** Snapshots older than `days` (oldest first, at most `limit`). */
  expired(days: number, limit: number): Promise<{ id: number; path: string }[]>;
  forget(ids: number[]): Promise<void>;
  /** How many of a channel's snapshot files and comments from this device are there now. */
  stored(device: string, handle: string): Promise<{ snapshots: number; comments: number }>;
}

export interface Files {
  /** Stores a JPEG; false when the path is already taken. */
  put(path: string, jpeg: Uint8Array): Promise<boolean>;
  remove(paths: string[]): Promise<void>;
}

export interface Deps { store: Store; files: Files; random?: () => number }

export const LIMITS = {
  commentsPerRequest: 1000,
  commentsPerMinute: 6000,
  snapshotsPerMinute: 30,
  snapshotBytes: 2 * 1024 * 1024,
  bodyBytes: 4 * 1024 * 1024,
  peoplePerLive: 60,
  spansPerPerson: 1000,
  keepSnapshotDays: 90,
};

const CORS = { "access-control-allow-origin": "*" };
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const SECRET = /^[0-9a-f]{64}$/;
const HANDLE = /^[A-Za-z0-9._]{1,64}$/;
const LIVE_KEY = /^[A-Za-z0-9._:-]{1,80}$/;
const LOCAL = /^(\d{4}-\d{2}-\d{2})\/(\d{2}-\d{2}-\d{2})$/;

class ApiError extends Error {
  constructor(public status: number, public code: string, message: string) { super(message); }
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { ...CORS, "content-type": "application/json; charset=utf-8" } });
}

export async function sha256hex(s: string): Promise<string> {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)));
  return Array.from(d, (x) => x.toString(16).padStart(2, "0")).join("");
}

function str(v: unknown, field: string, max: number): string {
  if (v == null) return "";
  if (typeof v !== "string") throw new ApiError(400, "bad_field", `${field} must be text`);
  return v.length > max ? v.slice(0, max) : v;
}

function date(v: unknown, field: string, required: boolean): string | null {
  if (v == null || v === "") {
    if (required) throw new ApiError(400, "bad_field", `${field} is required`);
    return null;
  }
  const d = new Date(String(v));
  if (isNaN(d.getTime())) throw new ApiError(400, "bad_field", `${field} must be a date`);
  return d.toISOString();
}

function handleOf(v: unknown): string {
  const h = String(v ?? "").replace(/^@/, "");
  if (!HANDLE.test(h)) throw new ApiError(400, "bad_field", "handle is not a TikTok handle");
  return h;
}

function liveKeyOf(v: unknown): string {
  const k = String(v ?? "");
  if (!LIVE_KEY.test(k)) throw new ApiError(400, "bad_field", "live key is not valid");
  return k;
}

async function jsonBody(req: Request): Promise<Record<string, unknown>> {
  const raw = await readCapped(req, LIMITS.bodyBytes);
  try {
    const v = JSON.parse(new TextDecoder().decode(raw));
    if (v && typeof v === "object" && !Array.isArray(v)) return v;
  } catch { /* below */ }
  throw new ApiError(400, "bad_json", "Body must be a JSON object");
}

async function readCapped(req: Request, max: number): Promise<Uint8Array> {
  if (Number(req.headers.get("content-length") ?? "0") > max) throw new ApiError(413, "too_large", "Body is too large");
  const b = new Uint8Array(await req.arrayBuffer());
  if (b.length > max) throw new ApiError(413, "too_large", "Body is too large");
  return b;
}

export function parseComments(v: unknown): Comment[] {
  if (!Array.isArray(v)) throw new ApiError(400, "bad_field", "comments must be a list");
  if (v.length > LIMITS.commentsPerRequest) throw new ApiError(400, "bad_field", `at most ${LIMITS.commentsPerRequest} comments`);
  return v.map((c, i) => {
    if (!c || typeof c !== "object") throw new ApiError(400, "bad_field", `comments[${i}] must be an object`);
    const o = c as Record<string, unknown>;
    const key = str(o.key, `comments[${i}].key`, 200);
    if (!key) throw new ApiError(400, "bad_field", `comments[${i}].key is required`);
    return {
      key,
      at: date(o.at, `comments[${i}].at`, true)!,
      kind: str(o.kind, "kind", 20),
      nickname: str(o.nickname, "nickname", 200),
      uniqueId: str(o.uniqueId, "uniqueId", 100),
      text: str(o.text, "text", 2000),
      status: str(o.status, "status", 20),
    };
  });
}

export function parsePeople(v: unknown): Person[] {
  if (!Array.isArray(v) || v.length > LIMITS.peoplePerLive) throw new ApiError(400, "bad_field", `people must be a list of at most ${LIMITS.peoplePerLive}`);
  const keys = new Set<string>();
  return v.map((p, i) => {
    const o = (p ?? {}) as Record<string, unknown>;
    const key = str(o.key, `people[${i}].key`, 65);
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(key) || keys.has(key)) throw new ApiError(400, "bad_field", `people[${i}].key is not valid`);
    keys.add(key);
    const seconds = Number(o.seconds);
    if (!Number.isInteger(seconds) || seconds < 0 || seconds > 31 * 86400) throw new ApiError(400, "bad_field", `people[${i}].seconds is not valid`);
    if (!Array.isArray(o.spans) || o.spans.length > LIMITS.spansPerPerson) throw new ApiError(400, "bad_field", `people[${i}].spans must be a list of at most ${LIMITS.spansPerPerson}`);
    const spans = o.spans.map((s) => ({ from: date(s?.from, "from", true)!, to: date(s?.to, "to", true)! }));
    return { key, name: str(o.name, `people[${i}].name`, 120), seconds, spans };
  });
}

export async function handle(req: Request, deps: Deps): Promise<Response> {
  try {
    return await route(req, deps);
  } catch (e) {
    if (e instanceof ApiError) return json({ error: { code: e.code, message: e.message } }, e.status);
    console.error("phanglive-ingest", e instanceof Error ? e.message : e);
    return json({ error: { code: "server_error", message: "Something went wrong on the server" } }, 500);
  }
}

async function device(req: Request, store: Store, hello: Record<string, unknown> | null): Promise<string> {
  const id = (req.headers.get("x-phang-device") ?? "").toLowerCase();
  const m = /^Bearer\s+(\S+)$/i.exec(req.headers.get("authorization") ?? "");
  if (!UUID.test(id) || !m || !SECRET.test(m[1])) throw new ApiError(401, "no_device", "Send x-phang-device and Authorization: Bearer <secret>");
  const hash = await sha256hex(m[1]);
  const known = await store.deviceHash(id);
  if (known == null) {
    if (!hello) throw new ApiError(401, "unknown_device", "Say /v1/hello first");
    const ok = await store.register(id, hash, str(hello.platform, "platform", 20), str(hello.appVersion, "appVersion", 20));
    if (!ok) throw new ApiError(429, "busy", "Too many new devices right now, try again later");
    return id;
  }
  if (known !== hash) throw new ApiError(401, "bad_secret", "This device's secret does not match");
  return id;
}

async function route(req: Request, deps: Deps): Promise<Response> {
  const { store, files } = deps;
  const url = new URL(req.url);
  const at = url.pathname.indexOf("/phanglive-ingest");
  const path = (at >= 0 ? url.pathname.slice(at + "/phanglive-ingest".length) : url.pathname).replace(/\/+$/, "") || "/";
  const m = req.method;

  if (path === "/v1/hello" && m === "POST") {
    const b = await jsonBody(req);
    const id = await device(req, store, b);
    await store.seen(id, str(b.platform, "platform", 20) || null, str(b.appVersion, "appVersion", 20) || null);
    return json({ device: id, ok: true });
  }

  if (path === "/v1/comments" && m === "POST") {
    const b = await jsonBody(req);
    const id = await device(req, store, null);
    const live = (b.live ?? {}) as Record<string, unknown>;
    const rows = parseComments(b.comments);
    const recent = await store.recent(id);
    if (recent.comments + rows.length > LIMITS.commentsPerMinute) throw new ApiError(429, "slow_down", "Too many comments this minute");
    const liveId = await store.live(id, handleOf(b.handle), liveKeyOf(live.key), date(live.startedAt, "live.startedAt", false));
    const inserted = rows.length ? await store.comments(liveId, rows) : 0;
    await store.seen(id, null, null);
    return json({ inserted, received: rows.length });
  }

  if (path === "/v1/hosts" && m === "POST") {
    const b = await jsonBody(req);
    const id = await device(req, store, null);
    const live = (b.live ?? {}) as Record<string, unknown>;
    const people = parsePeople(b.people);
    await store.hosts(id, handleOf(b.handle), liveKeyOf(live.key), date(live.startedAt, "live.startedAt", false), people);
    await store.seen(id, null, null);
    return json({ people: people.length });
  }

  if (path === "/v1/stored" && m === "GET") {
    const id = await device(req, store, null);
    return json(await store.stored(id, handleOf(url.searchParams.get("handle"))));
  }

  if (path === "/v1/snapshot" && m === "PUT") {
    const q = url.searchParams;
    const id = await device(req, store, null);
    const handle = handleOf(q.get("handle"));
    const liveKey = liveKeyOf(q.get("live"));
    const takenAt = date(q.get("takenAt"), "takenAt", true)!;
    const local = LOCAL.exec(q.get("local") ?? "");
    if (!local) throw new ApiError(400, "bad_field", "local must be YYYY-MM-DD/HH-MM-SS");
    const jpeg = await readCapped(req, LIMITS.snapshotBytes);
    if (jpeg.length < 4 || jpeg[0] !== 0xff || jpeg[1] !== 0xd8) throw new ApiError(400, "not_jpeg", "Body must be a JPEG");
    const recent = await store.recent(id);
    if (recent.snapshots >= LIMITS.snapshotsPerMinute) throw new ApiError(429, "slow_down", "Too many snapshots this minute");
    const liveId = await store.live(id, handle, liveKey, date(q.get("startedAt"), "startedAt", false));
    const object = `${id}/@${handle}/${local[1]}/${local[2]}.jpg`;
    const fresh = await files.put(object, jpeg);
    const video = q.get("video") === "1" ? true : q.get("video") === "0" ? false : null;
    const recorded = await store.snapshot(liveId, takenAt, object, jpeg.length, video);
    await store.seen(id, null, null);
    // Now and then, drop snapshots past the keeping time (no scheduler in this project).
    if ((deps.random ?? Math.random)() < 0.02) await expire(deps).catch((e) => console.error("expire", e));
    return json({ path: object, duplicate: !fresh || !recorded });
  }

  throw new ApiError(404, "not_found", "No such endpoint");
}

export async function expire(deps: Deps): Promise<number> {
  const old = await deps.store.expired(LIMITS.keepSnapshotDays, 200);
  if (!old.length) return 0;
  await deps.files.remove(old.map((o) => o.path));
  await deps.store.forget(old.map((o) => o.id));
  return old.length;
}
