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

export interface Roster { hash: string; rev: number; photos: string[] }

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
}

export const LIMITS = { photos: 500, photoBytes: 1536 * 1024, bodyBytes: 4 * 1024 * 1024 };

const HEX64 = /^[0-9a-f]{64}$/;
const PHOTO = /^[0-9a-f]{32}$/;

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

  throw new ApiError(404, "not_found", "No such endpoint");
}
