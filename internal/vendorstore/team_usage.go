package vendorstore

import (
	"context"
	"fmt"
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

// SessionUsage totals the usage items of sessionID.
func (s *Store) SessionUsage(ctx context.Context, sessionID string) (SessionUsageTotals, error) {
	var totals SessionUsageTotals
	err := s.db.QueryRowContext(ctx, `
		SELECT COALESCE(SUM(json_extract(metadata,'$.input_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.output_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.cache_tokens')),0),
		       COALESCE(SUM(json_extract(metadata,'$.cost')),0)
		FROM vendor_transcript_items WHERE session_id = ? AND kind = ?`,
		sessionID, KindUsage,
	).Scan(&totals.InputTokens, &totals.OutputTokens, &totals.CacheTokens, &totals.Cost)
	if err != nil {
		return SessionUsageTotals{}, fmt.Errorf("%w: sum session usage: %w", ErrUnavailable, err)
	}
	return totals, nil
}

// SessionToolCalls counts the tool-call items of sessionID per tool name,
// most-called first and name-ordered on ties. limit bounds the rows read.
func (s *Store) SessionToolCalls(ctx context.Context, sessionID string, limit int) ([]ToolCallCount, error) {
	rows, err := s.db.QueryContext(ctx, `
		SELECT json_extract(metadata,'$.tool') AS tool, COUNT(*) AS calls
		FROM vendor_transcript_items
		WHERE session_id = ? AND kind = ? AND COALESCE(json_extract(metadata,'$.tool'),'') != ''
		GROUP BY tool ORDER BY calls DESC, tool ASC LIMIT ?`,
		sessionID, KindToolCall, limit)
	if err != nil {
		return nil, fmt.Errorf("%w: count session tool calls: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	var out []ToolCallCount
	for rows.Next() {
		var c ToolCallCount
		if scanErr := rows.Scan(&c.Name, &c.Calls); scanErr != nil {
			return nil, fmt.Errorf("%w: scan tool calls: %w", ErrUnavailable, scanErr)
		}
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("%w: iterate tool calls: %w", ErrUnavailable, err)
	}
	return out, nil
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
