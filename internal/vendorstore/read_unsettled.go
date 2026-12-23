package vendorstore

// The read behind the settle of a gone vendor process (FUG-593).

import "context"

// Each arm names an index of migration 0041: without that the planner takes the
// (session, kind) index and reads every tool call of the session. The kind of
// the first arm is a literal so its partial index applies.
const unsettledItemsQuery = `SELECT ` + qualifiedItemColumns + ` FROM vendor_transcript_items i INDEXED BY idx_vendor_items_subagents
	LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id
	WHERE i.session_id=? AND i.kind='subagent' AND json_extract(i.metadata,'$.status') IN ('pending','running')
	UNION ALL SELECT ` + qualifiedItemColumns + ` FROM vendor_transcript_items i INDEXED BY idx_vendor_items_nested
	LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id
	WHERE i.session_id=? AND ` + taskExpr + ` IS NOT NULL AND i.kind='tool_call'
		AND json_extract(i.metadata,'$.status') IN ('pending','running')`

// UnsettledItems returns the session's Subagent items and the tool calls nested
// under a task id that are stored as not ended, metadata only. It is not capped:
// a run left out would read as running for good, and the result holds only
// what never ended.
func (s *Store) UnsettledItems(ctx context.Context, session string) ([]StoredItem, error) {
	return s.queryItems(ctx, unsettledItemsQuery, session, session)
}
