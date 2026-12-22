// deno test supabase/functions/phanglive-roster/api_test.ts
import { assertEquals } from "jsr:@std/assert@1";
import { type Computer, handle, LIMITS, older, sha256hex, type Store, type Time } from "./api.ts";

type Memory = Store & { photos: Map<string, Uint8Array>; devices: Map<string, string>; sent: Map<string, Time[]> };
export function memory(): Memory {
  const rosters = new Map<string, { hash: string; rev: number; body: Uint8Array; photos: string[] }>();
  const photos = new Map<string, Uint8Array>();
  const devices = new Map<string, string>();
  const links = new Map<string, string>();
  const team = new Map<string, Computer>();
  const sent = new Map<string, Time[]>();
  const others = (id: string, device: string) => [...links].filter(([d, r]) => r === id && d !== device).map(([d]) => d);
  const times = async (id: string, device: string, from: number) => others(id, device).flatMap((d) => sent.get(d) ?? []).filter((t) => t.at >= from);
  return {
    photos, devices, sent, times,
    device: async (d) => devices.get(d) ?? null,
    link: async (id, d, version) => {
      if (links.get(d) !== id) team.set(d, { id: d, version: null, seen: 1, update: null });
      links.set(d, id);
      if (version) team.get(d)!.version = version;
    },
    order: async (_, d) => team.get(d)?.update ?? null,
    report: async (_, d, to, state, note) => { const u = team.get(d)?.update; if (u?.to === to) Object.assign(u, { state, note }); },
    team: async (id) => [...team.values()].filter((c) => links.get(c.id) === id),
    ask: async (_, ds, to) => { for (const d of ds) team.get(d)!.update = to ? { to, at: 5, state: "asked", note: null } : null; return ds.length; },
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

Deno.test("a computer asks the others with the same code to update", async () => {
  const s = memory();
  const [A, B, C] = ["a", "b", "c"].map((c) => `${c.repeat(8)}-0000-4000-8000-${c.repeat(12)}`);
  for (const d of [A, B, C]) s.devices.set(d, await sha256hex(d[0].repeat(64)));
  const as = (d: string, method: string, path: string, body?: unknown, version = "0.12.0", id = ID, secret = d[0].repeat(64)) =>
    call(s, method, path, body, TOKEN, id, { "x-phang-device": d, "x-phang-device-secret": secret, ...(version ? { "x-phang-version": version } : {}) });
  const OTHER = "2".repeat(64);
  for (const id of [ID, OTHER]) await call(s, "PUT", "/v1/roster", { rev: 0, body: BODY, photos: [] }, TOKEN, id);
  await as(B, "GET", "/v1/times");
  await as(C, "GET", "/v1/times", undefined, "0.12.0", OTHER);

  assertEquals(await as(A, "POST", "/v1/team/update", { to: "0.13.0" }, "0.12.0", ID, "f".repeat(64)), [401, "bad_secret"]);
  for (const to of ["latest", "0.13", "0.13.0; x", 13]) assertEquals(await as(A, "POST", "/v1/team/update", { to }), [400, "bad_field"]);
  // Not itself, and never a computer with another code.
  assertEquals(await as(A, "POST", "/v1/team/update", { to: "0.13.0", ids: null }), [200, { asked: 1 }]);
  assertEquals(await as(A, "POST", "/v1/team/update", { to: "0.13.0", ids: ["cccccccc"] }), [404, "no_computer"]);
  assertEquals((await as(A, "GET", "/v1/times"))[1].update, undefined);
  assertEquals((await as(C, "GET", "/v1/times", undefined, "0.12.0", OTHER))[1].update, undefined);

  const [, b] = await as(B, "GET", "/v1/times");
  assertEquals(b.update, { to: "0.13.0", at: 5 });
  // Also when there is nothing else new; not for an app that doesn't know about it.
  assertEquals(await as(B, "GET", `/v1/times?have=${b.tag}`), [200, { tag: b.tag, same: true, update: b.update }]);
  assertEquals((await as(B, "GET", "/v1/times", undefined, ""))[1].update, undefined);

  assertEquals(await as(B, "POST", "/v1/update", { to: "0.13.0", state: "done" }), [400, "bad_field"]);
  assertEquals(await as(B, "POST", "/v1/update", { to: "0.13.0", state: "waiting", note: "live" }), [200, { ok: true }]);
  const team = async () => (await as(A, "GET", "/v1/team"))[1].computers;
  assertEquals((await team()).map((c: Computer & { me: boolean }) => [c.id, c.me, c.version, c.update?.state, c.update?.note]),
    [["bbbbbbbb", false, "0.12.0", "waiting", "live"], ["aaaaaaaa", true, "0.12.0", undefined, undefined]]);

  // Updated: it isn't asked again.
  assertEquals((await as(B, "GET", "/v1/times", undefined, "0.13.0"))[1].update, undefined);
  assertEquals((await team())[0].version, "0.13.0");
  assertEquals(await as(A, "DELETE", "/v1/team/update"), [200, { ok: true }]);
  assertEquals((await team())[0].update, null);
});

Deno.test("versions compare by number", () => {
  assertEquals([older("0.9.0", "0.12.0"), older("0.12.0", "0.12.0"), older("0.12.1", "0.12.0"), older("1.0.0", "0.99.9")], [true, false, false, false]);
});
