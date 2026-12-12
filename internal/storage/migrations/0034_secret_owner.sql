-- FUG-298: records owned by a host service (sshconn now, the database module
-- later) are internal. owner '' is an ordinary user secret; any other value
-- hides the record from ListSecrets, the secrets topic and agent answers, and
-- lets only that service read, replace or delete it.
ALTER TABLE secret_records ADD COLUMN owner TEXT NOT NULL DEFAULT ''
    CHECK (owner IN ('', 'sshconn', 'database'));

-- Backfill the records FUG-285 wrote as ordinary secrets named ssh.<id>.
UPDATE secret_records SET owner = 'sshconn' WHERE name LIKE 'ssh.%';

-- Their put/delete events already sit in the journal; drop them so a catching-up
-- client no longer sees the names.
DELETE FROM secret_events WHERE name LIKE 'ssh.%';
