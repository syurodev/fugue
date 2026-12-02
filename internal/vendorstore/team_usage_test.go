package vendorstore

import (
	"math"
	"testing"
)

const usageTestBash = "Bash"

// TestSessionUsageAndToolCallsAggregateMetadataOnly covers the board's
// per-task aggregates: usage items sum, tool calls group by tool name, other
// kinds and other sessions never leak in.
func TestSessionUsageAndToolCallsAggregateMetadataOnly(t *testing.T) {
	t.Parallel()
	s, _ := testStore(t)
	mustCreateOverviewSession(t, s, overviewSession, StateRunning)
	mustCreateOverviewSession(t, s, "other", StateRunning)
	items := []*Item{
		{ID: "u1", TurnID: "t", Kind: KindUsage, Metadata: ItemMetadata{InputTokens: 10, OutputTokens: 5, CacheTokens: 2, Cost: 0.25}},
		{ID: "u2", TurnID: "t", Kind: KindUsage, Metadata: ItemMetadata{InputTokens: 7, OutputTokens: 1}},
		{ID: "c1", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: usageTestBash, Status: ToolSucceeded}},
		{ID: "c2", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: usageTestBash, Status: ToolSucceeded}},
		{ID: "c3", TurnID: "t", Kind: KindToolCall, Metadata: ItemMetadata{Tool: "mcp__docs__search", Status: ToolSucceeded}},
		{ID: "m1", TurnID: "t", Kind: KindAssistantMessage, Metadata: ItemMetadata{Model: "m"}},
	}
	seedUsageItems(t, s, items)

	totals, err := s.SessionUsage(t.Context(), overviewSession)
	if err != nil {
		t.Fatalf("SessionUsage: %v", err)
	}
	if totals.InputTokens != 17 || totals.OutputTokens != 6 || totals.CacheTokens != 2 || math.Abs(totals.Cost-0.25) > 1e-9 {
		t.Fatalf("usage = %+v, want 17/6/2 and 0.25", totals)
	}
	empty, err := s.SessionUsage(t.Context(), "other")
	if err != nil || empty != (SessionUsageTotals{}) {
		t.Fatalf("other session usage = (%+v, %v), want zero", empty, err)
	}
	tools, err := s.SessionToolCalls(t.Context(), overviewSession, 10)
	if err != nil {
		t.Fatalf("SessionToolCalls: %v", err)
	}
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
