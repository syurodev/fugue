package vendorstore

import (
	"context"
	"fmt"
	"strings"
)

// SessionUsageTotals sums the usage items of one vendor session. It reads the
// metadata column only: tokens and cost are counts, never content (INV-09), so
// it succeeds while the vault is locked.
type SessionUsageTotals struct {
	InputTokens  int64
	OutputTokens int64
	CacheTokens  int64
	// Cost is the vendor-reported price in USD, 0 for subscription accounts
	// that report none.
	Cost float64
}

// ToolCallCount is how many tool-call items a session recorded for one tool
// name. Only the allowlisted metadata tool name is read, never arguments.
type ToolCallCount struct {
	Name  string
	Calls int64
}

// SessionsUsage totals the usage items of every session in sessionIDs with one
// query; sessions without usage items are absent from the result.
func (s *Store) SessionsUsage(ctx context.Context, sessionIDs []string) (map[string]SessionUsageTotals, error) {
	out := make(map[string]SessionUsageTotals, len(sessionIDs))
	if len(sessionIDs) == 0 {
		return out, nil
	}
	var b strings.Builder
	b.WriteString(`
		SELECT session_id,
		       COALESCE(SUM(json_extract(metadata,'$.input_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.output_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.cache_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.cost')),0)
		FROM vendor_transcript_items
		WHERE kind = ? AND session_id IN (`)
	b.WriteString(placeholders(len(sessionIDs)))
	b.WriteString(") GROUP BY session_id")
	rows, err := s.db.QueryContext(ctx, b.String(), append([]any{KindUsage}, anyStrings(sessionIDs)...)...)
	if err != nil {
		return nil, fmt.Errorf("%w: sum session usage: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	for rows.Next() {
		var id string
		var totals SessionUsageTotals
		if scanErr := rows.Scan(&id, &totals.InputTokens, &totals.OutputTokens, &totals.CacheTokens, &totals.Cost); scanErr != nil {
			return nil, fmt.Errorf("%w: scan session usage: %w", ErrUnavailable, scanErr)
		}
		out[id] = totals
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: iterate session usage: %w", ErrUnavailable, err)
	}
	return out, nil
}

// SessionToolCalls is one session's named tool calls: the per-name counts
// (most-called first, name-ordered on ties, capped) and the total of all of
// them, so a caller can tell how many are not listed.
type SessionToolCalls struct {
	Counts []ToolCallCount
	Total  int64
}

// toolCountsSQL counts the named tool calls of n sessions per tool name. It
// names the partial index of migration 0027 so the planner can never fall back
// to scanning every item of the sessions; the index is covering for it.
func toolCountsSQL(n int) string {
	var b strings.Builder
	b.WriteString(`
		SELECT session_id, json_extract(metadata,'$.tool') AS tool, COUNT(*) AS calls
		FROM vendor_transcript_items INDEXED BY idx_vendor_items_tool_calls
		WHERE kind = 'tool_call' AND COALESCE(json_extract(metadata,'$.tool'),'') != ''
		  AND session_id IN (`)
	b.WriteString(placeholders(n))
	b.WriteString(") GROUP BY session_id, tool ORDER BY session_id, calls DESC, tool ASC")
	return b.String()
}

// SessionsToolCalls counts the named tool-call items of every session in
// sessionIDs per tool name with one query over the covering partial index
// (migration 0027), at most perSession names per session.
func (s *Store) SessionsToolCalls(ctx context.Context, sessionIDs []string, perSession int) (map[string]SessionToolCalls, error) {
	out := make(map[string]SessionToolCalls, len(sessionIDs))
	if len(sessionIDs) == 0 {
		return out, nil
	}
	rows, err := s.db.QueryContext(ctx, toolCountsSQL(len(sessionIDs)), anyStrings(sessionIDs)...)
	if err != nil {
		return nil, fmt.Errorf("%w: count session tool calls: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	for rows.Next() {
		var id string
		var c ToolCallCount
		if scanErr := rows.Scan(&id, &c.Name, &c.Calls); scanErr != nil {
			return nil, fmt.Errorf("%w: scan tool calls: %w", ErrUnavailable, scanErr)
		}
		entry := out[id]
		entry.Total += c.Calls
		if len(entry.Counts) < perSession {
			entry.Counts = append(entry.Counts, c)
		}
		out[id] = entry
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: iterate tool calls: %w", ErrUnavailable, err)
	}
	return out, nil
}

func placeholders(n int) string {
	return strings.TrimSuffix(strings.Repeat("?,", n), ",")
}

func anyStrings(in []string) []any {
	out := make([]any, len(in))
	for i := range in {
		out[i] = in[i]
	}
	return out
}

// TeamTaskStartTimes returns, per task, the creation time (unix ms) of its
// TaskStarted event. Metadata only; succeeds while the vault is locked.
func (s *Store) TeamTaskStartTimes(ctx context.Context, teamID string) (map[string]int64, error) {
	rows, err := s.db.QueryContext(ctx, `
		SELECT task_id, MIN(created_at) FROM team_task_events
		WHERE team_id = ? AND event_type = ? AND task_id != '' GROUP BY task_id`,
		teamID, string(EventTaskStarted))
	if err != nil {
		return nil, fmt.Errorf("%w: query task start times: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	out := make(map[string]int64)
	for rows.Next() {
		var id string
		var at int64
		if scanErr := rows.Scan(&id, &at); scanErr != nil {
			return nil, fmt.Errorf("%w: scan task start: %w", ErrUnavailable, scanErr)
		}
		out[id] = at
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: iterate task starts: %w", ErrUnavailable, err)
	}
	return out, nil
}
