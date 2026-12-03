package vendorstore

import (
	"database/sql"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"
)

const (
	spanTestTurn    = "t"
	spanTestTeam    = "spans-team"
	spanTestSession = "spans-session"
)

// spanTestEpoch is the fixed time of the test store's fake clock, in unix ms.
func spanTestEpoch() int64 { return time.Date(2026, 11, 8, 0, 0, 0, 0, time.UTC).UnixMilli() }

func seedToolCalls(t *testing.T, s *Store, session string, names []string) int64 {
	t.Helper()
	seq, err := s.Append(t.Context(), session, 1, &Event{Type: VendorTurnStarted, TurnID: spanTestTurn, State: StateRunning})
	requireNoError(t, err)
	for i, name := range names {
		item := &Item{ID: fmt.Sprintf("call-%d", i), TurnID: spanTestTurn, Kind: KindToolCall, Metadata: ItemMetadata{Tool: name, Status: ToolRunning}}
		seq, err = s.Append(t.Context(), session, seq, &Event{Type: TranscriptItemRecorded, TurnID: spanTestTurn, Item: item})
		requireNoError(t, err)
	}
	return seq
}

func finishToolCall(t *testing.T, s *Store, session string, seq int64, id, tool string, durationMs int64) int64 {
	t.Helper()
	done := &Item{ID: id, TurnID: spanTestTurn, Kind: KindToolCall, Revision: 1, Metadata: ItemMetadata{Tool: tool, Status: ToolSucceeded, DurationMillis: durationMs}}
	next, err := s.Append(t.Context(), session, seq, &Event{Type: TranscriptItemUpdated, TurnID: spanTestTurn, Item: done})
	requireNoError(t, err)
	return next
}

func spanNames(rows []ToolSpanRow) []string {
	names := make([]string, 0, len(rows))
	for i := range rows {
		names = append(names, rows[i].Name)
	}
	return names
}

// TestToolCallKindIsTheLiteralTheIndexNeeds pins the kind the SQL spells out:
// a partial index applies only when the query proves its predicate.
func TestToolCallKindIsTheLiteralTheIndexNeeds(t *testing.T) {
	t.Parallel()
	if KindToolCall != "tool_call" {
		t.Fatalf("KindToolCall = %q; the board SQL and migration 0027 name 'tool_call' literally", KindToolCall)
	}
}

// TestSessionsToolSpansReturnNewestCallsOldestFirst covers the bounded read:
// the newest perSession calls, in order, with the finished call's duration and
// status, and nothing from other sessions or other kinds.
func TestSessionsToolSpansReturnNewestCallsOldestFirst(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	mustCreateOverviewSession(t, s, usageTestOther, StateRunning)
	seq := seedToolCalls(t, s, overviewSession, []string{usageTestRead, usageTestBash, usageTestEdit, usageTestGrep, usageTestWrite})
	finishToolCall(t, s, overviewSession, seq, "call-3", usageTestGrep, 250)
	seedToolCalls(t, s, usageTestOther, []string{usageTestOther})

	spans, err := s.SessionsToolSpans(t.Context(), []string{overviewSession, usageTestOther}, 3)
	requireNoError(t, err)
	rows := spans[overviewSession]
	if diff := cmp.Diff([]string{usageTestEdit, usageTestGrep, usageTestWrite}, spanNames(rows)); diff != "" {
		t.Fatalf("newest three calls, oldest first (-want +got):\n%s", diff)
	}
	if rows[1].Status != ToolSucceeded || rows[1].DurationMs != 250 || rows[2].Status != ToolRunning || rows[2].DurationMs != 0 {
		t.Fatalf("finished/running calls = %+v, want succeeded 250ms and a running call", rows)
	}
	if rows[0].StartedAtMs != spanTestEpoch() {
		t.Fatalf("started_at = %d, want the item creation time", rows[0].StartedAtMs)
	}
	if got := spanNames(spans[usageTestOther]); len(got) != 1 || got[0] != usageTestOther {
		t.Fatalf("other session spans = %v, want its own call only", got)
	}
}

func TestSessionsToolSpansEmptyInputs(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	if none, err := s.SessionsToolSpans(t.Context(), nil, 3); err != nil || len(none) != 0 {
		t.Fatalf("no sessions = (%+v, %v), want empty", none, err)
	}
	if none, err := s.SessionsToolSpans(t.Context(), []string{overviewSession}, 0); err != nil || len(none) != 0 {
		t.Fatalf("zero cap = (%+v, %v), want empty", none, err)
	}
}

// TestSessionsToolSpansChunkLargeSessionLists covers the compound-select bound:
// more sessions than one chunk still read, each with its own calls.
func TestSessionsToolSpansChunkLargeSessionLists(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	ids := make([]string, 0, spanChunk+5)
	for i := range spanChunk + 5 {
		id := fmt.Sprintf("chunk-%03d", i)
		ids = append(ids, id)
		requireNoError(t, s.CreateSession(t.Context(), &Session{ID: id, Vendor: "v", AccountID: "a", Role: "r", State: StateRunning}))
		seedToolCalls(t, s, id, []string{usageTestBash})
	}
	spans, err := s.SessionsToolSpans(t.Context(), ids, 2)
	requireNoError(t, err)
	if len(spans) != len(ids) {
		t.Fatalf("sessions with spans = %d, want %d", len(spans), len(ids))
	}
}

// TestSessionsToolCallsCountAndTotal covers the per-session split of listed
// names and the total of all named calls.
func TestSessionsToolCallsCountAndTotal(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	seedToolCalls(t, s, overviewSession, []string{usageTestBash, usageTestBash, usageTestRead, usageTestEdit})
	got, err := s.SessionsToolCalls(t.Context(), []string{overviewSession}, 2)
	requireNoError(t, err)
	calls := got[overviewSession]
	if calls.Total != 4 || len(calls.Counts) != 2 || calls.Counts[0] != (ToolCallCount{Name: usageTestBash, Calls: 2}) {
		t.Fatalf("calls = %+v, want total 4 with the two most-called names", calls)
	}
}

// TestSessionsLastSequenceAdvancesOnEveryAppend proves the cache key moves
// when a session records a new item and when it updates one.
func TestSessionsLastSequenceAdvancesOnEveryAppend(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	mustCreateOverviewSession(t, s, usageTestOther, StateRunning)
	fresh, err := s.SessionsLastSequence(t.Context(), []string{usageTestOther})
	requireNoError(t, err)
	seq := seedToolCalls(t, s, overviewSession, []string{usageTestBash})
	got, err := s.SessionsLastSequence(t.Context(), []string{overviewSession, usageTestOther, "missing"})
	requireNoError(t, err)
	if got[overviewSession] != seq || got[usageTestOther] != fresh[usageTestOther] {
		t.Fatalf("sequences = %+v, want %d and the untouched session's %d", got, seq, fresh[usageTestOther])
	}
	if _, present := got["missing"]; present {
		t.Fatalf("an unknown session has a sequence: %+v", got)
	}
	next := finishToolCall(t, s, overviewSession, seq, "call-0", usageTestBash, 5)
	after, err := s.SessionsLastSequence(t.Context(), []string{overviewSession})
	requireNoError(t, err)
	if after[overviewSession] != next || next <= seq {
		t.Fatalf("sequence after an update = %d (append returned %d), want it past %d", after[overviewSession], next, seq)
	}
}

// seedSpanTeam creates a team whose member task runs spanTestSession.
func seedSpanTeam(t *testing.T, s *Store) (member string, seq int64) {
	t.Helper()
	requireNoError(t, s.CreateSession(t.Context(), &Session{ID: spanTestSession, Vendor: "v", AccountID: "a", Role: "r", State: StateRunning}))
	seq = seedChannelTeam(t, s, spanTestTeam, nil)
	member = spanTestTeam + "-a"
	seq = appendSeq(t, s, spanTestTeam, seq, []AppendTeamEventInput{
		{EventID: "as-spans", TaskID: member, EventType: EventTaskAssigned, SessionID: spanTestSession},
		{EventID: "st-spans", TaskID: member, EventType: EventTaskStarted},
	})
	return member, seq
}

func TestTaskRefForSession(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	member, _ := seedSpanTeam(t, s)
	ref, found, err := s.TaskRefForSession(t.Context(), spanTestSession)
	if err != nil || !found || ref.TeamID != spanTestTeam || ref.TaskID != member || ref.State != TaskStateRunning {
		t.Fatalf("task ref = (%+v, %v, %v), want the running member task", ref, found, err)
	}
	for _, id := range []string{"", "unassigned-session"} {
		if _, found, err = s.TaskRefForSession(t.Context(), id); err != nil || found {
			t.Fatalf("session %q = (found %v, %v), want not found", id, found, err)
		}
	}
}

func TestTeamTailSeq(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	if _, _, found, err := s.TeamTailSeq(t.Context(), "no-such-team"); err != nil || found {
		t.Fatalf("unknown team tail = (found %v, %v), want not found", found, err)
	}
	_, seq := seedSpanTeam(t, s)
	tail, state, found, err := s.TeamTailSeq(t.Context(), spanTestTeam)
	if err != nil || !found || tail != seq || state != TeamStateActive {
		t.Fatalf("tail = (%d, %s, %v, %v), want (%d, active, true, nil)", tail, state, found, err, seq)
	}
}

func TestTeamTaskStartTimes(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	member, _ := seedSpanTeam(t, s)
	starts, err := s.TeamTaskStartTimes(t.Context(), spanTestTeam)
	requireNoError(t, err)
	if starts[member] != spanTestEpoch() {
		t.Fatalf("start times = %+v, want the member's TaskStarted time", starts)
	}
	if _, present := starts[spanTestTeam+"-b"]; present {
		t.Fatalf("a task that never started has a start time: %+v", starts)
	}
}

func explainPlan(t *testing.T, db *sql.DB, query string, args ...any) string {
	t.Helper()
	rows, err := db.QueryContext(t.Context(), "EXPLAIN QUERY PLAN "+query, args...)
	requireNoError(t, err)
	defer func() { requireNoError(t, rows.Close()) }()
	var plan strings.Builder
	for rows.Next() {
		var id, parent, unused int
		var detail string
		requireNoError(t, rows.Scan(&id, &parent, &unused, &detail))
		plan.WriteString(detail + "\n")
	}
	requireNoError(t, rows.Err())
	return plan.String()
}

// TestToolCallQueriesUseThePartialIndex proves the board's hot reads are served
// by the partial index of migration 0027, not by scanning the session's items.
func TestToolCallQueriesUseThePartialIndex(t *testing.T) {
	t.Parallel()
	_, db := testStore(t)
	plans := map[string]string{
		"newest spans":    explainPlan(t, db, toolSpanBranchSQL, "s", 5),
		"per-name counts": explainPlan(t, db, toolCountsSQL(1), "s"),
	}
	for name, plan := range plans {
		if !strings.Contains(plan, "idx_vendor_items_tool_calls") {
			t.Fatalf("%s plan does not use the partial index:\n%s", name, plan)
		}
	}
}
