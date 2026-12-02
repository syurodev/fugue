package app

import (
	"fmt"
	"testing"

	"github.com/syurodev/fugue/internal/vendorstore"
)

func TestSpansPerTaskSplitsTheTeamBudget(t *testing.T) {
	t.Parallel()
	cases := []struct{ tasks, want int }{
		{0, maxSpansPerTask},
		{1, maxSpansPerTask},
		{10, maxSpansPerTask},
		{20, teamSpanBudget / 20},
		{1000, minSpansPerTask},
	}
	for _, c := range cases {
		if got := spansPerTask(c.tasks); got != c.want {
			t.Fatalf("spansPerTask(%d) = %d, want %d", c.tasks, got, c.want)
		}
	}
}

func TestSpanViewsDropUnsafeNamesAndClampDurations(t *testing.T) {
	t.Parallel()
	got := spanViews([]vendorstore.ToolSpanRow{
		{Name: toolLineTestName, Status: vendorstore.ToolSucceeded, StartedAtMs: 5, DurationMs: -3},
		{Name: boardTestBadTool, StartedAtMs: 6},
		{Name: boardTestMCPTool, StartedAtMs: 7, DurationMs: 9},
	})
	if len(got) != 2 || got[0].DurationMs != 0 || got[0].Kind != toolKindBuiltin || got[1].Name != boardTestMCPTool || got[1].DurationMs != 9 {
		t.Fatalf("spans = %+v, want the safe two with a clamped duration", got)
	}
}

func TestBoardCacheIsBoundedAndKeyedBySequence(t *testing.T) {
	t.Parallel()
	var b boardState
	b.store("a", &sessionMetrics{seq: 4, calls: 2})
	if m, ok := b.cached("a", 4); !ok || m.calls != 2 {
		t.Fatalf("cached(a, 4) = (%+v, %v), want a hit", m, ok)
	}
	if _, ok := b.cached("a", 5); ok {
		t.Fatal("a moved journal sequence still hit the cache")
	}
	for i := range maxCachedSessions + 5 {
		b.store(fmt.Sprintf("s%d", i), &sessionMetrics{})
	}
	if len(b.cache) > maxCachedSessions {
		t.Fatalf("cached sessions = %d, want at most %d", len(b.cache), maxCachedSessions)
	}
}

// TestSessionMetricsReadOnlyWhenTheJournalMoved proves the refresh path: an
// unchanged sequence serves the cache, an advanced one reads the store again.
func TestSessionMetricsReadOnlyWhenTheJournalMoved(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	seedBoardMetrics(t, f)
	ctx := t.Context()
	svc := f.rt.tasksService
	session := f.memberBinding.SessionID

	first, err := svc.sessionMetricsFor(ctx, []string{session})
	if err != nil || first[session].calls != 3 {
		t.Fatalf("first read = (%+v, %v), want three calls", first[session], err)
	}
	// Plant a marker under the current sequence: only a cache hit returns it.
	marker := first[session]
	marker.calls = 999
	svc.board.store(session, &marker)
	hit, err := svc.sessionMetricsFor(ctx, []string{session})
	if err != nil || hit[session].calls != 999 {
		t.Fatalf("unchanged journal = (%+v, %v), want the cached marker", hit[session], err)
	}

	snap, err := f.hp.vendorStore.Snapshot(ctx, session)
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	extra := &vendorstore.Item{ID: "bc9", TurnID: boardTestTurn, Kind: vendorstore.KindToolCall, Metadata: vendorstore.ItemMetadata{Tool: "Read", Status: vendorstore.ToolRunning}}
	if _, err = f.hp.vendorStore.Append(ctx, session, snap.LastSequence, &vendorstore.Event{Type: vendorstore.TranscriptItemRecorded, TurnID: boardTestTurn, Item: extra}); err != nil {
		t.Fatalf("append: %v", err)
	}
	fresh, err := svc.sessionMetricsFor(ctx, []string{session})
	if err != nil || fresh[session].calls != 4 {
		t.Fatalf("after a new call = (%+v, %v), want a re-read with four calls", fresh[session], err)
	}
	if empty, emptyErr := svc.sessionMetricsFor(ctx, nil); emptyErr != nil || len(empty) != 0 {
		t.Fatalf("no sessions = (%+v, %v), want empty", empty, emptyErr)
	}
}
