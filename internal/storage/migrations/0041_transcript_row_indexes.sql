-- FUG-397: indexed reads for the transcript rows projection. The rows read finds the start of a turn with one
-- MIN over (session, turn, sequence) instead of walking the sequence index back 200 rows at a time, and the
-- subagent views read the Subagent items and the items nested under a task id without scanning the session.
-- Items change in place (status, text) without touching these columns, so an update pays nothing here; an
-- insert pays one small entry per index (the three partial indexes hold only subagent and nested items).

CREATE INDEX IF NOT EXISTS idx_vendor_items_turn
    ON vendor_transcript_items (session_id, turn_id, sequence);

CREATE INDEX IF NOT EXISTS idx_vendor_items_subagents
    ON vendor_transcript_items (session_id, sequence)
    WHERE kind = 'subagent';

CREATE INDEX IF NOT EXISTS idx_vendor_items_task
    ON vendor_transcript_items (session_id, json_extract(metadata, '$.task_id'), sequence)
    WHERE json_extract(metadata, '$.task_id') IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_vendor_items_nested
    ON vendor_transcript_items (session_id, sequence)
    WHERE json_extract(metadata, '$.task_id') IS NOT NULL;
