// ผังไลฟ์ roster (see api.ts). Deployed with verify_jwt off: requests carry an id and a token made
// from the sync code, which api.ts checks. Writes only phanglive.rosters, roster_photos and
// roster_devices; reads the times of a list's own computers from host_times.
import "jsr:@supabase/functions-js/edge-runtime.d.ts";
import postgres from "npm:postgres@3.4.5";
import { type Computer, handle, type Store, type Time } from "./api.ts";

const sql = postgres(Deno.env.get("SUPABASE_DB_URL")!, { prepare: false, max: 3, idle_timeout: 20 });
const NEW_PER_HOUR = 20;

const store: Store = {
  async roster(id) {
    const [r] = await sql`select token_sha256, rev, photos from phanglive.rosters where id = ${id}`;
    return r ? { hash: r.token_sha256, rev: r.rev, photos: r.photos } : null;
  },
  async body(id) {
    const [r] = await sql`select rev, body, photos from phanglive.rosters where id = ${id}`;
    return r ? { rev: r.rev, body: new Uint8Array(r.body), photos: r.photos } : null;
  },
  async create(id, hash, body) {
    const r = await sql`insert into phanglive.rosters (id, token_sha256, body)
      select ${id}, ${hash}, ${body}::bytea
      where (select count(*) from phanglive.rosters where created_at > now() - interval '1 hour') < ${NEW_PER_HOUR}
      on conflict (id) do nothing returning id`;
    return r.length > 0;
  },
  save(id, rev, body, photos, drop) {
    return sql.begin(async (tx) => {
      const r = await tx`update phanglive.rosters
        set rev = rev + 1, body = ${body}::bytea, photos = ${photos}::text[], updated_at = now()
        where id = ${id} and rev = ${rev} returning id`;
      if (!r.length) return false;
      // And what an upload left behind that never made it into a list.
      await tx`delete from phanglive.roster_photos where roster_id = ${id}
        and (id = any(${drop}::text[]) or (not id = any(${photos}::text[]) and created_at < now() - interval '1 day'))`;
      return true;
    }) as Promise<boolean>;
  },
  async remove(id) {
    await sql`delete from phanglive.rosters where id = ${id}`;
  },
  async stored(id) {
    return (await sql`select id from phanglive.roster_photos where roster_id = ${id}`).map((r) => r.id as string);
  },
  async photo(id, photo) {
    const [r] = await sql`select body from phanglive.roster_photos where roster_id = ${id} and id = ${photo}`;
    return r ? new Uint8Array(r.body) : null;
  },
  async putPhoto(id, photo, body) {
    await sql`insert into phanglive.roster_photos (roster_id, id, body) values (${id}, ${photo}, ${body}::bytea)
      on conflict (roster_id, id) do update set body = excluded.body, created_at = now()`;
  },
  async device(device) {
    const [r] = await sql`select secret_sha256 from phanglive.devices where id = ${device}`;
    return r ? r.secret_sha256 : null;
  },
  async link(id, device, version) {
    // In another list until now: what was asked of it there is gone with the row.
    await sql`delete from phanglive.roster_devices where device_id = ${device} and roster_id <> ${id}`;
    await sql`insert into phanglive.roster_devices (device_id, roster_id, app_version, seen_at) values (${device}, ${id}, ${version}, now())
      on conflict (device_id) do update set app_version = coalesce(excluded.app_version, roster_devices.app_version), seen_at = now()`;
  },
  async order(id, device) {
    const [r] = await sql`select update_to, update_asked_at from phanglive.roster_devices
      where device_id = ${device} and roster_id = ${id} and update_to is not null`;
    return r ? { to: r.update_to, at: +new Date(r.update_asked_at) } : null;
  },
  async report(id, device, to, state, note) {
    await sql`update phanglive.roster_devices set update_state = ${state}, update_note = ${note}, update_state_at = now()
      where device_id = ${device} and roster_id = ${id} and update_to = ${to}`;
  },
  async team(id) {
    // Apps from before 0.12.0 don't say their version here, only to phanglive-ingest.
    const rows = await sql`select r.device_id, coalesce(r.app_version, d.app_version) as version, greatest(r.seen_at, d.last_seen_at) as seen,
        r.update_to, r.update_asked_at, r.update_state, r.update_note
      from phanglive.roster_devices r join phanglive.devices d on d.id = r.device_id
      where r.roster_id = ${id} order by r.linked_at`;
    return rows.map((r): Computer => ({
      id: r.device_id, version: r.version, seen: r.seen ? +new Date(r.seen) : null,
      update: r.update_to ? { to: r.update_to, at: +new Date(r.update_asked_at), state: r.update_state, note: r.update_note } : null,
    }));
  },
  async ask(id, devices, to) {
    const state = to && "asked";
    const r = await sql`update phanglive.roster_devices set update_to = ${to}, update_asked_at = case when ${to}::text is null then null else now() end,
        update_state = ${state}, update_note = null, update_state_at = now()
      where roster_id = ${id} and device_id = any(${devices}::uuid[]) returning device_id`;
    return r.length;
  },
  async unlink(id, device) {
    await sql`delete from phanglive.roster_devices where device_id = ${device} and roster_id = ${id}`;
  },
  async others(id, device, from) {
    const [n] = await sql`select count(*)::int as n from phanglive.roster_devices where roster_id = ${id} and device_id <> ${device}`;
    const [t] = await sql`select count(*)::int as n, coalesce(sum(t.seconds), 0)::text as s, coalesce(max(t.updated_at)::text, '') as at
      from ${theirs(id, device, from)}`;
    return { computers: n.n, tag: [n.n, t.n, t.s, t.at].join("/") };
  },
  async times(id, device, from) {
    const rows = await sql`select ch.handle, t.host_key, coalesce(l.started_at, l.first_seen_at) as at, t.spans
      from ${theirs(id, device, from)} order by l.id, t.host_key`;
    return rows.map((r): Time => ({
      handle: r.handle, host: r.host_key, at: +new Date(r.at),
      spans: (r.spans as { from: string; to: string }[]).map((s) => [+new Date(s.from), +new Date(s.to)]),
    }));
  },
};

/** The times of people on the list, from its other computers. */
const theirs = (id: string, device: string, from: number) => sql`phanglive.host_times t
  join phanglive.lives l on l.id = t.live_id
  join phanglive.channels ch on ch.id = l.channel_id
  join phanglive.roster_devices d on d.device_id = ch.device_id
  where d.roster_id = ${id} and d.device_id <> ${device} and t.host_key <> 'unknown'
    and coalesce(l.started_at, l.first_seen_at) >= ${new Date(from).toISOString()}`;

Deno.serve((req) => handle(req, store));
