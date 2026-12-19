-- Which computers hold the same sync code, so that each can have the others' times (host_times).
-- A computer is in one list at most; deleting the list or the device ends it.
create table phanglive.roster_devices (
  device_id uuid primary key references phanglive.devices (id) on delete cascade,
  roster_id text not null references phanglive.rosters (id) on delete cascade,
  linked_at timestamptz not null default now()
);
create index roster_devices_roster_idx on phanglive.roster_devices (roster_id);
alter table phanglive.roster_devices enable row level security;
revoke all on phanglive.roster_devices from public, anon, authenticated;
