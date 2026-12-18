-- FUG-397: indexed reads for the transcript rows projection. The rows read finds the start of a turn with one
-- MIN over (session, turn, sequence) instead of walking the sequence index back 200 rows at a time, and the
-- subagent views read the Subagent items and the items nested under a task id without scanning the session.
-- Cost: an insert pays one entry per index (the three partial indexes hold only subagent and nested items).
-- An update rewrites an index entry only when an indexed value changed, but the two json_extract indexes
-- evaluate the expression on every metadata update (status, duration) and the partial ones re-test their
-- condition, so a metadata update pays a small per-index check; the turn index is untouched by updates.
-- Building the four indexes on 200,000 items takes about 0.15 s and grows the file by about 6 MB.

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
