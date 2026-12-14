-- ผังไลฟ์: live snapshots and comments sent by the desktop app (Edge Function phanglive-ingest).
-- Own schema, not exposed through the API; RLS on with no policies, so only the function (direct
-- database connection / service role) reads or writes. Nothing outside this schema is touched.

create schema if not exists phanglive;
revoke all on schema phanglive from public, anon, authenticated;

-- One row per app install. The app keeps a random secret; only its SHA-256 is stored here.
create table phanglive.devices (
  id uuid primary key,
  secret_sha256 text not null,
  platform text not null default '',
  app_version text not null default '',
  created_at timestamptz not null default now(),
  last_seen_at timestamptz not null default now()
);

-- A TikTok channel as seen from one install.
create table phanglive.channels (
  id bigint generated always as identity primary key,
  device_id uuid not null references phanglive.devices (id) on delete cascade,
  handle text not null check (handle ~ '^[A-Za-z0-9._]{1,64}$'),
  first_seen_at timestamptz not null default now(),
  last_seen_at timestamptz not null default now(),
  unique (device_id, handle)
);

-- One live of a channel (the app's session id).
create table phanglive.lives (
  id bigint generated always as identity primary key,
  channel_id bigint not null references phanglive.channels (id) on delete cascade,
  session_key text not null check (length(session_key) between 1 and 80),
  started_at timestamptz,
  first_seen_at timestamptz not null default now(),
  last_seen_at timestamptz not null default now(),
  unique (channel_id, session_key)
);

-- Comments as the shared reply account read them, with the time they were made.
create table phanglive.comments (
  id bigint generated always as identity primary key,
  live_id bigint not null references phanglive.lives (id) on delete cascade,
  msg_key text not null check (length(msg_key) between 1 and 200),
  commented_at timestamptz not null,
  kind text not null default '' check (length(kind) <= 20),
  nickname text not null default '' check (length(nickname) <= 200),
  unique_id text not null default '' check (length(unique_id) <= 100),
  body text not null default '' check (length(body) <= 2000),
  status text not null default '' check (length(status) <= 20),
  received_at timestamptz not null default now(),
  unique (live_id, msg_key)
);
create index comments_live_time on phanglive.comments (live_id, commented_at);

-- Snapshots of the live page; the JPEG is in storage bucket phanglive-captures at `path`.
create table phanglive.snapshots (
  id bigint generated always as identity primary key,
  live_id bigint not null references phanglive.lives (id) on delete cascade,
  taken_at timestamptz not null,
  path text not null unique,
  bytes integer not null check (bytes > 0),
  has_video boolean,
  received_at timestamptz not null default now(),
  unique (live_id, taken_at)
);
create index snapshots_taken on phanglive.snapshots (taken_at);

alter table phanglive.devices enable row level security;
alter table phanglive.channels enable row level security;
alter table phanglive.lives enable row level security;
alter table phanglive.comments enable row level security;
alter table phanglive.snapshots enable row level security;
revoke all on all tables in schema phanglive from public, anon, authenticated;

comment on schema phanglive is 'ผังไลฟ์ desktop app: live snapshots and comments, written only by the Edge Function phanglive-ingest.';

-- Private bucket for the snapshot JPEGs (≤ 2 MB, JPEG only). No storage policies: service role only.
insert into storage.buckets (id, name, public, file_size_limit, allowed_mime_types)
values ('phanglive-captures', 'phanglive-captures', false, 2097152, array['image/jpeg'])
on conflict (id) do nothing;
