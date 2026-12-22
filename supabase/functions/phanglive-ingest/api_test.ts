// deno test supabase/functions/phanglive-ingest/api_test.ts
// deno run -A supabase/functions/phanglive-ingest/api_test.ts --serve 8796   (for cloud::tests::real_server)
import { assertEquals } from "jsr:@std/assert@1";
import { type Comment, type Deps, expire, handle, LIMITS, sha256hex } from "./api.ts";

function fake() {
  const devices = new Map<string, string>();
  const lives = new Map<string, number>();
  const comments = new Map<string, Comment>();
  const snaps: { id: number; live: number; takenAt: string; path: string }[] = [];
  const objects = new Map<string, number>();
  const people = new Map<string, unknown>();
  const sales = new Map<string, { live: unknown; rows: unknown[] }>();
  const said = new Map<string, unknown>();
  let registered = 0;
  const deps: Deps = {
    random: () => 1,
    store: {
      deviceHash: async (id) => devices.get(id) ?? null,
      register: async (id, hash) => {
        if (registered >= 2) return false;
        registered++;
        devices.set(id, hash);
        return true;
      },
      seen: async () => {},
      live: async (device, h, key) => {
        const k = `${device}|${h}|${key}`;
        if (!lives.has(k)) lives.set(k, lives.size + 1);
        return lives.get(k)!;
      },
      comments: async (live, rows) => {
        let n = 0;
        for (const r of rows) {
          const k = `${live}|${r.key}`;
          if (!comments.has(k)) n++;
          comments.set(k, r);
        }
        return n;
      },
      hosts: async (_d, h, key, _s, rows) => { people.set(`${h}|${key}`, rows); },
      sales: async (d, h, room, live, rows) => { sales.set(`${d}|${h}|${room}`, { live, rows }); },
      said: async (d, h, room, rows) => { for (const r of rows) said.set(`${d}|${h}|${room}|${r.at}`, r.text); },
      recent: async () => ({ comments: comments.size, snapshots: snaps.length }),
      snapshot: async (live, takenAt, path) => {
        if (snaps.some((s) => s.live === live && s.takenAt === takenAt)) return false;
        snaps.push({ id: snaps.length + 1, live, takenAt, path });
        return true;
      },
      expired: async () => snaps.filter((s) => s.takenAt < "2026-01-01").map((s) => ({ id: s.id, path: s.path })),
      forget: async (ids) => {
        for (const id of ids) snaps.splice(snaps.findIndex((s) => s.id === id), 1);
      },
      stored: async (device, h) => ({
        snapshots: [...objects.keys()].filter((p) => p.toLowerCase().startsWith(`${device}/@${h}/`.toLowerCase())).length,
        comments: [...comments.keys()].filter((k) => [...lives].some(([l, id]) => l.startsWith(`${device}|${h}|`) && k.startsWith(`${id}|`))).length,
      }),
    },
    files: {
      put: async (path, jpeg) => {
        if (objects.has(path)) return false;
        objects.set(path, jpeg.length);
        return true;
      },
      remove: async (paths) => paths.forEach((p) => objects.delete(p)),
    },
  };
  return { deps, devices, comments, snaps, objects, people, sales, said };
}

if (Deno.args[0] === "--serve") {
  const { deps } = fake();
  Deno.serve({ port: Number(Deno.args[1]), hostname: "127.0.0.1" }, (r) => handle(r, deps));
}

const DEV = "0b9c1d2e-3f40-4152-8637-48596a7b8c9d";
const SECRET = "a".repeat(64);
const base = "https://x.supabase.co/functions/v1/phanglive-ingest";
const auth = (id = DEV, secret = SECRET) => ({ "x-phang-device": id, authorization: `Bearer ${secret}` });
const post = (path: string, body: unknown, h = auth()) =>
  new Request(base + path, { method: "POST", headers: { ...h, "content-type": "application/json" }, body: JSON.stringify(body) });
const JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]);
const shot = (q: string, body: Uint8Array<ArrayBuffer> = JPEG, h = auth()) => new Request(`${base}/v1/snapshot?${q}`, { method: "PUT", headers: h, body });
const Q = "handle=shop.th&live=x-abc&takenAt=2026-12-14T11:00:00Z&local=2026-12-14/18-00-00&video=1";

Deno.test("devices register once and must keep their secret", async () => {
  const f = fake();
  assertEquals((await handle(post("/v1/comments", { handle: "shop", live: { key: "s" }, comments: [] }), f.deps)).status, 401);
  assertEquals((await handle(post("/v1/hello", { platform: "macos", appVersion: "0.3.0" }), f.deps)).status, 200);
  assertEquals(f.devices.get(DEV), await sha256hex(SECRET));
  assertEquals((await handle(post("/v1/hello", {}, auth(DEV, "b".repeat(64))), f.deps)).status, 401);
  assertEquals((await handle(post("/v1/hello", {}, auth("nope", SECRET)), f.deps)).status, 401);
  // Too many new devices: 429.
  await handle(post("/v1/hello", {}, auth("1b9c1d2e-3f40-4152-8637-48596a7b8c9d")), f.deps);
  assertEquals((await handle(post("/v1/hello", {}, auth("2b9c1d2e-3f40-4152-8637-48596a7b8c9d")), f.deps)).status, 429);
});

Deno.test("comments are stored once", async () => {
  const f = fake();
  await handle(post("/v1/hello", {}), f.deps);
  const c = { key: "m1", at: "2026-12-14T11:00:05Z", nickname: "ป๊อบ", uniqueId: "pop", text: "ราคาเท่าไหร่", kind: "chat" };
  let r = await handle(post("/v1/comments", { handle: "@shop.th", live: { key: "x-abc", startedAt: "2026-12-14T10:00:00Z" }, comments: [c, { ...c, key: "m2" }] }), f.deps);
  assertEquals(await r.json(), { inserted: 2, received: 2 });
  r = await handle(post("/v1/comments", { handle: "shop.th", live: { key: "x-abc" }, comments: [c] }), f.deps);
  assertEquals(await r.json(), { inserted: 0, received: 1 });
  assertEquals((await handle(post("/v1/comments", { handle: "../x", live: { key: "x" }, comments: [] }), f.deps)).status, 400);
  assertEquals((await handle(post("/v1/comments", { handle: "s", live: { key: "x" }, comments: [{ key: "k", at: "nope" }] }), f.deps)).status, 400);
  const many = Array.from({ length: LIMITS.commentsPerRequest + 1 }, (_, i) => ({ ...c, key: `k${i}` }));
  assertEquals((await handle(post("/v1/comments", { handle: "s", live: { key: "x" }, comments: many }), f.deps)).status, 400);
});

Deno.test("snapshots: JPEG only, path from the app's local time, duplicates are fine", async () => {
  const f = fake();
  await handle(post("/v1/hello", {}), f.deps);
  let r = await handle(shot(Q), f.deps);
  assertEquals(await r.json(), { path: `${DEV}/@shop.th/2026-12-14/18-00-00.jpg`, duplicate: false });
  r = await handle(shot(Q), f.deps);
  assertEquals((await r.json()).duplicate, true);
  assertEquals(f.snaps.length, 1);
  assertEquals((await handle(shot(Q, new Uint8Array([1, 2, 3, 4])), f.deps)).status, 400);
  assertEquals((await handle(shot(Q.replace("local=2026-12-14/18-00-00", "local=../../x")), f.deps)).status, 400);
  assertEquals((await handle(shot(Q, new Uint8Array(LIMITS.snapshotBytes + 1).fill(0xff)), f.deps)).status, 413);
});

Deno.test("hosts' times replace the earlier ones; only names and times are taken", async () => {
  const f = fake();
  const body = (people: unknown) => ({ handle: "@shop.th", live: { key: "x-abc:1", startedAt: "2026-12-14T10:00:00Z" }, people });
  const span = { from: "2026-12-14T10:00:00Z", to: "2026-12-14T11:30:00Z" };
  const p = { key: "a1", name: "อาร์ม", seconds: 5400, spans: [span], photo: "x", vector: [1] };
  assertEquals((await handle(post("/v1/hosts", body([p])), f.deps)).status, 401);
  await handle(post("/v1/hello", {}), f.deps);
  const r = await handle(post("/v1/hosts", body([p, { ...p, key: "unknown", name: "" }])), f.deps);
  assertEquals(await r.json(), { people: 2 });
  const iso = { from: "2026-12-14T10:00:00.000Z", to: "2026-12-14T11:30:00.000Z" };
  assertEquals((f.people.get("shop.th|x-abc:1") as unknown[])[0], { key: "a1", name: "อาร์ม", seconds: 5400, spans: [iso] });
  await handle(post("/v1/hosts", body([])), f.deps);
  assertEquals(f.people.get("shop.th|x-abc:1"), []);
  for (const bad of [null, [{ ...p, key: "../x" }], [p, p], [{ ...p, seconds: -1 }], [{ ...p, seconds: "x" }], [{ ...p, spans: [{ from: "nope", to: "nope" }] }], [null]]) {
    assertEquals((await handle(post("/v1/hosts", body(bad)), f.deps)).status, 400);
  }
});

Deno.test("what sold in a live replaces what was there, and odd data is refused", async () => {
  const f = fake();
  const sale = { at: "2026-12-14T11:00:05.120Z", productId: "77", product: "โทรศัพท์", pieces: 1, baht: 990.5, reason: "said", pinned: null, hosts: ["เอ", "บี, ซี"], saidBefore: "ราคานี้เลย" };
  const live = {
    startedAt: "2026-12-14T10:00:00Z", watchedFrom: "2026-12-14T10:05:00Z", ended: false, gmv: 990.5, gmvSeen: 990.5, piecesSeen: 1,
    timeline: [[1797865245000, 990.5, 12]], away: [], pins: [{ id: "77", name: "โทรศัพท์", from: 1797865245000, to: null }], products: [],
  };
  const body = (s: unknown, l: unknown = live, room: unknown = "7721") => ({ handle: "@shop.th", room, live: l, sales: s });
  assertEquals((await handle(post("/v1/sales", body([sale])), f.deps)).status, 401);
  await handle(post("/v1/hello", {}), f.deps);
  assertEquals(await (await handle(post("/v1/sales", body([sale, { ...sale, productId: "78" }])), f.deps)).json(), { sales: 2 });
  assertEquals(await (await handle(post("/v1/sales", body([sale])), f.deps)).json(), { sales: 1 });
  const there = f.sales.get(`${DEV}|shop.th|7721`)!;
  assertEquals(there.rows, [sale]);
  assertEquals((there.live as { gmvAfter: number; pins: unknown[] }).gmvAfter, 0);
  assertEquals((there.live as { pins: unknown[] }).pins, live.pins);
  for (const bad of ["x", [sale, sale], [{ ...sale, at: "" }], [{ ...sale, productId: "" }], [{ ...sale, baht: -1 }], [{ ...sale, baht: "9" }], [{ ...sale, reason: "luck" }], [{ ...sale, hosts: "a" }], [null]]) {
    assertEquals((await handle(post("/v1/sales", body(bad)), f.deps)).status, 400);
  }
  for (const bad of [null, [], { ...live, gmv: -5 }, { ...live, timeline: [[1]] }, { ...live, pins: [{ name: "no id", from: 1 }] }]) {
    assertEquals((await handle(post("/v1/sales", body([], bad)), f.deps)).status, 400);
  }
  for (const room of [undefined, "", "../7", "7 or 1=1"]) assertEquals((await handle(post("/v1/sales", { ...body([]), room }), f.deps)).status, 400);
});

Deno.test("what was said is added, a piece sent again is replaced", async () => {
  const f = fake();
  await handle(post("/v1/hello", {}), f.deps);
  const p = { at: "2026-12-14T11:00:00Z", to: "2026-12-14T11:00:15Z", text: "สวัสดี" };
  const send = (said: unknown) => handle(post("/v1/said", { handle: "shop.th", room: "7721", said }), f.deps);
  assertEquals(await (await send([p, { ...p, at: "2026-12-14T11:00:15Z" }])).json(), { said: 2 });
  assertEquals(await (await send([p, { ...p, text: "สวัสดีค่ะ" }])).json(), { said: 1 });
  assertEquals([...f.said.values()], ["สวัสดีค่ะ", "สวัสดี"]);
  assertEquals((await send([{ ...p, to: "nope" }])).status, 400);
  assertEquals((await send(Array.from({ length: LIMITS.saidPerRequest + 1 }, () => p))).status, 400);
});

Deno.test("old snapshots expire from storage and the table", async () => {
  const f = fake();
  await handle(post("/v1/hello", {}), f.deps);
  await handle(shot(Q.replace("takenAt=2026-12-14T11:00:00Z", "takenAt=2025-06-01T00:00:00Z").replace("18-00-00", "07-00-00")), f.deps);
  await handle(shot(Q), f.deps);
  assertEquals(await expire(f.deps), 1);
  assertEquals(f.snaps.length, 1);
  assertEquals([...f.objects.keys()], [`${DEV}/@shop.th/2026-12-14/18-00-00.jpg`]);
});

Deno.test("what is stored is what is there now", async () => {
  const f = fake();
  const stored = (h = auth(), q = "?handle=shop.th") => handle(new Request(`${base}/v1/stored${q}`, { headers: h }), f.deps);
  assertEquals((await stored()).status, 401);
  await handle(post("/v1/hello", {}), f.deps);
  assertEquals(await (await stored()).json(), { snapshots: 0, comments: 0 });
  await handle(shot(Q), f.deps);
  await handle(post("/v1/comments", { handle: "shop.th", live: { key: "x-abc" }, comments: [{ key: "m1", at: "2026-12-14T11:00:05Z" }] }), f.deps);
  assertEquals(await (await stored()).json(), { snapshots: 1, comments: 1 });
  // Deleted by hand: its row stays, the number goes down.
  f.objects.clear();
  assertEquals(await (await stored()).json(), { snapshots: 0, comments: 1 });
  assertEquals((await stored(auth(), "?handle=a/b")).status, 400);
  assertEquals((await stored(auth(DEV, "b".repeat(64)))).status, 401);
});
