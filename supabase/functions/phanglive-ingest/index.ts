// ผังไลฟ์ ingest (see api.ts). Deployed with verify_jwt off: requests carry a device id and secret,
// which api.ts checks. Writes only the phanglive schema and the phanglive-captures bucket.
import "jsr:@supabase/functions-js/edge-runtime.d.ts";
import postgres from "npm:postgres@3.4.5";
import { createClient } from "npm:@supabase/supabase-js@2.49.4";
import { type Comment, type Deps, type Files, handle, type LiveSales, type Person, type Said, type Sale, type Store } from "./api.ts";

const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { prepare: false, max: 3, idle_timeout: 20 });
const secret = (() => {
  try {
    const keys = JSON.parse(Deno.env.get("SUPABASE_SECRET_KEYS") ?? "{}");
    if (keys.default) return keys.default as string;
  } catch { /* the legacy key below */ }
  return Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!;
})();
const storage = createClient(Deno.env.get("SUPABASE_URL")!, secret, { auth: { persistSession: false } }).storage;
const BUCKET = "phanglive-captures";
/** At most this many new installs per hour (a stranger with the app can't flood the table). */
const NEW_DEVICES_PER_HOUR = 200;

/** The row of a followed live, made if needed. Not `live()`: an older live sent again must not look
 * as if it was on just now. */
async function followed(tx: postgres.TransactionSql, device: string, handle: string, room: string): Promise<number> {
  await tx`insert into phanglive.channels (device_id, handle) values (${device}, ${handle})
    on conflict (device_id, handle) do nothing`;
  const [ch] = await tx`select id from phanglive.channels where device_id = ${device} and handle = ${handle}`;
  await tx`insert into phanglive.live_sales (channel_id, room) values (${ch.id}, ${room})
    on conflict (channel_id, room) do nothing`;
  const [s] = await tx`select id from phanglive.live_sales where channel_id = ${ch.id} and room = ${room} for update`;
  return Number(s.id);
}

const store: Store = {
  async deviceHash(id) {
    const [r] = await sql`select secret_sha256 from phanglive.devices where id = ${id}`;
    return r ? (r.secret_sha256 as string) : null;
  },
  async register(id, hash, platform, appVersion) {
    const [n] = await sql`select count(*)::int as n from phanglive.devices where created_at > now() - interval '1 hour'`;
    if ((n.n as number) >= NEW_DEVICES_PER_HOUR) return false;
    await sql`insert into phanglive.devices (id, secret_sha256, platform, app_version)
      values (${id}, ${hash}, ${platform}, ${appVersion}) on conflict (id) do nothing`;
    return true;
  },
  async seen(id, platform, appVersion) {
    await sql`update phanglive.devices set last_seen_at = now(),
      platform = coalesce(${platform}, platform), app_version = coalesce(${appVersion}, app_version)
      where id = ${id}`;
  },
  async live(device, handle, key, startedAt) {
    const [ch] = await sql`insert into phanglive.channels (device_id, handle) values (${device}, ${handle})
      on conflict (device_id, handle) do update set last_seen_at = now() returning id`;
    const [lv] = await sql`insert into phanglive.lives (channel_id, session_key, started_at)
      values (${ch.id}, ${key}, ${startedAt})
      on conflict (channel_id, session_key) do update
        set last_seen_at = now(), started_at = coalesce(phanglive.lives.started_at, excluded.started_at)
      returning id`;
    return Number(lv.id);
  },
  async comments(live, rows: Comment[]) {
    let inserted = 0;
    for (let i = 0; i < rows.length; i += 500) {
      const batch = rows.slice(i, i + 500).map((c) => ({
        live_id: live, msg_key: c.key, commented_at: c.at, kind: c.kind, nickname: c.nickname,
        unique_id: c.uniqueId, body: c.text, status: c.status,
      }));
      const r = await sql`insert into phanglive.comments ${sql(batch)}
        on conflict (live_id, msg_key) do update set status = excluded.status
        returning (xmax = 0) as fresh`;
      inserted += r.filter((x) => x.fresh).length;
    }
    return inserted;
  },
  async hosts(device, handle, key, startedAt, people: Person[]) {
    await sql.begin(async (tx) => {
      if (!people.length) {
        await tx`delete from phanglive.host_times t using phanglive.lives l, phanglive.channels ch
          where l.id = t.live_id and ch.id = l.channel_id
            and ch.device_id = ${device} and ch.handle = ${handle} and l.session_key = ${key}`;
        return;
      }
      // Not `live()`: an older live sent again must not look as if it was on just now.
      await tx`insert into phanglive.channels (device_id, handle) values (${device}, ${handle})
        on conflict (device_id, handle) do nothing`;
      const [ch] = await tx`select id from phanglive.channels where device_id = ${device} and handle = ${handle}`;
      await tx`insert into phanglive.lives (channel_id, session_key, started_at) values (${ch.id}, ${key}, ${startedAt})
        on conflict (channel_id, session_key) do nothing`;
      const [lv] = await tx`select id from phanglive.lives where channel_id = ${ch.id} and session_key = ${key} for update`;
      await tx`delete from phanglive.host_times where live_id = ${lv.id} and not (host_key = any(${people.map((p) => p.key)}))`;
      for (const p of people) {
        await tx`insert into phanglive.host_times (live_id, host_key, name, seconds, spans)
          values (${lv.id}, ${p.key}, ${p.name}, ${p.seconds}, ${tx.json(p.spans)})
          on conflict (live_id, host_key) do update
            set name = excluded.name, seconds = excluded.seconds, spans = excluded.spans, updated_at = now()`;
      }
    });
  },
  async sales(device, handle, room, l: LiveSales, rows: Sale[]) {
    await sql.begin(async (tx) => {
      const id = await followed(tx, device, handle, room);
      await tx`update phanglive.live_sales set
        started_at = ${l.startedAt}, watched_from = ${l.watchedFrom}, last_at = ${l.lastAt}, ended = ${l.ended},
        gmv = ${l.gmv}, gmv_at_start = ${l.gmvAtStart}, gmv_seen = ${l.gmvSeen}, pieces_seen = ${l.piecesSeen},
        gmv_after = ${l.gmvAfter}, pieces_after = ${l.piecesAfter}, read_again_at = ${l.readAgainAt},
        peak_viewers = ${l.peakViewers}, heard_minutes = ${l.heardMinutes},
        timeline = ${tx.json(l.timeline)}, away = ${tx.json(l.away)}, pins = ${tx.json(l.pins)},
        products = ${tx.json(l.products)}, updated_at = now()
        where id = ${id}`;
      await tx`delete from phanglive.sales where live_sales_id = ${id}`;
      for (let i = 0; i < rows.length; i += 500) {
        const batch = rows.slice(i, i + 500).map((s) => ({
          live_sales_id: id, sold_at: s.at, product_id: s.productId, product: s.product, pieces: s.pieces,
          baht: s.baht, reason: s.reason, pinned: s.pinned, hosts: s.hosts, said_before: s.saidBefore,
        }));
        // As JSON: names in a list need no care for quotes and commas.
        await tx`insert into phanglive.sales
          select * from jsonb_populate_recordset(null::phanglive.sales, ${tx.json(batch)})`;
      }
    });
  },
  async said(device, handle, room, rows: Said[]) {
    await sql.begin(async (tx) => {
      const id = await followed(tx, device, handle, room);
      const batch = rows.map((s) => ({ live_sales_id: id, said_at: s.at, said_to: s.to, body: s.text }));
      await tx`insert into phanglive.said ${tx(batch)}
        on conflict (live_sales_id, said_at) do update set said_to = excluded.said_to, body = excluded.body`;
    });
  },
  async recent(device) {
    const [r] = await sql`
      select
        (select count(*)::int from phanglive.comments c join phanglive.lives l on l.id = c.live_id
           join phanglive.channels ch on ch.id = l.channel_id
           where ch.device_id = ${device} and c.received_at > now() - interval '1 minute') as comments,
        (select count(*)::int from phanglive.snapshots s join phanglive.lives l on l.id = s.live_id
           join phanglive.channels ch on ch.id = l.channel_id
           where ch.device_id = ${device} and s.received_at > now() - interval '1 minute') as snapshots`;
    return { comments: r.comments as number, snapshots: r.snapshots as number };
  },
  async snapshot(live, takenAt, path, bytes, video) {
    const r = await sql`insert into phanglive.snapshots (live_id, taken_at, path, bytes, has_video)
      values (${live}, ${takenAt}, ${path}, ${bytes}, ${video}) on conflict do nothing returning id`;
    return r.length > 0;
  },
  async expired(days, limit) {
    const rows = await sql`select id, path from phanglive.snapshots
      where taken_at < now() - make_interval(days => ${days}) order by taken_at limit ${limit}`;
    return rows.map((r) => ({ id: Number(r.id), path: r.path as string }));
  },
  async forget(ids) {
    await sql`delete from phanglive.snapshots where id = any(${ids})`;
  },
  async stored(device, handle) {
    // The files themselves: one deleted in the dashboard leaves its row in `snapshots`. By name
    // from `<device>/@<handle>/` up to the character after the slash, which the index serves.
    const [r] = await sql`
      with ch as (select id, device_id::text || '/@' || handle as dir from phanglive.channels
                  where device_id = ${device} and lower(handle) = lower(${handle}))
      select
        (select coalesce(sum((select count(*) from storage.objects o where o.bucket_id = ${BUCKET}
           and o.name collate "C" >= ch.dir || '/' and o.name collate "C" < ch.dir || '0')), 0)::int from ch) as snapshots,
        (select count(*)::int from phanglive.comments c join phanglive.lives l on l.id = c.live_id
           join ch on ch.id = l.channel_id) as comments`;
    return { snapshots: r.snapshots as number, comments: r.comments as number };
  },
};

const files: Files = {
  async put(path, jpeg) {
    const { error } = await storage.from(BUCKET).upload(path, jpeg, { contentType: "image/jpeg", upsert: false });
    if (!error) return true;
    // Already there (a retry after a lost answer): fine.
    if (/exists|duplicate/i.test(error.message)) return false;
    throw new Error(`upload: ${error.message}`);
  },
  async remove(paths) {
    for (let i = 0; i < paths.length; i += 100) {
      const { error } = await storage.from(BUCKET).remove(paths.slice(i, i + 100));
      if (error) throw new Error(`remove: ${error.message}`);
    }
  },
};

const deps: Deps = { store, files };
Deno.serve((req) => handle(req, deps));
