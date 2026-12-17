// deno test supabase/functions/phanglive-roster/api_test.ts
import { assertEquals } from "jsr:@std/assert@1";
import { handle, LIMITS, type Store } from "./api.ts";

export function memory(): Store & { photos: Map<string, Uint8Array> } {
  const rosters = new Map<string, { hash: string; rev: number; body: Uint8Array; photos: string[] }>();
  const photos = new Map<string, Uint8Array>();
  return {
    photos,
    roster: async (id) => rosters.get(id) ?? null,
    body: async (id) => rosters.get(id) ?? null,
    create: async (id, hash, body) => {
      if (rosters.has(id)) return false;
      rosters.set(id, { hash, rev: 1, body, photos: [] });
      return true;
    },
    save: async (id, rev, body, list, drop) => {
      const r = rosters.get(id);
      if (r?.rev !== rev) return false;
      rosters.set(id, { hash: r.hash, rev: rev + 1, body, photos: list });
      drop.forEach((p) => photos.delete(`${id}/${p}`));
      return true;
    },
    remove: async (id) => {
      rosters.delete(id);
      for (const k of [...photos.keys()]) if (k.startsWith(id)) photos.delete(k);
    },
    stored: async (id) => [...photos.keys()].filter((k) => k.startsWith(id)).map((k) => k.split("/")[1]),
    photo: async (id, p) => photos.get(`${id}/${p}`) ?? null,
    putPhoto: async (id, p, b) => { photos.set(`${id}/${p}`, b); },
  };
}

if (Deno.args.includes("--serve")) {
  const store = memory();
  Deno.serve({ port: Number(Deno.args[1]), hostname: "127.0.0.1" }, (r) => handle(r, store));
}

const ID = "1".repeat(64), TOKEN = "a".repeat(64), P1 = "b".repeat(32), P2 = "c".repeat(32);
const BODY = btoa("x".repeat(40));
const call = async (s: Store, method: string, path: string, body?: unknown, token = TOKEN, id = ID) => {
  const r = await handle(new Request(`https://x.supabase.co/functions/v1/phanglive-roster${path}`, {
    method, headers: { "x-phang-roster": id, authorization: `Bearer ${token}` },
    body: body == null ? undefined : body instanceof Uint8Array ? body as Uint8Array<ArrayBuffer> : JSON.stringify(body),
  }), s);
  const j = r.headers.get("content-type")?.includes("json") ? await r.json() : new Uint8Array(await r.arrayBuffer());
  return [r.status, j.error?.code ?? j];
};
const pic = new Uint8Array(50).fill(7);

Deno.test("a list is made once and only its code opens it", async () => {
  const s = memory();
  assertEquals(await call(s, "GET", "/v1/roster"), [404, "no_roster"]);
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] }), [200, { rev: 1 }]);
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] }), [409, "changed"]);
  assertEquals(await call(s, "GET", "/v1/roster"), [200, { rev: 1, body: BODY, photos: [] }]);
  assertEquals(await call(s, "GET", "/v1/roster?rev=1"), [200, { rev: 1, same: true }]);
  for (const [m, p] of [["GET", "/v1/roster"], ["DELETE", "/v1/roster"], ["PUT", "/v1/roster"], ["GET", `/v1/photo/${P1}`]]) {
    assertEquals(await call(s, m, p, undefined, "d".repeat(64)), [401, "bad_code"]);
  }
  assertEquals(await call(s, "GET", "/v1/roster", undefined, "short"), [401, "no_code"]);
});

Deno.test("photos come first, and leave with the list that drops them", async () => {
  const s = memory();
  assertEquals(await call(s, "PUT", `/v1/photo/${P1}`, pic), [404, "no_roster"]);
  await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] });
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 1, body: BODY, photos: [P1] }), [409, "photo_missing"]);
  for (const p of [P1, P2]) assertEquals((await call(s, "PUT", `/v1/photo/${p}`, pic))[0], 200);
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 1, body: BODY, photos: [P1, P2] }), [200, { rev: 2 }]);
  assertEquals(await call(s, "GET", `/v1/photo/${P1}`), [200, pic]);
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 1, body: BODY, photos: [P1] }), [409, "changed"]);
  assertEquals(await call(s, "PUT", "/v1/roster", { rev: 2, body: BODY, photos: [P2] }), [200, { rev: 3 }]);
  assertEquals(await call(s, "GET", `/v1/photo/${P1}`), [404, "no_photo"]);
  assertEquals(await call(s, "DELETE", "/v1/roster"), [200, { ok: true }]);
  assertEquals([await call(s, "GET", "/v1/roster"), s.photos.size], [[404, "no_roster"], 0]);
});

Deno.test("bad input is turned away", async () => {
  const s = memory();
  await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] });
  const many = Array.from({ length: LIMITS.photos + 1 }, (_, i) => i.toString(16).padStart(32, "0"));
  for (const b of [{}, { rev: 1, body: "%%", photos: [] }, { rev: 1, body: btoa("x"), photos: [] }, { rev: 1, body: BODY }, { rev: 1, body: BODY, photos: ["../x"] }, { rev: 1, body: BODY, photos: [P1, P1] }, { rev: 1, body: BODY, photos: many }, { rev: "1", body: BODY, photos: [] }]) {
    assertEquals((await call(s, "PUT", "/v1/roster", b))[0], 400);
  }
  assertEquals((await call(s, "PUT", `/v1/photo/${P1}`, new Uint8Array(LIMITS.photoBytes + 1)))[0], 413);
  assertEquals((await call(s, "GET", "/v1/photo/nope"))[0], 404);
  assertEquals((await call(s, "POST", "/v1/roster"))[0], 404);
});
