-- FUG-164: tool spans for the team board. The board reads the newest tool
-- calls of every task session and counts calls per tool name, while many
-- agents may record thousands of calls. This partial index holds only the
-- tool-call items, ordered by session and sequence, and carries the tool name,
-- so the newest-N read is a bounded reverse range scan and the per-name count
-- never touches the table rows. Writes pay one small insert per tool call;
-- later updates of the item (status, duration) leave the indexed columns
-- unchanged, so they cost nothing here.

CREATE INDEX IF NOT EXISTS idx_vendor_items_tool_calls
    ON vendor_transcript_items (session_id, sequence, json_extract(metadata, '$.tool'))
    WHERE kind = 'tool_call';
