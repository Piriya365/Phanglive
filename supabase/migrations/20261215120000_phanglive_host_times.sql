-- How long each host was on camera in a live, as the app worked it out on the seller's computer.
-- Names and times only: no pictures and no face data ever come here.
create table phanglive.host_times (
  live_id bigint not null references phanglive.lives (id) on delete cascade,
  -- The app's id of the person; 'unknown' = everybody not on the channel's list, together.
  host_key text not null check (length(host_key) between 1 and 64),
  name text not null default '' check (length(name) <= 120),
  seconds integer not null check (seconds >= 0),
  -- [{"from": timestamptz, "to": timestamptz}, …]
  spans jsonb not null default '[]'::jsonb check (jsonb_typeof(spans) = 'array'),
  updated_at timestamptz not null default now(),
  primary key (live_id, host_key)
);
alter table phanglive.host_times enable row level security;
revoke all on phanglive.host_times from public, anon, authenticated;

-- The same, easy to read: hours per person per live.
create view phanglive.host_hours with (security_invoker = true) as
select ch.handle, t.live_id, coalesce(l.started_at, l.first_seen_at) as live_started_at,
  t.host_key, t.name, t.host_key <> 'unknown' as known, t.seconds,
  round(t.seconds / 60.0, 1) as minutes, round(t.seconds / 3600.0, 2) as hours,
  (t.spans -> 0 ->> 'from')::timestamptz as first_on, (t.spans -> -1 ->> 'to')::timestamptz as last_on,
  t.updated_at
from phanglive.host_times t
join phanglive.lives l on l.id = t.live_id
join phanglive.channels ch on ch.id = l.channel_id;
revoke all on phanglive.host_hours from public, anon, authenticated;
