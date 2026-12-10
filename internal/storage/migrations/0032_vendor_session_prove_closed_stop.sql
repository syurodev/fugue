-- Reconcile a closed session whose stop_proof was 'unknown' once a new host
-- incarnation confirms the leftover process tree is gone: allow the one-way
-- transition stop_proof 'unknown' -> 'proved' on a closed row with every other
-- column unchanged.
DROP TRIGGER vendor_sessions_advance;
CREATE TRIGGER vendor_sessions_advance BEFORE UPDATE ON vendor_sessions
WHEN NEW.session_id <> OLD.session_id OR NEW.last_sequence < OLD.last_sequence
 OR NEW.policy_revision < OLD.policy_revision
 OR (OLD.state = 'closed' AND NOT (
      NEW.state = 'starting'
      OR (NEW.state = 'closed' AND NEW.last_sequence = OLD.last_sequence + 1
      AND NEW.vendor IS OLD.vendor
      AND NEW.account_id IS OLD.account_id
      AND NEW.role IS OLD.role
      AND NEW.team_id IS OLD.team_id
      AND NEW.task_id IS OLD.task_id
      AND NEW.waiting_reason IS OLD.waiting_reason
      AND NEW.approval_mode IS OLD.approval_mode
      AND NEW.policy_revision IS OLD.policy_revision
      AND NEW.resume_handle IS OLD.resume_handle
      AND NEW.process_pid IS OLD.process_pid
      AND NEW.process_start_token IS OLD.process_start_token
      AND NEW.process_scope_unit IS OLD.process_scope_unit
      AND NEW.close_reason IS OLD.close_reason
      AND NEW.stop_proof IS OLD.stop_proof
      AND NEW.created_at IS OLD.created_at
      AND NEW.model IS OLD.model
      AND NEW.effort IS OLD.effort
      AND NEW.workspace_id IS OLD.workspace_id
      AND NEW.workspace_root IS OLD.workspace_root
      AND NEW.permission_mode IS OLD.permission_mode
      AND NEW.payload_bytes IS OLD.payload_bytes)
      OR (NEW.state = 'closed' AND NEW.last_sequence = OLD.last_sequence
      AND OLD.stop_proof = 'unknown' AND NEW.stop_proof = 'proved'
      AND NEW.vendor IS OLD.vendor
      AND NEW.account_id IS OLD.account_id
      AND NEW.role IS OLD.role
      AND NEW.team_id IS OLD.team_id
      AND NEW.task_id IS OLD.task_id
      AND NEW.waiting_reason IS OLD.waiting_reason
      AND NEW.approval_mode IS OLD.approval_mode
      AND NEW.policy_revision IS OLD.policy_revision
      AND NEW.resume_handle IS OLD.resume_handle
      AND NEW.process_pid IS OLD.process_pid
      AND NEW.process_start_token IS OLD.process_start_token
      AND NEW.process_scope_unit IS OLD.process_scope_unit
      AND NEW.close_reason IS OLD.close_reason
      AND NEW.created_at IS OLD.created_at
      AND NEW.model IS OLD.model
      AND NEW.effort IS OLD.effort
      AND NEW.workspace_id IS OLD.workspace_id
      AND NEW.workspace_root IS OLD.workspace_root
      AND NEW.permission_mode IS OLD.permission_mode
      AND NEW.payload_bytes IS OLD.payload_bytes
      AND NEW.title_payload_id IS OLD.title_payload_id
      AND NEW.branch IS OLD.branch
      AND NEW.worktree_path IS OLD.worktree_path)))
BEGIN SELECT RAISE(ABORT,'vendor_sessions: a closed session only resumes and revisions never decrease'); END;
