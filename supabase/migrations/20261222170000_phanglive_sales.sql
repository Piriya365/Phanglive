-- What sold in a live, who was on camera then and what was said before it, as the app wrote it
-- down on the seller's computer (Partner Center's numbers, and speech turned into text there; no
-- sound ever comes here). One row a live per computer; the views below take each live once.
create table phanglive.live_sales (
  id bigint generated always as identity primary key,
  channel_id bigint not null references phanglive.channels (id) on delete cascade,
  -- TikTok's id of the broadcast.
  room text not null check (room ~ '^[0-9]{1,30}$'),
  started_at timestamptz,
  -- When the app began to watch the numbers, and the last it saw.
  watched_from timestamptz,
  last_at timestamptz,
  ended boolean not null default false,
  -- The whole live's GMV as Partner Center showed it last (with what was bought after it).
  gmv numeric(14, 2) not null default 0,
  -- Sold before the app began to watch, and while it watched (the rows in `sales`).
  gmv_at_start numeric(14, 2) not null default 0,
  gmv_seen numeric(14, 2) not null default 0,
  pieces_seen numeric(12, 2) not null default 0,
  -- Bought after the live from a link opened in it (read again an hour later and the next morning).
  gmv_after numeric(14, 2) not null default 0,
  pieces_after numeric(12, 2) not null default 0,
  read_again_at timestamptz,
  peak_viewers integer not null default 0,
  heard_minutes numeric(10, 1) not null default 0,
  -- [[ms, gmv, viewers], …] one a minute · [[from ms, to ms], …] when nobody watched
  timeline jsonb not null default '[]'::jsonb check (jsonb_typeof(timeline) = 'array'),
  away jsonb not null default '[]'::jsonb check (jsonb_typeof(away) = 'array'),
  -- [{"id", "name", "from": ms, "to": ms | null}, …]
  pins jsonb not null default '[]'::jsonb check (jsonb_typeof(pins) = 'array'),
  -- [{"id", "name", "pieces", "baht"}, …] all bought from the live, once it was read again
  products jsonb not null default '[]'::jsonb check (jsonb_typeof(products) = 'array'),
  received_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  unique (channel_id, room)
);

create table phanglive.sales (
  live_sales_id bigint not null references phanglive.live_sales (id) on delete cascade,
  sold_at timestamptz not null,
  product_id text not null check (length(product_id) between 1 and 64),
  product text not null default '',
  pieces numeric(12, 2) not null,
  baht numeric(14, 2) not null,
  -- In the 3 minutes before: spoken of, only pinned, neither, or not known.
  reason text not null check (reason in ('said', 'pinned', 'own', 'unknown')),
  -- What was pinned as it sold.
  pinned text,
  -- On camera just before, longest first (by face, not by voice).
  hosts text[] not null default '{}',
  -- What was said in the 3 minutes before.
  said_before text not null default '',
  primary key (live_sales_id, sold_at, product_id)
);

create table phanglive.said (
  live_sales_id bigint not null references phanglive.live_sales (id) on delete cascade,
  said_at timestamptz not null,
  said_to timestamptz not null,
  body text not null,
  primary key (live_sales_id, said_at)
);

alter table phanglive.live_sales enable row level security;
alter table phanglive.sales enable row level security;
alter table phanglive.said enable row level security;
revoke all on phanglive.live_sales, phanglive.sales, phanglive.said from public, anon, authenticated;

-- Each live once: of the computers that watched it, the one that saw the most sold (then the one
-- that heard the most). Its GMV is the highest any of them read.
create view phanglive.sales_lives with (security_invoker = true) as
select distinct on (lower(ch.handle), s.room)
  s.id as live_sales_id, ch.handle, s.room, s.started_at, s.ended,
  max(s.gmv) over w as gmv, s.gmv_at_start, s.gmv_seen, s.pieces_seen,
  max(s.gmv_after) over w as gmv_after, s.peak_viewers, s.heard_minutes,
  count(*) over w as computers, s.updated_at
from phanglive.live_sales s
join phanglive.channels ch on ch.id = s.channel_id
window w as (partition by lower(ch.handle), s.room)
order by lower(ch.handle), s.room, s.gmv_seen desc, s.heard_minutes desc, s.id;

-- Every sale, once: when, what, who was on camera, and what was said before it.
create view phanglive.sales_rows with (security_invoker = true) as
select l.handle, l.room, l.started_at, s.sold_at, s.product, s.pieces, s.baht,
  s.hosts[1] as host, s.hosts, s.reason, s.pinned, s.said_before
from phanglive.sales_lives l
join phanglive.sales s on s.live_sales_id = l.live_sales_id;

-- How much sold with each person on camera. With several there, it counts for the one seen longest.
create view phanglive.sales_by_host with (security_invoker = true) as
select handle, room, started_at, coalesce(host, '(ไม่รู้)') as host,
  sum(pieces) as pieces, sum(baht) as baht,
  count(*) as sales, count(*) filter (where cardinality(hosts) > 1) as sales_with_others
from phanglive.sales_rows
group by handle, room, started_at, coalesce(host, '(ไม่รู้)');

revoke all on phanglive.sales_lives, phanglive.sales_rows, phanglive.sales_by_host from public, anon, authenticated;
