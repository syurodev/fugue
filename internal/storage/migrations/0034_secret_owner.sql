-- FUG-298: records owned by a host service (sshconn now, the database module
-- later) are internal. owner '' is an ordinary user secret; any other value
-- hides the record from ListSecrets, the secrets topic and agent answers, and
-- lets only that service read, replace or delete it.
ALTER TABLE secret_records ADD COLUMN owner TEXT NOT NULL DEFAULT ''
    CHECK (owner IN ('', 'sshconn', 'database'));

-- Take ownership only of records an SSH configuration of the same scope points
-- to. A user record that merely starts with ssh. stays the user's.
UPDATE secret_records SET owner = 'sshconn' WHERE EXISTS (
    SELECT 1 FROM ssh_configs c
    WHERE secret_records.name = 'ssh.' || c.config_id
      AND c.scope_kind = secret_records.scope_kind
      AND c.scope_id = secret_records.scope_id);

-- Clients that resume from a journal cursor already know these records as user
-- secrets. A tombstone per record makes them drop the row; the history stays.
INSERT INTO secret_events (kind, secret_id, scope_kind, scope_id, name, recorded_at)
SELECT 'secret_deleted', secret_id, scope_kind, scope_id, name, COALESCE((SELECT MAX(recorded_at) FROM secret_events), 0)
FROM secret_records WHERE owner = 'sshconn';
