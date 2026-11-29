package workspacememory

import (
	"context"
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"
)

func TestCountUnverifiedAndSnapshotAndEvent(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	env := newTestEnv(t, Config{})

	assertUnverifiedEmpty(ctx, t, env.store)
	setupUnverifiedCountEntries(ctx, t, env)
	assertUnverifiedResults(ctx, t, env)
}

func assertUnverifiedEmpty(ctx context.Context, t *testing.T, store *Store) {
	t.Helper()
	if n, err := store.CountUnverified(ctx, testWSID); err != nil || n != 0 {
		t.Fatalf("CountUnverified empty = (%d, %v), want (0, nil)", n, err)
	}
	byWS, err := store.CountUnverifiedByWorkspace(ctx)
	if err != nil || len(byWS) != 0 {
		t.Fatalf("CountUnverifiedByWorkspace empty = (%v, %v), want empty", byWS, err)
	}
}

func setupUnverifiedCountEntries(ctx context.Context, t *testing.T, env *testEnv) {
	t.Helper()
	e1 := mustAddEntry(ctx, t, env, testWSID, KindFact, "agent-fact-1", "First unverified agent fact.", AuthorAgent)
	e2 := mustAddEntry(ctx, t, env, testWSID, KindNote, "agent-note-2", "Second unverified agent note.", AuthorAgent)
	_ = mustAddEntry(ctx, t, env, testWSID, KindDecision, "user-decision", "Verified user decision.", AuthorUser)
	_ = mustAddEntry(ctx, t, env, "ws-2", KindFact, "ws2-fact", "Workspace 2 unverified fact.", AuthorAgent)

	if _, vErr := env.store.Verify(ctx, &VerifyInput{
		WorkspaceID:      testWSID,
		ID:               e1.ID,
		ExpectedRevision: e1.Revision,
	}); vErr != nil {
		t.Fatalf("Verify e1: %v", vErr)
	}
	env.clk.Advance(time.Second)

	if _, invErr := env.store.Invalidate(ctx, &InvalidateInput{
		WorkspaceID:      testWSID,
		ID:               e2.ID,
		ExpectedRevision: e2.Revision,
		Reason:           "no longer needed",
		Author:           AuthorUser,
	}); invErr != nil {
		t.Fatalf("Invalidate e2: %v", invErr)
	}
}

func mustAddEntry(ctx context.Context, t *testing.T, env *testEnv, wsID string, kind Kind, label, summary string, author Author) Entry {
	t.Helper()
	entry, err := env.store.Add(ctx, &AddInput{
		WorkspaceID: wsID,
		Kind:        kind,
		Label:       label,
		Summary:     summary,
		Body:        summary + " Detailed body for workspace memory entry.",
		Author:      author,
	})
	if err != nil {
		t.Fatalf("Add %s: %v", label, err)
	}
	env.clk.Advance(time.Second)
	return entry
}

func assertUnverifiedResults(ctx context.Context, t *testing.T, env *testEnv) {
	t.Helper()
	if n, nErr := env.store.CountUnverified(ctx, testWSID); nErr != nil || n != 0 {
		t.Fatalf("CountUnverified(%s) = (%d, %v), want (0, nil)", testWSID, n, nErr)
	}
	if n, nErr := env.store.CountUnverified(ctx, "ws-2"); nErr != nil || n != 1 {
		t.Fatalf("CountUnverified(ws-2) = (%d, %v), want (1, nil)", n, nErr)
	}

	byWS, err := env.store.CountUnverifiedByWorkspace(ctx)
	if err != nil {
		t.Fatalf("CountUnverifiedByWorkspace: %v", err)
	}
	if diff := cmp.Diff(map[string]int{"ws-2": 1}, byWS); diff != "" {
		t.Fatalf("CountUnverifiedByWorkspace diff (-want +got):\n%s", diff)
	}

	evs := env.events.snapshot()
	counts := make([]int, 0, len(evs))
	for _, ev := range evs {
		if ev.UnverifiedCount == nil {
			t.Fatalf("expected non-nil UnverifiedCount on event %+v", ev)
		}
		counts = append(counts, *ev.UnverifiedCount)
	}
	wantCounts := []int{1, 2, 2, 1, 1, 0}
	if diff := cmp.Diff(wantCounts, counts); diff != "" {
		t.Fatalf("WrittenEvent.UnverifiedCount sequence diff (-want +got):\n%s", diff)
	}
}

func TestWrittenEventOmitsUnverifiedCountOnCountError(t *testing.T) {
	t.Parallel()
	env := newTestEnv(t, Config{})
	canceledCtx, cancel := context.WithCancel(t.Context())
	cancel()

	env.store.emitWrittenEvent(canceledCtx, &Entry{
		ID:          "mem-err",
		WorkspaceID: testWSID,
		Revision:    1,
		Author:      AuthorAgent,
	}, OpAdd)

	evs := env.events.snapshot()
	if len(evs) != 1 {
		t.Fatalf("events len = %d, want 1", len(evs))
	}
	if evs[0].UnverifiedCount != nil {
		t.Fatalf("UnverifiedCount = %v, want nil on count error", *evs[0].UnverifiedCount)
	}
	raw, err := json.Marshal(evs[0])
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	if strings.Contains(string(raw), "unverified_count") {
		t.Fatalf("expected unverified_count to be omitted from JSON %s", string(raw))
	}
}
