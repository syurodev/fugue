-- FUG-577: the change journal behind the vendor-sessions topic carries the
-- effort the session had when the change committed (vendor-runtime §7.2). The
-- session row already has the column.
ALTER TABLE vendor_session_changes ADD COLUMN effort TEXT NOT NULL DEFAULT '';
