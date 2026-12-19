// deno test supabase/functions/phanglive-roster/api_test.ts
import { assertEquals } from "jsr:@std/assert@1";
import { handle, LIMITS, sha256hex, type Store, type Time } from "./api.ts";

type Memory = Store & { photos: Map<string, Uint8Array>; devices: Map<string, string>; sent: Map<string, Time[]> };
export function memory(): Memory {
  const rosters = new Map<string, { hash: string; rev: number; body: Uint8Array; photos: string[] }>();
  const photos = new Map<string, Uint8Array>();
  const devices = new Map<string, string>();
  const links = new Map<string, string>();
  const sent = new Map<string, Time[]>();
  const others = (id: string, device: string) => [...links].filter(([d, r]) => r === id && d !== device).map(([d]) => d);
  const times = async (id: string, device: string, from: number) => others(id, device).flatMap((d) => sent.get(d) ?? []).filter((t) => t.at >= from);
  return {
    photos, devices, sent, times,
    device: async (d) => devices.get(d) ?? null,
    link: async (id, d) => { links.set(d, id); },
    unlink: async (id, d) => { if (links.get(d) === id) links.delete(d); },
    others: async (id, d, from) => ({ computers: others(id, d).length, tag: await sha256hex(JSON.stringify([others(id, d), await times(id, d, from)])) }),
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
      for (const [d, r] of links) if (r === id) links.delete(d);
    },
    stored: async (id) => [...photos.keys()].filter((k) => k.startsWith(id)).map((k) => k.split("/")[1]),
    photo: async (id, p) => photos.get(`${id}/${p}`) ?? null,
    putPhoto: async (id, p, b) => { photos.set(`${id}/${p}`, b); },
  };
}

if (Deno.args.includes("--serve")) {
  const store = memory();
  Deno.serve({ port: Number(Deno.args[1]), hostname: "127.0.0.1" }, async (r) => {
    // For the app's test: what a device would have sent to phanglive-ingest.
    if (new URL(r.url).pathname === "/test/device") {
      const b = await r.json();
      store.devices.set(b.id, await sha256hex(b.secret));
      store.sent.set(b.id, b.times);
      return new Response("ok");
    }
    return handle(r, store);
  });
}

const ID = "1".repeat(64), TOKEN = "a".repeat(64), P1 = "b".repeat(32), P2 = "c".repeat(32);
const BODY = btoa("x".repeat(40));
const call = async (s: Store, method: string, path: string, body?: unknown, token = TOKEN, id = ID, more: Record<string, string> = {}) => {
  const r = await handle(new Request(`https://x.supabase.co/functions/v1/phanglive-roster${path}`, {
    method, headers: { "x-phang-roster": id, authorization: `Bearer ${token}`, ...more },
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

Deno.test("computers with the same code have each other's times", async () => {
  const s = memory();
  const [A, B, C] = ["a", "b", "c"].map((c) => `${c.repeat(8)}-0000-4000-8000-${c.repeat(12)}`);
  for (const d of [A, B, C]) s.devices.set(d, await sha256hex(d[0].repeat(64)));
  const t = (host: string, at: number): Time => ({ handle: "shop", host, at, spans: [[at, at + 60000]] });
  s.sent.set(A, [t("x", 1000)]).set(B, [t("x", 500), t("y", 9000)]).set(C, [t("z", 1000)]);
  const as = (d: string, path = "/v1/times", method = "GET", id = ID, secret = d[0].repeat(64)) =>
    call(s, method, path, undefined, TOKEN, id, { "x-phang-device": d, "x-phang-device-secret": secret });

  assertEquals(await as(A), [404, "no_roster"]);
  const OTHER = "2".repeat(64);
  for (const id of [ID, OTHER]) await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] }, TOKEN, id);
  assertEquals(await call(s, "GET", "/v1/times"), [401, "no_device"]);
  assertEquals(await as(A, "/v1/times", "GET", ID, "f".repeat(64)), [401, "bad_secret"]);
  assertEquals(await as("d".repeat(8) + A.slice(8)), [404, "unknown_device"]);

  // Another list's computer is nobody here.
  await as(C, "/v1/times", "GET", OTHER);
  const [, alone] = await as(A);
  assertEquals([alone.computers, alone.times], [0, []]);
  const [, b] = await as(B);
  assertEquals([b.computers, b.times], [1, [t("x", 1000)]]);
  assertEquals(await as(B, `/v1/times?have=${b.tag}`), [200, { tag: b.tag, same: true }]);
  const [, a] = await as(A, `/v1/times?from=600&have=${alone.tag}`);
  assertEquals([a.computers, a.times], [1, [t("y", 9000)]]);
  assertEquals(await as(A, "/v1/times?from=-1"), [400, "bad_field"]);

  assertEquals(await as(B, "/v1/device", "DELETE"), [200, { ok: true }]);
  assertEquals((await as(A))[1].computers, 0);
  await as(B);
  await call(s, "DELETE", "/v1/roster");
  assertEquals(await as(A), [404, "no_roster"]);
});
