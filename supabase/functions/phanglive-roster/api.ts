// ผังไลฟ์ roster API, without the database behind it (see index.ts), so it can be tested.
//
// Computers that hold the same sync code keep one list of hosts here. The app makes three things
// out of the code: the roster's id, a token, and the key everything is encrypted with. Only the
// first two are ever sent; what is stored can't be read here.
//
//   x-phang-roster: <64 hex id>     Authorization: Bearer <64 hex token>
//
//   GET    /v1/roster?rev=<the one I have>   → {rev, same: true} | {rev, body (base64), photos: [id]}
//   PUT    /v1/roster   {rev, body, photos}  → {rev}   rev 0 makes it; 409 when someone was first;
//          photos that left the list are deleted
//   DELETE /v1/roster                        → {ok}    the list and all its photos
//   GET    /v1/photo/<32 hex>                → the encrypted bytes
//   PUT    /v1/photo/<32 hex>                → {ok}    before the list that has it
//
// Each computer also says which device it is for phanglive-ingest, and gets the times (host_times)
// the others with the same code sent there: who by id, when, on which channel; no names.
//
//   x-phang-device: <uuid>          x-phang-device-secret: <64 hex>
//
//   GET    /v1/times?from=<ms>&have=<tag>    → {tag, same: true} | {tag, computers, times: [{handle, host, at, spans: [[ms, ms]]}]}
//          lives that began at `from` or later; the computer is one of the list's from then on
//          and update: {to, at} when it was asked to install a newer version than it says it has
//          (x-phang-version: 1.2.3)
//   DELETE /v1/device                        → {ok}    no longer
//   POST   /v1/update   {to, state, note}    → {ok}    how it goes: waiting | installing | failed
//
// Any computer with the code may ask the others to install a version (the app takes only signed
// ones, from its own release feed):
//
//   GET    /v1/team                          → {computers: [{id, me, version, seen, update}]}   id: its first 8
//   POST   /v1/team/update   {to, ids | null} → {asked: n}   null: every other computer
//   DELETE /v1/team/update                   → {ok}    asks nobody any more

export interface Roster { hash: string; rev: number; photos: string[] }

/** One person's time in one live that another computer watched. */
export interface Time { handle: string; host: string; /** When the live began, ms. */ at: number; spans: [number, number][] }

/** `at`: when it was asked, ms. */
export interface Order { to: string; at: number }

/** One computer with the code, as `/v1/team` shows it. */
export interface Computer {
  id: string;
  version: string | null;
  /** ms */
  seen: number | null;
  update: (Order & { state: string; note: string | null }) | null;
}

export interface Store {
  roster(id: string): Promise<Roster | null>;
  body(id: string): Promise<{ rev: number; body: Uint8Array; photos: string[] } | null>;
  /** False when there are too many new ones, or when it is there already. */
  create(id: string, hash: string, body: Uint8Array): Promise<boolean>;
  /** Replaces revision `rev`, and deletes `drop`; false when it isn't at `rev` any more. */
  save(id: string, rev: number, body: Uint8Array, photos: string[], drop: string[]): Promise<boolean>;
  remove(id: string): Promise<void>;
  /** Which photos are stored. */
  stored(id: string): Promise<string[]>;
  photo(id: string, photo: string): Promise<Uint8Array | null>;
  putPhoto(id: string, photo: string, body: Uint8Array): Promise<void>;
  /** The secret's hash of a device phanglive-ingest knows. */
  device(device: string): Promise<string | null>;
  /** The computer is one of the list's, and has this version when it says so. What another list asked of it is gone. */
  link(id: string, device: string, version: string | null): Promise<void>;
  /** What a computer of the list was asked to install. */
  order(id: string, device: string): Promise<Order | null>;
  report(id: string, device: string, to: string, state: string, note: string | null): Promise<void>;
  team(id: string): Promise<Computer[]>;
  /** `to` null: nothing any more. Gives how many. */
  ask(id: string, devices: string[], to: string | null): Promise<number>;
  unlink(id: string, device: string): Promise<void>;
  /** The list's other computers, and something that changes whenever `times` does. */
  others(id: string, device: string, from: number): Promise<{ computers: number; tag: string }>;
  times(id: string, device: string, from: number): Promise<Time[]>;
}

export const LIMITS = { photos: 500, photoBytes: 1536 * 1024, bodyBytes: 4 * 1024 * 1024 };

const HEX64 = /^[0-9a-f]{64}$/;
const PHOTO = /^[0-9a-f]{32}$/;
const VERSION = /^\d{1,5}\.\d{1,5}\.\d{1,5}$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

class ApiError extends Error {
  constructor(public status: number, public code: string, message: string) { super(message); }
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });

export async function sha256hex(s: string): Promise<string> {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)));
  return Array.from(d, (x) => x.toString(16).padStart(2, "0")).join("");
}

function toBase64(b: Uint8Array): string {
  let s = "";
  for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode(...b.subarray(i, i + 0x8000));
  return btoa(s);
}

async function readCapped(req: Request, max: number): Promise<Uint8Array> {
  if (Number(req.headers.get("content-length") ?? "0") > max) throw new ApiError(413, "too_large", "Body is too large");
  const b = new Uint8Array(await req.arrayBuffer());
  if (b.length > max) throw new ApiError(413, "too_large", "Body is too large");
  return b;
}

/** Whether version `a` is older than `b`. */
export function older(a: string, b: string): boolean {
  const [x, y] = [a, b].map((v) => v.split(".").map(Number));
  const i = x.findIndex((n, i) => n !== y[i]);
  return i >= 0 && x[i] < y[i];
}

async function readJson(req: Request): Promise<Record<string, unknown>> {
  try {
    const b = JSON.parse(new TextDecoder().decode(await readCapped(req, 16 * 1024)));
    if (b && typeof b === "object" && !Array.isArray(b)) return b;
  } catch (e) {
    if (e instanceof ApiError) throw e;
  }
  throw new ApiError(400, "bad_json", "Body must be an object");
}

export async function handle(req: Request, store: Store): Promise<Response> {
  try {
    return await route(req, store);
  } catch (e) {
    if (e instanceof ApiError) return json({ error: { code: e.code, message: e.message } }, e.status);
    console.error("phanglive-roster", e instanceof Error ? e.message : e);
    return json({ error: { code: "server_error", message: "Something went wrong on the server" } }, 500);
  }
}

async function route(req: Request, store: Store): Promise<Response> {
  const path = new URL(req.url).pathname.replace(/^.*\/phanglive-roster/, "").replace(/\/+$/, "");
  const id = req.headers.get("x-phang-roster") ?? "";
  const token = /^Bearer\s+(\S+)$/i.exec(req.headers.get("authorization") ?? "")?.[1] ?? "";
  if (!HEX64.test(id) || !HEX64.test(token)) throw new ApiError(401, "no_code", "Send x-phang-roster and Authorization");
  const hash = await sha256hex(token);
  const there = await store.roster(id);
  if (there && there.hash !== hash) throw new ApiError(401, "bad_code", "This code does not match");
  const none = () => new ApiError(404, "no_roster", "There is no such list");

  if (path === "/v1/roster" && req.method === "GET") {
    if (!there) throw none();
    if (Number(new URL(req.url).searchParams.get("rev")) === there.rev) return json({ rev: there.rev, same: true });
    const r = await store.body(id);
    if (!r) throw none();
    return json({ rev: r.rev, body: toBase64(r.body), photos: r.photos });
  }

  if (path === "/v1/roster" && req.method === "PUT") {
    let b: { rev?: unknown; body?: unknown; photos?: unknown };
    let body: Uint8Array;
    try {
      b = JSON.parse(new TextDecoder().decode(await readCapped(req, LIMITS.bodyBytes * 1.5)));
      body = Uint8Array.from(atob(String(b.body)), (c) => c.charCodeAt(0));
    } catch (e) {
      if (e instanceof ApiError) throw e;
      throw new ApiError(400, "bad_json", "Body must be {rev, body, photos}");
    }
    const photos = b.photos;
    if (!Array.isArray(photos) || photos.length > LIMITS.photos || !photos.every((p) => typeof p === "string" && PHOTO.test(p)) || new Set(photos).size !== photos.length) {
      throw new ApiError(400, "bad_field", "photos is not valid");
    }
    if (!Number.isInteger(b.rev) || body.length < 28 || body.length > LIMITS.bodyBytes) throw new ApiError(400, "bad_field", "rev or body is not valid");
    const rev = b.rev as number;
    if (rev === 0) {
      if (photos.length) throw new ApiError(400, "bad_field", "a new list starts without photos");
      if (there) throw new ApiError(409, "changed", "The list is there already");
      if (!await store.create(id, hash, body)) throw new ApiError(429, "busy", "Too many new lists right now, try again later");
      return json({ rev: 1 });
    }
    if (!there) throw none();
    if (there.rev !== rev) throw new ApiError(409, "changed", "Someone changed the list");
    const stored = new Set(await store.stored(id));
    if (!photos.every((p) => stored.has(p))) throw new ApiError(409, "photo_missing", "Send the photos first");
    // Not every photo outside the list: another computer may be sending some right now.
    const drop = there.photos.filter((p) => !photos.includes(p));
    if (!await store.save(id, rev, body, photos as string[], drop)) throw new ApiError(409, "changed", "Someone changed the list");
    return json({ rev: rev + 1 });
  }

  if (path === "/v1/roster" && req.method === "DELETE") {
    if (there) await store.remove(id);
    return json({ ok: true });
  }

  const photo = /^\/v1\/photo\/([0-9a-f]{32})$/.exec(path)?.[1];
  if (photo && req.method === "GET") {
    const b = there && await store.photo(id, photo);
    if (!b) throw there ? new ApiError(404, "no_photo", "There is no such photo") : none();
    return new Response(b as Uint8Array<ArrayBuffer>, { headers: { "content-type": "application/octet-stream", "cache-control": "no-store" } });
  }
  if (photo && req.method === "PUT") {
    if (!there) throw none();
    const b = await readCapped(req, LIMITS.photoBytes);
    if (b.length < 28) throw new ApiError(400, "bad_field", "Body is empty");
    const stored = await store.stored(id);
    if (!stored.includes(photo) && stored.length >= LIMITS.photos) throw new ApiError(413, "full", "The list has too many photos");
    await store.putPhoto(id, photo, b);
    return json({ ok: true });
  }

  if (["GET /v1/times", "DELETE /v1/device", "POST /v1/update", "GET /v1/team", "POST /v1/team/update", "DELETE /v1/team/update"].includes(`${req.method} ${path}`)) {
    if (!there) throw none();
    const device = (req.headers.get("x-phang-device") ?? "").toLowerCase();
    const secret = req.headers.get("x-phang-device-secret") ?? "";
    if (!UUID.test(device) || !HEX64.test(secret)) throw new ApiError(401, "no_device", "Send x-phang-device and x-phang-device-secret");
    const known = await store.device(device);
    // It hasn't sent anything to phanglive-ingest yet.
    if (known == null) throw new ApiError(404, "unknown_device", "This computer is not known yet");
    if (known !== await sha256hex(secret)) throw new ApiError(401, "bad_secret", "This device's secret does not match");
    if (path === "/v1/device") {
      await store.unlink(id, device);
      return json({ ok: true });
    }
    const says = req.headers.get("x-phang-version") ?? "";
    const version = VERSION.test(says) ? says : null;
    if (path === "/v1/update") {
      const b = await readJson(req);
      const note = b.note == null ? null : String(b.note).slice(0, 300);
      if (typeof b.to !== "string" || !VERSION.test(b.to) || !["waiting", "installing", "failed"].includes(b.state as string)) throw new ApiError(400, "bad_field", "to or state is not valid");
      await store.report(id, device, b.to, b.state as string, note);
      return json({ ok: true });
    }
    if (path.startsWith("/v1/team")) {
      await store.link(id, device, version);
      const team = await store.team(id);
      if (req.method === "GET") {
        return json({ computers: team.map((c) => ({ ...c, id: c.id.slice(0, 8), me: c.id === device })) });
      }
      if (req.method === "DELETE") {
        await store.ask(id, team.map((c) => c.id), null);
        return json({ ok: true });
      }
      const b = await readJson(req);
      if (typeof b.to !== "string" || !VERSION.test(b.to)) throw new ApiError(400, "bad_field", "to is not valid");
      if (b.ids != null && !Array.isArray(b.ids)) throw new ApiError(400, "bad_field", "ids is not valid");
      const ids = b.ids as unknown[] | null | undefined;
      const which = team.filter((c) => ids ? ids.includes(c.id.slice(0, 8)) : c.id !== device).map((c) => c.id);
      if (ids && which.length !== new Set(ids).size) throw new ApiError(404, "no_computer", "There is no such computer with this code");
      return json({ asked: await store.ask(id, which, b.to) });
    }
    const q = new URL(req.url).searchParams;
    const from = Number(q.get("from") ?? 0);
    if (!Number.isSafeInteger(from) || from < 0) throw new ApiError(400, "bad_field", "from is not valid");
    await store.link(id, device, version);
    const asked = await store.order(id, device);
    const update = asked && version && older(version, asked.to) ? { update: { to: asked.to, at: asked.at } } : {};
    const { computers, tag } = await store.others(id, device, from);
    if (q.get("have") === tag) return json({ tag, same: true, ...update });
    return json({ tag, computers, times: await store.times(id, device, from), ...update });
  }

  throw new ApiError(404, "not_found", "No such endpoint");
}
