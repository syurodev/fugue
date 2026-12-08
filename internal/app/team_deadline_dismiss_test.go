package app

import (
	"context"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// dismissDeadlineCard answers the pending deadline card with the card's Cancel
// button: a cancelled outcome that carries no option.
func (f *budgetsTestFixture) dismissDeadlineCard(t *testing.T, commandID string) error {
	t.Helper()
	cards := f.pendingCardsTool(t, teamDeadlineToolName)
	if len(cards) != 1 {
		t.Fatalf("pending deadline cards = %d, want 1", len(cards))
	}
	_, err := f.rt.AnswerInteraction(t.Context(), &AnswerInteractionCommand{
		CommandID: commandID, Principal: testAppPrincipal,
		Incarnation: f.rt.interactions.Incarnation(),
		RequestID:   cards[0].RequestID, Outcome: OutcomeCancelled,
	})
	return err
}

// deadlineReachedFixture returns a team whose deadline fired: w1 retry runs,
// w2 and w3 are queued and paused behind the deadline card.
func deadlineReachedFixture(t *testing.T) (f *budgetsTestFixture, teamID, runningID string) {
	t.Helper()
	f = newBudgetsTestFixture(t, "")
	teamID, runningID, _ = verifyAgentCapRetryAndAmend(t, f)
	f.clk.Advance(301 * time.Second)
	f.budgets.Step(t.Context())
	if n := len(f.pendingCardsTool(t, teamDeadlineToolName)); n != 1 {
		t.Fatalf("deadline cards after the deadline = %d, want 1", n)
	}
	return f, teamID, runningID
}

func assertNoDeadlineCardAfterRetention(t *testing.T, f *budgetsTestFixture, teamID string) {
	t.Helper()
	f.clk.Advance(interaction.ResolvedRetentionTTL + time.Minute)
	f.budgets.Step(t.Context())
	if n := len(f.pendingCardsTool(t, teamDeadlineToolName)); n != 0 {
		t.Fatalf("deadline cards after the retention TTL = %d, want 0", n)
	}
	rec, _ := f.teamSnapshot(t, teamID)
	if rec.WaitingReason != "" {
		t.Fatalf("waiting_reason = %q, want empty", rec.WaitingReason)
	}
}

// TestTeamDeadlineCardCancelCancelsQueuedAndNeverReasks covers FUG-228: the
// card's Cancel cancels the queued tasks, keeps running ones, and the card is
// not raised again after the resolved ticket is pruned.
func TestTeamDeadlineCardCancelCancelsQueuedAndNeverReasks(t *testing.T) {
	t.Parallel()
	f, teamID, runningID := deadlineReachedFixture(t)
	if err := f.dismissDeadlineCard(t, "dl-dismiss-"+teamID); err != nil {
		t.Fatalf("dismiss the deadline card: %v", err)
	}
	_, tasks := f.teamSnapshot(t, teamID)
	cancelled := 0
	for i := range tasks {
		switch tasks[i].TaskID {
		case runningID:
			if tasks[i].State != vendorstore.TaskStateRunning {
				t.Fatalf("running task state = %s, want running", tasks[i].State)
			}
		default:
			if tasks[i].State == vendorstore.TaskStateCancelled && tasks[i].FailureCode == teamDeadlineCancelCode {
				cancelled++
			}
		}
	}
	if cancelled != 2 {
		t.Fatalf("queued tasks cancelled with %s = %d, want 2", teamDeadlineCancelCode, cancelled)
	}
	assertNoDeadlineCardAfterRetention(t, f, teamID)
}

// TestTeamDeadlineCardCancelQueuedOptionNeverReasks covers option 2 ending the wait.
func TestTeamDeadlineCardCancelQueuedOptionNeverReasks(t *testing.T) {
	t.Parallel()
	f, teamID, _ := deadlineReachedFixture(t)
	f.answerDeadlineCard(t, teamID, teamDeadlineOptionCancel, "")
	assertNoDeadlineCardAfterRetention(t, f, teamID)
}

// TestTeamDeadlineDecisionHandsTeamOnToNextStep covers the decision handing the
// team to the settle hook, which raises the final review once nothing is queued
// or running.
func TestTeamDeadlineDecisionHandsTeamOnToNextStep(t *testing.T) {
	t.Parallel()
	f, teamID, _ := deadlineReachedFixture(t)
	var settled []string
	f.budgets.deps.OnTeamSettled = func(_ context.Context, id string) { settled = append(settled, id) }
	if err := f.dismissDeadlineCard(t, "dl-settle-"+teamID); err != nil {
		t.Fatalf("dismiss the deadline card: %v", err)
	}
	if len(settled) != 1 || settled[0] != teamID {
		t.Fatalf("settled teams = %v, want [%s]", settled, teamID)
	}
}
