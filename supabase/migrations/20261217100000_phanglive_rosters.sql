-- The list of hosts (names, photos, face data) shared by the computers that hold the same sync
-- code. The app encrypts everything before it is sent and the code never comes here, so nobody can
-- read these rows from the database: not with a leaked key, not from a backup.
create table phanglive.rosters (
  id text primary key check (id ~ '^[0-9a-f]{64}$'),
  -- SHA-256 of the token that the code gives.
  token_sha256 text not null check (token_sha256 ~ '^[0-9a-f]{64}$'),
  rev integer not null default 1,
  body bytea not null check (octet_length(body) <= 4194304),
  -- The photos the list has now; a photo that leaves it is deleted.
  photos text[] not null default '{}',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create table phanglive.roster_photos (
  roster_id text not null references phanglive.rosters (id) on delete cascade,
  id text not null check (id ~ '^[0-9a-f]{32}$'),
  body bytea not null check (octet_length(body) <= 1572864),
  created_at timestamptz not null default now(),
  primary key (roster_id, id)
);
alter table phanglive.rosters enable row level security;
alter table phanglive.roster_photos enable row level security;
revoke all on phanglive.rosters, phanglive.roster_photos from public, anon, authenticated;
