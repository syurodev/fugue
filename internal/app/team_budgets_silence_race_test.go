package app

import (
	"context"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	silenceRaceTeam    = "silence-race-team"
	silenceRaceTask    = "silence-race-task"
	silenceRaceSession = "silence-race-session"
)

// FUG-393: evalTeamSilenceWatches read silenceWatch fields outside b.mu while
// ObserveSession wrote them under it.
func TestObserveSessionRacesSilenceWatchEvaluation(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Unix(1_700_000_000, 0))
	b := newTeamBudgets(&teamBudgetsDeps{Clock: clk})
	rec := &vendorstore.TeamRecord{TeamID: silenceRaceTeam}
	tasks := []vendorstore.TaskRecord{{TaskID: silenceRaceTask, SessionID: silenceRaceSession, State: vendorstore.TaskStateRunning, HierarchyRole: vendorstore.RoleMember, UpdatedAt: clk.Now().UnixMilli()}}
	active := map[teamTaskKey]struct{}{}
	// Registers the watch and its session index.
	b.evalTeamSilenceWatches(context.Background(), rec, tasks, clk.Now(), time.Hour, active)

	observe := supervise.Go(t.Context(), "test.observe_session", func(context.Context) error {
		for range 200 {
			b.ObserveSession(silenceRaceSession)
		}
		return nil
	})
	eval := supervise.Go(t.Context(), "test.eval_silence", func(ctx context.Context) error {
		for range 200 {
			b.evalTeamSilenceWatches(ctx, rec, tasks, clk.Now(), time.Hour, map[teamTaskKey]struct{}{})
		}
		return nil
	})
	if err := observe.Wait(); err != nil {
		t.Fatal(err)
	}
	if err := eval.Wait(); err != nil {
		t.Fatal(err)
	}
}
