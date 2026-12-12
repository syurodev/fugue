package app

import (
	"context"
	"errors"
	"fmt"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// routineWriterWins is how many consecutive times a routine team writer
// commits between a decision's read and its append. It is well above the old
// fixed budget of three and below maxSequenceConflicts.
const routineWriterWins = 20

// racingIDs stands in for the routine writers of one team. Every decision
// asks for its event ID after it read the team and before it appends, so the
// first `remaining` calls append a team event first: the decision's append then
// loses the optimistic sequence race, exactly as it does under load.
type racingIDs struct {
	ids.Generator
	store     *vendorstore.Store
	teamID    string
	remaining atomic.Int32
	wins      atomic.Int32
}

func newRacingIDs(inner ids.Generator, store *vendorstore.Store, teamID string, wins int32) *racingIDs {
	g := &racingIDs{Generator: inner, store: store, teamID: teamID}
	g.remaining.Store(wins)
	return g
}

func (g *racingIDs) NewID() (string, error) {
	if g.remaining.Add(-1) >= 0 {
		if err := g.routineAppend(); err != nil {
			return "", err
		}
	}
	id, err := g.Generator.NewID()
	if err != nil {
		return "", fmt.Errorf("inner ID: %w", err)
	}
	return id, nil
}

func (g *racingIDs) routineAppend() error {
	ctx := context.Background()
	rec, _, err := g.store.TeamSnapshot(ctx, g.teamID)
	if err != nil {
		return fmt.Errorf("racing writer snapshot: %w", err)
	}
	n := g.wins.Add(1)
	_, err = g.store.AppendTeamEvent(ctx, g.teamID, rec.LastSeq, &vendorstore.AppendTeamEventInput{
		EventID: fmt.Sprintf("routine-%s-%d", g.teamID, n), EventType: vendorstore.EventTeamNoted, ProtectedPayload: []byte(`{"note":"routine"}`),
	})
	if err != nil {
		return fmt.Errorf("racing writer append: %w", err)
	}
	return nil
}

func TestRetryOnSequenceConflict(t *testing.T) {
	t.Parallel()
	errOther := errcode.New(errcode.Unavailable, "store down")
	conflict := fmt.Errorf("append: %w", vendorstore.ErrSequenceConflict)
	for _, tc := range []struct {
		name      string
		conflicts int // consecutive conflicts before the attempt stops conflicting
		final     error
		cancelAt  int // cancel the context during this attempt (1-based), 0 never
		wantCalls int
		wantErr   error
	}{
		{name: "lands first try", wantCalls: 1},
		{name: "lands after more conflicts than the old fixed budget", conflicts: routineWriterWins, wantCalls: routineWriterWins + 1},
		{name: "lands on the last attempt", conflicts: maxSequenceConflicts - 1, wantCalls: maxSequenceConflicts},
		{name: "gives up when the budget is spent", conflicts: maxSequenceConflicts + 5, wantCalls: maxSequenceConflicts, wantErr: vendorstore.ErrSequenceConflict},
		{name: "another error is not retried", conflicts: 2, final: errOther, wantCalls: 3, wantErr: errOther},
		{name: "a finished context stops the retries", conflicts: 10, cancelAt: 3, wantCalls: 3, wantErr: context.Canceled},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			calls, err := runConflictingAttempts(t.Context(), conflict, tc.conflicts, tc.final, tc.cancelAt)
			if calls != tc.wantCalls {
				t.Fatalf("attempts = %d, want %d", calls, tc.wantCalls)
			}
			if tc.wantErr == nil && err != nil || tc.wantErr != nil && !errors.Is(err, tc.wantErr) {
				t.Fatalf("err = %v, want %v", err, tc.wantErr)
			}
		})
	}
}

// runConflictingAttempts drives retryOnSequenceConflict with an attempt that
// reports conflict for its first `conflicts` calls and final afterwards, and
// cancels the context during call number cancelAt (0 never).
func runConflictingAttempts(parent context.Context, conflict error, conflicts int, final error, cancelAt int) (int, error) {
	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	calls := 0
	err := retryOnSequenceConflict(ctx, func() error {
		calls++
		if calls == cancelAt {
			cancel()
		}
		if calls <= conflicts {
			return conflict
		}
		return final
	})
	return calls, err
}

// deadlineWaitFixture returns a team whose deadline fired: w1 runs and w2 is
// queued behind it, so both decisions have something to act on.
func deadlineWaitFixture(t *testing.T) (f *budgetsTestFixture, teamID, queuedID string) {
	t.Helper()
	f = newBudgetsTestFixture(t, "")
	args := validTeamProposalArgs()
	args.Budget = &teams.TeamBudget{MaxAgents: 2, MaxDurationSeconds: 300}
	args.Tasks = []teams.ProposedTask{
		{ID: teamTestLeadTask, TeamRole: teams.RoleLead, Role: teamTestRole, Goal: testBudgetLeadGoal, WriteScope: []string{}, Deliverable: teams.DeliverableReport},
		{ID: "w1", ParentTaskID: teamTestLeadTask, TeamRole: teams.RoleMember, Role: teamTestRole, Goal: "Worker one", WriteScope: []string{}, Deliverable: teams.DeliverableReport},
		{ID: "w2", ParentTaskID: teamTestLeadTask, TeamRole: teams.RoleMember, Role: teamTestRole, Goal: "Worker two", WriteScope: []string{}, Deliverable: teams.DeliverableReport, DependsOn: []string{"w1"}},
	}
	teamID = f.approve(t, args, decisionApprove, "")
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	f.clk.Advance(301 * time.Second)
	f.budgets.Step(t.Context())
	rec, _, err := f.hp.vendorStore.TeamSnapshot(t.Context(), teamID)
	if err != nil || rec.WaitingReason != vendorstore.TeamWaitingDeadline {
		t.Fatalf("team waiting = (%q, %v), want %q", rec.WaitingReason, err, vendorstore.TeamWaitingDeadline)
	}
	return f, teamID, durableTaskID(teamID, "w2")
}

// TestTeamDeadlineDecisionLandsDespiteRepeatedSequenceConflicts is FUG-280:
// routine team writers win the sequence race many times in a row, and the
// user's answer on the deadline card still lands.
func TestTeamDeadlineDecisionLandsDespiteRepeatedSequenceConflicts(t *testing.T) {
	t.Parallel()
	for _, option := range []string{teamDeadlineOptionExtend, teamDeadlineOptionCancel} {
		t.Run(option, func(t *testing.T) {
			t.Parallel()
			f, teamID, queuedID := deadlineWaitFixture(t)
			racer := newRacingIDs(f.budgets.deps.IDs, f.hp.vendorStore, teamID, routineWriterWins)
			f.budgets.deps.IDs = racer

			f.answerDeadlineCard(t, teamID, option, "")

			if got := racer.wins.Load(); got != routineWriterWins {
				t.Fatalf("routine writers won %d times, want %d", got, routineWriterWins)
			}
			rec, _, err := f.hp.vendorStore.TeamSnapshot(t.Context(), teamID)
			if err != nil || rec.WaitingReason != "" {
				t.Fatalf("waiting_reason after %s = (%q, %v), want empty", option, rec.WaitingReason, err)
			}
			queued := f.mustTask(t, teamID, queuedID)
			wantQueued := vendorstore.TaskStateCancelled
			if option == teamDeadlineOptionExtend {
				wantQueued = vendorstore.TaskStateQueued
			}
			if queued.State != wantQueued {
				t.Fatalf("queued task after %s = %s, want %s", option, queued.State, wantQueued)
			}
		})
	}
}

// TestUserChannelPostLandsDespiteRepeatedSequenceConflicts covers the other
// user write to a team's log: a post read the team once and was lost to the
// first concurrent append.
func TestUserChannelPostLandsDespiteRepeatedSequenceConflicts(t *testing.T) {
	t.Parallel()
	f := newChannelFixture(t)
	rec := newOriginRecorder()
	racer := newRacingIDs(ids.NewUUIDv7(f.clk, ids.NewDeterministic("racing-post")), f.hp.vendorStore, f.teamID, routineWriterWins)
	svc := NewTasksService(f.hp.vendorStore, rec, f.hp.Vault(), f.clk, racer)

	seq := f.postAndCheck(t, svc, rec, &PostChannelCommand{
		CommandID: "post-racing", TeamID: f.teamID, ToTaskID: f.memAID, Text: "go on",
	}, "chan-a")

	if got := racer.wins.Load(); got != routineWriterWins {
		t.Fatalf("routine writers won %d times, want %d", got, routineWriterWins)
	}
	if line := f.userPostLine(t); line.ChannelSeq != seq {
		t.Fatalf("user post line = #%d, want #%d", line.ChannelSeq, seq)
	}
}
