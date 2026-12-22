-- FUG-577: the change journal behind the vendor-sessions topic carries the
-- effort the session had when the change committed (vendor-runtime §7.2). The
-- session row already has the column.
ALTER TABLE vendor_session_changes ADD COLUMN effort TEXT NOT NULL DEFAULT '';
-- Rows from before this column: the effort of a session was never written
-- after its start until now, so the session row holds what each one had.
UPDATE vendor_session_changes SET effort =
  COALESCE((SELECT effort FROM vendor_sessions s WHERE s.session_id = vendor_session_changes.session_id), '');
