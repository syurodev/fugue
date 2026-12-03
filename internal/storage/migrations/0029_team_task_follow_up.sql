-- FUG-171: follow-up of a done team task (orchestration §5.5). follow_up_of
-- links the new task to the done task it continues and is a chain of its own,
-- apart from retry_of. follow_up_by records who asked (agent or user) so the
-- per-chain limit can count them apart; follow_up_mode and follow_up_reason
-- record the path taken (resumed or fresh) and why a fresh agent was needed.
-- worktree_path is the directory a resumed follow-up reuses from the task it
-- continues; empty means the path derives from the task ID. All are metadata
-- (INV-09): the reason is a fixed code, never text from a vendor.
ALTER TABLE team_tasks ADD COLUMN follow_up_of TEXT NOT NULL DEFAULT '';
ALTER TABLE team_tasks ADD COLUMN follow_up_by TEXT NOT NULL DEFAULT '' CHECK (follow_up_by IN ('', 'agent', 'user'));
ALTER TABLE team_tasks ADD COLUMN follow_up_mode TEXT NOT NULL DEFAULT '' CHECK (follow_up_mode IN ('', 'resumed', 'fresh'));
ALTER TABLE team_tasks ADD COLUMN follow_up_reason TEXT NOT NULL DEFAULT '';
ALTER TABLE team_tasks ADD COLUMN worktree_path TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS idx_team_tasks_follow_up
    ON team_tasks (team_id, follow_up_of) WHERE follow_up_of != '';
