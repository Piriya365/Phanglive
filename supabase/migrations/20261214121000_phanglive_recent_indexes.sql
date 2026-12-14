-- The ingest function counts what a device sent in the last minute; index the arrival times.
create index comments_received on phanglive.comments (received_at);
create index snapshots_received on phanglive.snapshots (received_at);
