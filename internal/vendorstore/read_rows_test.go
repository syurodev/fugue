package vendorstore

import (
	"strings"
	"testing"
)

// seedRows stores turn t1 (user, subagent run-a with task-a, a step under it, a Task tool call), then turn
// t2 (user, a step under task-a, a plain tool call).
func seedRows(t *testing.T, s *Store) {
	t.Helper()
	const (
		taskA     = "task-a"
		succeeded = "succeeded"
		bash      = "Bash"
	)
	item := func(id, turn, kind string, meta ItemMetadata) *Event {
		return &Event{Type: TranscriptItemRecorded, Item: &Item{ID: id, TurnID: turn, Kind: kind, Content: []byte(`{}`), Metadata: meta}}
	}
	events := []*Event{
		{Type: VendorTurnStarted, TurnID: "t1", State: StateRunning},
		item("u1", "t1", KindUserMessage, ItemMetadata{}),
		item("run-a", "t1", KindSubagent, ItemMetadata{Status: "running", TaskID: taskA}),
		item("a-step", "t1", KindToolCall, ItemMetadata{Status: succeeded, Tool: bash, TaskID: taskA}),
		item("task-call", "t1", KindToolCall, ItemMetadata{Status: succeeded, Tool: "Task"}),
		{Type: VendorTurnStarted, TurnID: "t2", State: StateRunning},
		item("u2", "t2", KindUserMessage, ItemMetadata{}),
		item("b-step", "t2", KindToolCall, ItemMetadata{Status: succeeded, Tool: bash, TaskID: taskA}),
		item("plain", "t2", KindToolCall, ItemMetadata{Status: succeeded, Tool: bash}),
	}
	if _, err := s.AppendBatch(t.Context(), "s", 1, events); err != nil {
		t.Fatal(err)
	}
}

func idsOf(items []StoredItem) string {
	ids := make([]string, len(items))
	for i := range items {
		ids[i] = items[i].ID
	}
	return strings.Join(ids, ",")
}

func TestTurnStartAndRangeReadsAreExactAndBounded(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	first, found, err := s.TurnStart(t.Context(), "s", "t2")
	requireNoError(t, err)
	all, err := s.TranscriptRange(t.Context(), "s", 0, 0, 100)
	requireNoError(t, err)
	var wantFirst int64
	for _, item := range all {
		if item.ID == "u2" {
			wantFirst = item.Sequence
		}
	}
	if !found || first != wantFirst {
		t.Fatalf("turn start %d (found %v), want %d", first, found, wantFirst)
	}
	if _, found, err = s.TurnStart(t.Context(), "s", "nope"); err != nil || found {
		t.Fatalf("an unknown turn has no start: %v %v", found, err)
	}
	if got := idsOf(all); got != "u1,run-a,a-step,task-call,u2,b-step,plain" {
		t.Fatalf("range over everything = %s", got)
	}
	bounded, err := s.TranscriptRange(t.Context(), "s", 0, first, 2)
	requireNoError(t, err)
	if got := idsOf(bounded); got != "a-step,task-call" {
		t.Fatalf("the newest items below the bound, oldest first: %s", got)
	}
	tail, err := s.TranscriptRange(t.Context(), "s", first, 0, 100)
	requireNoError(t, err)
	if got := idsOf(tail); got != "u2,b-step,plain" {
		t.Fatalf("from the turn start to the tail: %s", got)
	}
	byCursor, err := s.Transcript(t.Context(), "s", first, 100)
	requireNoError(t, err)
	if got := idsOf(byCursor); got != "u1,run-a,a-step,task-call" {
		t.Fatalf("a cursor read is unchanged by the split statements: %s", got)
	}
}

func TestParentCandidatesAndSubagentReads(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	found, err := s.ParentCandidates(t.Context(), "s", []string{"task-a", "task-call", "nothing"})
	requireNoError(t, err)
	if got := idsOf(found); got != "run-a,task-call" {
		t.Fatalf("parents by id or by task id of a subagent: %s", got)
	}
	related, err := s.SubagentRelated(t.Context(), "s", 100)
	requireNoError(t, err)
	if got := idsOf(related); got != "run-a,a-step,b-step" {
		t.Fatalf("subagent items and the items nested under a task id: %s", got)
	}
	newest, err := s.SubagentRelated(t.Context(), "s", 2)
	requireNoError(t, err)
	if got := idsOf(newest); got != "a-step,b-step" {
		t.Fatalf("the newest two: %s", got)
	}
}

func TestSubagentRunIsBoundedAndParentIdsAreCapped(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	run, ok, cut, err := s.SubagentRun(t.Context(), "s", "run-a", 0, 10)
	requireNoError(t, err)
	if !ok || cut || idsOf(run) != "run-a,a-step,b-step" {
		t.Fatalf("one run with its steps: %v %v %s", ok, cut, idsOf(run))
	}
	run, ok, cut, err = s.SubagentRun(t.Context(), "s", "run-a", 0, 1)
	requireNoError(t, err)
	if !ok || !cut || idsOf(run) != "run-a,b-step" {
		t.Fatalf("a run with more children than the limit keeps the newest and says so: %v %v %s", ok, cut, idsOf(run))
	}
	if _, err = s.ParentCandidates(t.Context(), "s", make([]string, maxParentIDs+1)); err == nil {
		t.Fatal("a list of more ids than the cap is refused")
	}
	if _, ok, _, err = s.SubagentRun(t.Context(), "s", "a-step", 0, 10); err != nil || ok {
		t.Fatalf("an item that is not a run is no run: %v %v", ok, err)
	}
}

// An older page keeps the run item and the children below the cursor.
func TestSubagentRunPagesBelowACursor(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	run, _, _, err := s.SubagentRun(t.Context(), "s", "run-a", 0, 10)
	requireNoError(t, err)
	older, ok, cut, err := s.SubagentRun(t.Context(), "s", "run-a", run[len(run)-1].Sequence, 1)
	requireNoError(t, err)
	if !ok || cut || idsOf(older) != "run-a,a-step" {
		t.Fatalf("an older page of a run: %v %v %s", ok, cut, idsOf(older))
	}
}

// The statements of the rows reads must use the indexes of migration 0041, never scan the session.
func TestRowsReadStatementsUseTheirIndexes(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	const list = `["a","b"]`
	tests := []struct {
		name, query, index string
		args               []any
	}{
		{"turn start", `SELECT MIN(sequence) FROM vendor_transcript_items WHERE session_id=? AND turn_id=?`, "idx_vendor_items_turn", []any{"s", "t"}},
		{"subagent items", subagentItemsQuery, "idx_vendor_items_subagents", []any{"s", 5}},
		{"nested items", nestedItemsQuery, "idx_vendor_items_nested", []any{"s", 5}},
		{"parent candidates", parentCandidatesQuery, "idx_vendor_items_task", []any{list, "s", list, "s"}},
		{"unsettled items", unsettledItemsQuery, "idx_vendor_items_subagents", []any{"s", "s"}},
		{"unsettled nested calls", unsettledItemsQuery, "idx_vendor_items_nested", []any{"s", "s"}},
		{"items of a task id", nestedUnderQuery, "idx_vendor_items_task", []any{list, "s", "run-a", 3, 3, 5}},
		{"newest below a cursor", newestBefore, "vendor_transcript_session_sequence", []any{"s", 5, 5}},
		{"newest from a sequence", newestFrom, "vendor_transcript_session_sequence", []any{"s", 5, 5}},
	}
	for _, tt := range tests {
		joined := queryPlan(t, s, tt.query, tt.args)
		if !strings.Contains(joined, tt.index) {
			t.Errorf("%s: plan %q does not use %s", tt.name, joined, tt.index)
		}
		if strings.Contains(joined, "SCAN vendor_transcript_items") {
			t.Errorf("%s: plan %q scans the table", tt.name, joined)
		}
	}
}

func queryPlan(t *testing.T, s *Store, query string, args []any) string {
	t.Helper()
	rows, err := s.db.QueryContext(t.Context(), "EXPLAIN QUERY PLAN "+query, args...)
	requireNoError(t, err)
	defer closeRows(t.Context(), rows)
	var plan []string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		requireNoError(t, rows.Scan(&id, &parent, &unused, &detail))
		plan = append(plan, detail)
	}
	requireNoError(t, rows.Err())
	return strings.Join(plan, " | ")
}
