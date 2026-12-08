-- FUG-230: the branch and worktree folder a session works on, read once when
-- the session starts so a session list never runs git. Both are empty for a
-- session created before, or one outside a git checkout.
ALTER TABLE vendor_sessions ADD COLUMN branch TEXT NOT NULL DEFAULT '';
ALTER TABLE vendor_sessions ADD COLUMN worktree_path TEXT NOT NULL DEFAULT '';
