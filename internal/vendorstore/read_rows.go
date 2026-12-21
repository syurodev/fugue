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
	// maxParentIDs bounds the ids of one ParentCandidates read: two windows of ids.
	maxParentIDs = 6000
	// taskExpr is the indexed expression of a nested item's task id; the statements below repeat it verbatim.
	taskExpr = `json_extract(i.metadata,'$.task_id')`

	// The id list is the outer loop (CROSS JOIN fixes the order), so each id is one seek of an index: the
	// primary key for an item id, the task index for a task id.
	listedFrom = `SELECT ` + qualifiedItemColumns + ` FROM json_each(?) j CROSS JOIN vendor_transcript_items i
		LEFT JOIN vendor_turns t ON t.session_id=i.session_id AND t.turn_id=i.turn_id `
	parentCandidatesQuery = listedFrom + `WHERE i.session_id=? AND i.item_id=j.value
		UNION ` + listedFrom + `WHERE i.session_id=? AND i.kind='subagent' AND ` + taskExpr + `=j.value`
	nestedUnderQuery = listedFrom + `WHERE i.session_id=? AND ` + taskExpr + `=j.value AND i.item_id<>? AND (?<=0 OR i.sequence<?) ORDER BY i.sequence DESC LIMIT ?`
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
	if len(ids) > maxParentIDs {
		return nil, errcode.New(errcode.InvalidArgument, "too many ids")
	}
	list, err := jsonList(ids)
	if err != nil {
		return nil, err
	}
	found, err := s.queryItems(ctx, parentCandidatesQuery, list, session, list, session)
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

// SubagentRun returns one Subagent item and the newest limit items nested under its id or task id, metadata
// only, oldest first. A before above zero keeps only the nested items with a lower sequence (an older page);
// the Subagent item itself comes back on every page. found is false when the session has no such run; truncated is true when older nested
// items were left out. Only the run's direct children are read: the run's transcript shows no deeper ones.
func (s *Store) SubagentRun(ctx context.Context, session, run string, before int64, limit int) (items []StoredItem, found, truncated bool, err error) {
	if limit < 1 || limit > maxSubagentRelated {
		return nil, false, false, errcode.New(errcode.InvalidArgument, "invalid page limit")
	}
	head, err := s.ParentCandidates(ctx, session, []string{run})
	if err != nil {
		return nil, false, false, err
	}
	index := slices.IndexFunc(head, func(item StoredItem) bool { return item.ID == run && item.Kind == KindSubagent })
	if index < 0 {
		return nil, false, false, nil
	}
	keys := []string{run}
	if task := head[index].Metadata.TaskID; task != "" && task != run {
		keys = append(keys, task)
	}
	list, err := jsonList(keys)
	if err != nil {
		return nil, false, false, err
	}
	// One more than the limit tells whether anything older was left out.
	children, err := s.queryItems(ctx, nestedUnderQuery, list, session, run, before, before, limit+1)
	if err != nil {
		return nil, false, false, err
	}
	children = sortedUnique(children)
	if truncated = len(children) > limit; truncated {
		children = children[len(children)-limit:]
	}
	return sortedUnique(append(children, head[index])), true, truncated, nil
}
