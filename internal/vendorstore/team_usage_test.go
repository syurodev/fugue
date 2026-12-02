package vendorstore

import (
	"math"
	"testing"
)

const (
	usageTestBash  = "Bash"
	usageTestOther = "other"
)

// TestSessionUsageAndToolCallsAggregateMetadataOnly covers the board's
// per-task aggregates: usage items sum, tool calls group by tool name, other
// kinds and other sessions never leak in.
func TestSessionUsageAndToolCallsAggregateMetadataOnly(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	mustCreateOverviewSession(t, s, usageTestOther, StateRunning)
	items := []*Item{
		{ID: "u1", TurnID: "t", Kind: KindUsage, Metadata: ItemMetadata{InputTokens: 10, OutputTokens: 5, CacheTokens: 2, Cost: 0.25}},
		{ID: "u2", TurnID: "t", Kind: KindUsage, Metadata: ItemMetadata{InputTokens: 7, OutputTokens: 1}},
		{ID: "c1", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: usageTestBash, Status: ToolSucceeded}},
		{ID: "c2", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: usageTestBash, Status: ToolSucceeded}},
		{ID: "c3", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: "mcp__docs__search", Status: ToolSucceeded}},
		{ID: "m1", TurnID: "t", Kind: KindAssistantMessage, Metadata: ItemMetadata{Model: "m"}},
	}
	seedUsageItems(t, s, items)

	all, err := s.SessionsUsage(t.Context(), []string{overviewSession, usageTestOther})
	if err != nil {
		t.Fatalf("SessionsUsage: %v", err)
	}
	totals := all[overviewSession]
	if totals.InputTokens != 17 || totals.OutputTokens != 6 || totals.CacheTokens != 2 || math.Abs(totals.Cost-0.25) > 1e-9 {
		t.Fatalf("usage = %+v, want 17/6/2 and 0.25", totals)
	}
	if _, present := all[usageTestOther]; present {
		t.Fatalf("other session usage = %+v, want absent", all[usageTestOther])
	}
	byTool, err := s.SessionsToolCalls(t.Context(), []string{overviewSession, usageTestOther}, 10)
	if err != nil {
		t.Fatalf("SessionsToolCalls: %v", err)
	}
	if len(byTool[usageTestOther]) != 0 {
		t.Fatalf("other session tools = %+v, want none", byTool[usageTestOther])
	}
	tools := byTool[overviewSession]
	if len(tools) != 2 || tools[0] != (ToolCallCount{Name: usageTestBash, Calls: 2}) || tools[1] != (ToolCallCount{Name: "mcp__docs__search", Calls: 1}) {
		t.Fatalf("tools = %+v, want Bash x2 then the mcp tool", tools)
	}
}

func seedUsageItems(t *testing.T, s *Store, items []*Item) {
	t.Helper()
	seq := mustAppendOverview(t, s, 1, &Event{Type: VendorTurnStarted, TurnID: "t", State: StateRunning})
	for _, item := range items {
		seq = mustAppendOverview(t, s, seq, &Event{Type: TranscriptItemRecorded, TurnID: "t", Item: item})
	}
}

// TestSessionsQueriesCapAndHandleNoSessions covers the batch edges: the
// per-session tool cap and an empty session list.
func TestSessionsQueriesCapAndHandleNoSessions(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	seedUsageItems(t, s, []*Item{
		{ID: "c1", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: usageTestBash, Status: ToolSucceeded}},
		{ID: "c2", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: "Read", Status: ToolSucceeded}},
	})
	if capped, capErr := s.SessionsToolCalls(t.Context(), []string{overviewSession}, 1); capErr != nil || len(capped[overviewSession]) != 1 {
		t.Fatalf("per-session cap = (%+v, %v), want one tool", capped, capErr)
	}
	if none, noneErr := s.SessionsUsage(t.Context(), nil); noneErr != nil || len(none) != 0 {
		t.Fatalf("no sessions = (%+v, %v), want empty", none, noneErr)
	}
}
