// ผังไลฟ์ roster (see api.ts). Deployed with verify_jwt off: requests carry an id and a token made
// from the sync code, which api.ts checks. Uses only phanglive.rosters and phanglive.roster_photos.
import "jsr:@supabase/functions-js/edge-runtime.d.ts";
import postgres from "npm:postgres@3.4.5";
import { handle, type Store } from "./api.ts";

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
};

Deno.serve((req) => handle(req, store));
