package vendorstore

// Board read paths (FUG-164) that must stay cheap while many agents spam tool
// calls: every query reads metadata only, takes the whole team's sessions in
// one statement, and reaches the tool-call rows through the partial index of
// migration 0027, so a page of the newest calls costs the page, not the
// history. The SQL names the 'tool_call' kind literally because a partial
// index applies only when the query proves its predicate; KindToolCall pins
// the literal in a test.

import (
	"cmp"
	"context"
	"database/sql"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
)

// spanChunk bounds the sessions one compound statement reads, well inside
// SQLite's compound-select limit.
const spanChunk = 100

// ToolSpanRow is one recorded tool call of a session: when its item was
// created, how long it ran (0 until it finishes) and its status. Name is the
// allowlisted tool name, never arguments.
type ToolSpanRow struct {
	Sequence    int64
	Name        string
	Status      string
	StartedAtMs int64
	DurationMs  int64
}

// SessionsToolSpans returns the newest perSession tool calls of every session
// in sessionIDs, oldest first. Each session is read through its own bounded
// index range, so the cost follows perSession, not the session's history.
func (s *Store) SessionsToolSpans(ctx context.Context, sessionIDs []string, perSession int) (map[string][]ToolSpanRow, error) {
	out := make(map[string][]ToolSpanRow, len(sessionIDs))
	if perSession < 1 {
		return out, nil
	}
	for chunk := range slices.Chunk(sessionIDs, spanChunk) {
		if err := s.readToolSpans(ctx, chunk, perSession, out); err != nil {
			return nil, err
		}
	}
	for id := range out {
		slices.SortFunc(out[id], func(a, b ToolSpanRow) int { return cmp.Compare(a.Sequence, b.Sequence) })
	}
	return out, nil
}

// toolSpanBranchSQL reads one session's newest tool calls. It names the partial
// index of migration 0027, so the read is a bounded reverse range scan that
// skips every other kind of item however many the session holds.
const toolSpanBranchSQL = `SELECT * FROM (SELECT session_id, sequence, created_at,
	COALESCE(json_extract(metadata,'$.tool'),''),
	COALESCE(json_extract(metadata,'$.status'),''),
	COALESCE(json_extract(metadata,'$.duration_millis'),0)
	FROM vendor_transcript_items INDEXED BY idx_vendor_items_tool_calls
	WHERE session_id = ? AND kind = 'tool_call' ORDER BY sequence DESC LIMIT ?)`

func (s *Store) readToolSpans(ctx context.Context, sessionIDs []string, perSession int, out map[string][]ToolSpanRow) error {
	var b strings.Builder
	args := make([]any, 0, len(sessionIDs)*2)
	for i, id := range sessionIDs {
		if i > 0 {
			b.WriteString(" UNION ALL ")
		}
		b.WriteString(toolSpanBranchSQL)
		args = append(args, id, perSession)
	}
	rows, err := s.db.QueryContext(ctx, b.String(), args...)
	if err != nil {
		return fmt.Errorf("%w: read tool spans: %w", ErrUnavailable, err)
	}
	defer closeRows(ctx, rows)
	for rows.Next() {
		var id, created string
		var row ToolSpanRow
		if scanErr := rows.Scan(&id, &row.Sequence, &created, &row.Name, &row.Status, &row.DurationMs); scanErr != nil {
			return fmt.Errorf("%w: scan tool span: %w", ErrUnavailable, scanErr)
		}
		if at, parseErr := time.Parse(time.RFC3339Nano, created); parseErr == nil {
			row.StartedAtMs = at.UnixMilli()
		}
		out[id] = append(out[id], row)
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("%w: iterate tool spans: %w", ErrUnavailable, err)
	}
	return nil
}

// SessionsLastSequence returns the journal sequence of every session in
// sessionIDs with one query. Every append (a new item or an update of one)
// advances it, so an unchanged sequence proves unchanged metrics.
func (s *Store) SessionsLastSequence(ctx context.Context, sessionIDs []string) (map[string]int64, error) {
	out := make(map[string]int64, len(sessionIDs))
	for chunk := range slices.Chunk(sessionIDs, 500) {
		var b strings.Builder
		b.WriteString("SELECT session_id, last_sequence FROM vendor_sessions WHERE session_id IN (")
		b.WriteString(placeholders(len(chunk)))
		b.WriteString(")")
		rows, err := s.db.QueryContext(ctx, b.String(), anyStrings(chunk)...)
		if err != nil {
			return nil, fmt.Errorf("%w: read session sequences: %w", ErrUnavailable, err)
		}
		for rows.Next() {
			var id string
			var seq int64
			if scanErr := rows.Scan(&id, &seq); scanErr != nil {
				closeRows(ctx, rows)
				return nil, fmt.Errorf("%w: scan session sequence: %w", ErrUnavailable, scanErr)
			}
			out[id] = seq
		}
		iterErr := rows.Err()
		closeRows(ctx, rows)
		if iterErr != nil {
			return nil, fmt.Errorf("%w: iterate session sequences: %w", ErrUnavailable, iterErr)
		}
	}
	return out, nil
}

// TaskRef locates the team task a session runs and its state.
type TaskRef struct {
	TeamID string
	TaskID string
	State  TaskState
}

// TaskRefForSession resolves the team task a session runs, without loading the
// team: the tool-call feed asks it for sessions it has not seen, so it is one
// indexed row.
func (s *Store) TaskRefForSession(ctx context.Context, sessionID string) (ref TaskRef, found bool, err error) {
	if sessionID == "" {
		return TaskRef{}, false, nil
	}
	var state string
	err = s.db.QueryRowContext(ctx,
		`SELECT team_id, task_id, state FROM team_tasks WHERE session_id = ? ORDER BY created_at DESC, task_id DESC LIMIT 1`,
		sessionID).Scan(&ref.TeamID, &ref.TaskID, &state)
	if errors.Is(err, sql.ErrNoRows) {
		return TaskRef{}, false, nil
	}
	if err != nil {
		return TaskRef{}, false, fmt.Errorf("%w: query the session task: %w", ErrUnavailable, err)
	}
	ref.State = TaskState(state)
	return ref, true, nil
}

// TeamTailSeq returns a team's last event sequence and state without loading
// its tasks; found is false for an unknown team.
func (s *Store) TeamTailSeq(ctx context.Context, teamID string) (seq int64, state TeamState, found bool, err error) {
	var stateText string
	err = s.db.QueryRowContext(ctx, `SELECT last_seq, state FROM team_records WHERE team_id = ?`, teamID).Scan(&seq, &stateText)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, "", false, nil
	}
	if err != nil {
		return 0, "", false, fmt.Errorf("%w: query the team tail: %w", ErrUnavailable, err)
	}
	return seq, TeamState(stateText), true, nil
}
