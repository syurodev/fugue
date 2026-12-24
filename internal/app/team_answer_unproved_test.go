package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// A forwarded question whose asker, lower in the chain, may still be running:
// the card refuses before it resolves, so neither the answer nor the question
// is lost.
func TestQuestionCardStaysAnswerableWhileAProcessIsUnproved(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	f := newActiveTeamFixture(t, nil)
	f.rt.teamTasks.SetRuntime(f.rt.teamDispatch, newTeamWake(&teamWakeDeps{
		Store: f.hp.vendorStore, Sessions: &fakeTaskSessions{}, Roots: f.rt.workspaces.domain,
		Clock: f.clk, IDs: ids.NewSequence("unproved-"), Vault: f.hp.vault, DataDir: t.TempDir(),
	}))
	setSessionReady(t, f, f.session.ID)
	member := f.memberBinding.SessionID
	mustCallTool(t, f, f.memberBinding, taskAskToolName, `{"question":"prod or staging?"}`)
	mustCallTool(t, f, f.managerBinding, taskAnswerToolName, `{"task_id":"`+f.memberTaskID+`","forward_to":"parent"}`)
	mustCallTool(t, f, f.leadBinding, taskAnswerToolName, `{"task_id":"`+f.managerTaskID+`","forward_to":"user"}`)
	card := findQuestionCard(t, f)

	rec, _, err := f.hp.vendorStore.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	appendTeamEventsSeq(t, f.hp.vendorStore, f.teamID, rec.LastSeq, []vendorstore.AppendTeamEventInput{
		{EventID: "unproved-u", TaskID: f.memberTaskID, EventType: vendorstore.EventTaskMarkedUnknown},
	})
	snap, err := f.hp.vendorStore.Snapshot(ctx, member)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = f.hp.vendorStore.Append(ctx, member, snap.LastSequence, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached, ResumeHandle: testResumeHandleUUID,
	}); err != nil {
		t.Fatal(err)
	}
	sessions := f.rt.vendors.sessions
	sessions.holdUnreaped([]string{member})

	answer := func(commandID, outcome string) error {
		cmd := &AnswerInteractionCommand{
			CommandID: commandID, Principal: testAppPrincipal, Incarnation: f.rt.interactions.Incarnation(),
			RequestID: card.RequestID, Outcome: outcome,
		}
		if outcome == OutcomeAnswered {
			cmd.Answers = []InteractionAnswer{{QuestionID: taskQuestionCardID, Text: "use staging"}}
		}
		_, ansErr := f.rt.AnswerInteraction(ctx, cmd)
		return ansErr
	}
	for commandID, outcome := range map[string]string{"refused-answer": OutcomeAnswered, "refused-dismiss": OutcomeCancelled} {
		if got := answer(commandID, outcome); errcode.CodeOf(got) != errcode.FailedPrecondition {
			t.Fatalf("%s = %v, want FailedPrecondition", commandID, got)
		}
	}
	assertTaskStates(t, f, vendorstore.TaskStateAsking, vendorstore.TaskStateUnknown)

	sessions.mu.Lock()
	delete(sessions.unreaped, member)
	sessions.mu.Unlock()
	if got := answer("accepted", OutcomeAnswered); got != nil {
		t.Fatalf("answer after the process is confirmed gone = %v", got)
	}
	assertTaskStates(t, f, vendorstore.TaskStateRunning, vendorstore.TaskStateRunning)
}
