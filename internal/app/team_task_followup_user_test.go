package app

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func (h *followUpHarness) tasksService(t *testing.T) *TasksService {
	t.Helper()
	svc := NewTasksService(h.f.store, vendorTaskSessions{svc: h.svc}, h.f.vault, h.f.clock, ids.NewSequence("fu-api-"))
	svc.SetTeamServices(h.tt, nil)
	return svc
}

// teamRecord reads the team record and fails the test when it cannot.
func (h *followUpHarness) teamRecord(t *testing.T) vendorstore.TeamRecord {
	t.Helper()
	rec, _, err := h.f.store.TeamSnapshot(t.Context(), fuTeamID)
	if err != nil {
		t.Fatalf("TeamSnapshot(%s): %v", fuTeamID, err)
	}
	return rec
}

// pendingMail opens the pending mailbox rows of a task without claiming them.
func (h *followUpHarness) pendingMail(t *testing.T, recipient string) []mailboxDigestItem {
	t.Helper()
	ctx := t.Context()
	rows, err := h.f.store.PendingMailboxRows(ctx, fuTeamID, recipient)
	if err != nil {
		t.Fatal(err)
	}
	out := make([]mailboxDigestItem, 0, len(rows))
	for i := range rows {
		raw, openErr := h.f.store.OpenMailboxPayload(ctx, fuTeamID, rows[i].MessageID)
		if openErr != nil {
			t.Fatal(openErr)
		}
		var item mailboxDigestItem
		if err = json.Unmarshal(raw, &item); err != nil {
			t.Fatal(err)
		}
		out = append(out, item)
	}
	return out
}

// requireDelegatorLine checks that the task holds exactly one follow-up line
// carrying the message.
func (h *followUpHarness) requireDelegatorLine(t *testing.T, recipient, message string) {
	t.Helper()
	mail := h.pendingMail(t, recipient)
	if len(mail) != 1 || mail[0].State != followUpStateLine || mail[0].TaskID != fuTaskID || mail[0].Summary != message {
		t.Fatalf("delegator mail = %+v, want one %q line carrying the message", mail, followUpStateLine)
	}
}

// firstUserFollowUp makes the first user follow-up and checks that the
// delegator reads one line and that a repeated command_id makes no second
// task; it returns the new task ID.
func (h *followUpHarness) firstUserFollowUp(t *testing.T, svc *TasksService, leadTask string) string {
	t.Helper()
	ctx := t.Context()
	cmd := &FollowUpTaskCommand{CommandID: "cmd-1", TeamID: fuTeamID, TaskID: fuTaskID, Message: "handle the nil case"}
	first, err := svc.FollowUpTask(ctx, cmd)
	if err != nil {
		t.Fatalf("FollowUpTask: %v", err)
	}
	if first.Task.TaskID != fuTaskID+"~f1" || first.Mode != vendorstore.FollowUpResumed || first.Task.FollowUpOf != fuTaskID || first.Task.FollowUpMode != vendorstore.FollowUpResumed {
		t.Fatalf("result = %+v, want %s~f1 resumed", first, fuTaskID)
	}
	h.requireDelegatorLine(t, leadTask, "handle the nil case")
	again, err := svc.FollowUpTask(ctx, cmd)
	if err != nil || again.Task.TaskID != first.Task.TaskID {
		t.Fatalf("repeated command = (%+v, %v), want the same task", again, err)
	}
	if n := len(mustTeamTasks(t, ctx, h.multiAcctHarness, fuTeamID)); n != 3 {
		t.Fatalf("tasks = %d, want 3 (lead, member, one follow-up): a command_id must not make two", n)
	}
	other := *cmd
	other.Message = "something else"
	_, err = svc.FollowUpTask(ctx, &other)
	requireStable(t, err, errcode.InvalidArgument)
	return first.Task.TaskID
}

func requireInvalidFollowUpCommands(t *testing.T, svc *TasksService) {
	t.Helper()
	for _, bad := range []*FollowUpTaskCommand{
		{TeamID: fuTeamID, TaskID: fuTaskID, Message: "m"},
		{CommandID: "c", TeamID: fuTeamID, TaskID: fuTaskID, Message: " "},
		{CommandID: "c", TeamID: fuTeamID, TaskID: fuTaskID, Message: strings.Repeat("x", maxFollowUpMessageBytes+1)},
	} {
		if _, err := svc.FollowUpTask(t.Context(), bad); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("invalid command %+v = %v, want invalid_argument", bad, err)
		}
	}
}

// userFollowUpChain makes one user follow-up per command ID, accepting each
// result first, and returns the ID of the last one.
func (h *followUpHarness) userFollowUpChain(t *testing.T, svc *TasksService, from string, commandIDs ...string) string {
	t.Helper()
	prev := from
	for i, id := range commandIDs {
		h.accept(t, prev)
		res, err := svc.FollowUpTask(t.Context(), &FollowUpTaskCommand{CommandID: id, TeamID: fuTeamID, TaskID: prev, Message: "go on"})
		if err != nil {
			t.Fatalf("user follow-up %d: %v", i+2, err)
		}
		prev = res.Task.TaskID
	}
	h.accept(t, prev)
	return prev
}

// TestUserFollowUpIsCountedNotLimitedAndDeduplicated covers the Host API
// call: the delegator reads one line, a command_id makes one task, and the
// follow-up counts for the agent's limit although the user is never limited.
func TestUserFollowUpIsCountedNotLimitedAndDeduplicated(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.accept(t, fuTaskID)
	svc := h.tasksService(t)
	leadTask := mustTeamTasks(t, ctx, h.multiAcctHarness, fuTeamID)[0].TaskID

	firstID := h.firstUserFollowUp(t, svc, leadTask)
	requireInvalidFollowUpCommands(t, svc)
	// The task is not done any more as a target of a second chain step: the
	// follow-up is running, so it cannot be followed up yet.
	_, err := svc.FollowUpTask(ctx, &FollowUpTaskCommand{CommandID: "cmd-2", TeamID: fuTeamID, TaskID: firstID, Message: "again"})
	requireStable(t, err, errcode.TasksTaskNotDone)

	// The user counted: two more follow-ups by the user make three, and the
	// agent cannot start another until an amend raises its limit.
	prev := h.userFollowUpChain(t, svc, firstID, "cmd-3", "cmd-4")
	if prev != fuTaskID+"~f3" {
		t.Fatalf("third follow-up = %s, want %s~f3", prev, fuTaskID)
	}
	_, err = h.tt.FollowUp(ctx, fuLeadSes, &followUpArgs{TaskID: prev, Message: "one more"})
	requireStable(t, err, errcode.FailedPrecondition)
	if !strings.Contains(err.Error(), "fugue_team_amend") {
		t.Fatalf("limit refusal = %v, want it to point at fugue_team_amend", err)
	}
	// ...but the user is not stopped by the same chain.
	res, err := svc.FollowUpTask(ctx, &FollowUpTaskCommand{CommandID: "cmd-5", TeamID: fuTeamID, TaskID: prev, Message: "user decides"})
	if err != nil || res.Task.TaskID != fuTaskID+"~f4" {
		t.Fatalf("user follow-up past the agent limit = (%+v, %v), want ~f4", res, err)
	}

	h.f.vault.Lock()
	_, err = svc.FollowUpTask(ctx, &FollowUpTaskCommand{CommandID: "cmd-6", TeamID: fuTeamID, TaskID: prev, Message: "locked"})
	requireStable(t, err, errcode.Unavailable)
}

// revisionDecisions counts the revision decisions after a sequence.
func (h *followUpHarness) revisionDecisions(t *testing.T, sinceSeq int64) int {
	t.Helper()
	events, err := h.f.store.TeamEventsSince(t.Context(), fuTeamID, sinceSeq, 50)
	if err != nil {
		t.Fatal(err)
	}
	var decided int
	for i := range events {
		if events[i].EventType == vendorstore.EventTeamDecided && events[i].Outcome == fuOutcomeRevision {
			decided++
		}
	}
	return decided
}

// TestUserFollowUpInFinalReviewBringsTheTeamBackWithOneDigest is OR-E23 "user
// khi final_review": the revision decision and the follow-up land together,
// the team is active again and the lead reads exactly one line.
func TestUserFollowUpInFinalReviewBringsTheTeamBackWithOneDigest(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	h := newFollowUpHarness(t)
	defer mustCloseActorSessions(t, h.m)
	h.accept(t, fuTaskID)
	leadTask := mustTeamTasks(t, ctx, h.multiAcctHarness, fuTeamID)[0].TaskID
	rec := h.teamRecord(t)
	_, err := h.f.store.AppendTeamEvent(ctx, fuTeamID, rec.LastSeq, &vendorstore.AppendTeamEventInput{EventID: "to-final-review", EventType: vendorstore.EventTeamFinalReview})
	if err != nil {
		t.Fatalf("enter final_review: %v", err)
	}
	svc := h.tasksService(t)

	if _, err = h.tt.FollowUp(ctx, fuLeadSes, &followUpArgs{TaskID: fuTaskID, Message: "agent in final review"}); err == nil {
		t.Fatal("an agent follow-up in final_review succeeded; only the user may")
	}
	res, err := svc.FollowUpTask(ctx, &FollowUpTaskCommand{CommandID: "fr-1", TeamID: fuTeamID, TaskID: fuTaskID, Message: "the lint rule changed, redo the helper"})
	if err != nil {
		t.Fatalf("FollowUpTask(final_review): %v", err)
	}
	if after := h.teamRecord(t); after.State != vendorstore.TeamStateActive {
		t.Fatalf("team = %s, want active again", after.State)
	}
	mail := h.pendingMail(t, leadTask)
	if len(mail) != 1 || mail[0].State != "final_review_rejected" || mail[0].Summary != "the lint rule changed, redo the helper" {
		t.Fatalf("lead mail = %+v, want exactly one final_review_rejected digest carrying the message", mail)
	}
	if got := mustTask(t, ctx, h, res.Task.TaskID); got.FollowUpOf != fuTaskID || got.State != vendorstore.TaskStateRunning {
		t.Fatalf("follow-up = %+v, want running, following %s", got, fuTaskID)
	}
	if decided := h.revisionDecisions(t, rec.LastSeq); decided != 1 {
		t.Fatalf("revision decisions = %d, want 1", decided)
	}
}
