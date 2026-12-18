package vendorstore

// Indexed reads for the transcript rows projection (FUG-397): where a turn starts, a bounded range of items,
// the parents of a set of task ids, and the subagent runs of a session. Each statement names an index of
// migration 0041, so none walks the session. A list of ids travels as one JSON array parameter read with
// json_each, so no statement is built from the list.

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	// maxRangeItems bounds one TranscriptRange read.
	maxRangeItems = 5000
	// maxSubagentRelated bounds the items one SubagentRelated read returns.
	maxSubagentRelated = 50000
	// taskExpr is the indexed expression of a nested item's task id; the statements below repeat it verbatim.
	taskExpr = `json_extract(i.metadata,'$.task_id')`

	itemFrom = `SELECT ` + qualifiedItemColumns + ` FROM vendor_transcript_items i
		LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id `
	// parentCandidatesQuery uses the primary key for ids and the task index for task ids; UNION lets each arm
	// pick its own index.
	parentCandidatesQuery = itemFrom + `WHERE i.session_id=? AND i.item_id IN (SELECT value FROM json_each(?))
		UNION ` + itemFrom + `WHERE i.session_id=? AND i.kind='subagent' AND ` + taskExpr + ` IN (SELECT value FROM json_each(?))`
	nestedUnderQuery = itemFrom + `WHERE i.session_id=? AND ` + taskExpr + ` IN (SELECT value FROM json_each(?)) ORDER BY i.sequence`
	// The two arms of SubagentRelated: the Subagent items and the items nested under a task id.
	subagentItemsQuery = `SELECT ` + qualifiedItemColumns + ` FROM (SELECT * FROM vendor_transcript_items i
		WHERE i.session_id=? AND i.kind='subagent' ORDER BY i.sequence DESC LIMIT ?) AS i
		LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id`
	nestedItemsQuery = `SELECT ` + qualifiedItemColumns + ` FROM (SELECT * FROM vendor_transcript_items i
		WHERE i.session_id=? AND ` + taskExpr + ` IS NOT NULL ORDER BY i.sequence DESC LIMIT ?) AS i
		LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id`
)

// TurnStart returns the lowest sequence of the turn's items, and false when the turn has none.
func (s *Store) TurnStart(ctx context.Context, session, turn string) (int64, bool, error) {
	var first sql.NullInt64
	err := s.db.QueryRowContext(ctx,
		`SELECT MIN(sequence) FROM vendor_transcript_items WHERE session_id=? AND turn_id=?`, session, turn).Scan(&first)
	if err != nil {
		return 0, false, fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	return first.Int64, first.Valid, nil
}

// TranscriptRange returns the newest limit items whose sequence is at least from and below before (zero
// before means no upper bound), oldest first.
func (s *Store) TranscriptRange(ctx context.Context, session string, from, before int64, limit int) ([]StoredItem, error) {
	if from < 0 || before < 0 || limit < 1 || limit > maxRangeItems {
		return nil, errcode.New(errcode.InvalidArgument, "invalid page limit")
	}
	if before == 0 {
		return s.queryItems(ctx, newestFrom, session, from, limit)
	}
	return s.queryItems(ctx, newestBetween, session, from, before, limit)
}

func jsonList(ids []string) (string, error) {
	raw, err := json.Marshal(ids)
	if err != nil {
		return "", fmt.Errorf("%w: %w", ErrUnavailable, err)
	}
	return string(raw), nil
}

func bySequence(a, b *StoredItem) int {
	switch {
	case a.Sequence < b.Sequence:
		return -1
	case a.Sequence > b.Sequence:
		return 1
	}
	return 0
}

// sortedUnique orders items by sequence and drops repeats of one id.
func sortedUnique(items []StoredItem) []StoredItem {
	slices.SortStableFunc(items, func(a, b StoredItem) int { return bySequence(&a, &b) })
	return slices.CompactFunc(items, func(a, b StoredItem) bool { return a.ID == b.ID })
}

// ParentCandidates returns the items whose id is one of ids, and the Subagent items whose task id is one of
// them: the possible parents of items nested under those task ids. Metadata only, oldest first.
func (s *Store) ParentCandidates(ctx context.Context, session string, ids []string) ([]StoredItem, error) {
	list, err := jsonList(ids)
	if err != nil {
		return nil, err
	}
	found, err := s.queryItems(ctx, parentCandidatesQuery, session, list, session, list)
	if err != nil {
		return nil, err
	}
	return sortedUnique(found), nil
}

// SubagentRelated returns the session's Subagent items and the items nested under a task id (the children
// of a run), the newest limit of them, metadata only, oldest first. A session without subagents reads
// nothing from the table.
func (s *Store) SubagentRelated(ctx context.Context, session string, limit int) ([]StoredItem, error) {
	if limit < 1 || limit > maxSubagentRelated {
		return nil, errcode.New(errcode.InvalidArgument, "invalid page limit")
	}
	var all []StoredItem
	for _, query := range []string{subagentItemsQuery, nestedItemsQuery} {
		found, err := s.queryItems(ctx, query, session, limit)
		if err != nil {
			return nil, err
		}
		all = append(all, found...)
	}
	all = sortedUnique(all)
	return all[max(0, len(all)-limit):], nil
}

// SubagentRun returns one Subagent item and the items nested under its id or task id, metadata only,
// oldest first, and false when the session has no such run.
func (s *Store) SubagentRun(ctx context.Context, session, run string) ([]StoredItem, bool, error) {
	head, err := s.ParentCandidates(ctx, session, []string{run})
	if err != nil {
		return nil, false, err
	}
	index := slices.IndexFunc(head, func(item StoredItem) bool { return item.ID == run && item.Kind == KindSubagent })
	if index < 0 {
		return nil, false, nil
	}
	keys := []string{run}
	if task := head[index].Metadata.TaskID; task != "" && task != run {
		keys = append(keys, task)
	}
	list, err := jsonList(keys)
	if err != nil {
		return nil, false, err
	}
	children, err := s.queryItems(ctx, nestedUnderQuery, session, list)
	if err != nil {
		return nil, false, err
	}
	return sortedUnique(append(children, head[index])), true, nil
}
