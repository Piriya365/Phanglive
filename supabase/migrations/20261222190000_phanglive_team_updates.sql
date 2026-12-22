-- Asking the computers with the same sync code to install the newest release: any of them may ask
-- any other. Only a version is asked for; the app takes it from its own release feed, and only
-- with the right signature.
alter table phanglive.roster_devices
  add column app_version text,
  add column seen_at timestamptz,
  add column update_to text,
  add column update_asked_at timestamptz,
  add column update_state text check (update_state in ('asked', 'waiting', 'installing', 'failed')),
  add column update_note text,
  add column update_state_at timestamptz;
comment on column phanglive.roster_devices.update_to is 'The version it was asked to install; done once app_version is as new';
