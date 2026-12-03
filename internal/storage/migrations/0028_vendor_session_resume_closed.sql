-- FUG-170: a closed session is no longer final (vendor-runtime §10.1). Its
-- vendor conversation can continue, so the session may take the one resume
-- event that moves it to 'starting', and the sequence advance that precedes it.
-- Every other write to a closed row stays refused, and revisions never decrease.
DROP TRIGGER vendor_sessions_advance;
CREATE TRIGGER vendor_sessions_advance BEFORE UPDATE ON vendor_sessions
WHEN NEW.session_id <> OLD.session_id OR NEW.last_sequence < OLD.last_sequence
 OR NEW.policy_revision < OLD.policy_revision
 OR (OLD.state = 'closed' AND NOT (
      NEW.state = 'starting'
      OR (NEW.state = 'closed' AND NEW.last_sequence = OLD.last_sequence + 1)))
BEGIN SELECT RAISE(ABORT,'vendor_sessions: a closed session only resumes and revisions never decrease'); END;
