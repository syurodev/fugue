package app

import (
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func TestFollowUpToolIsOnlyForDelegators(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	has := func(b SessionBinding) bool {
		views, err := f.tools.List(ctx, b)
		if err != nil {
			t.Fatal(err)
		}
		return slices.ContainsFunc(views, func(v FugueToolView) bool { return v.Name == taskFollowUpToolName })
	}
	if has(f.memberBinding) {
		t.Fatal("a member token lists fugue_task_followup")
	}
	if !has(f.leadBinding) || !has(f.managerBinding) {
		t.Fatal("a lead or team manager token lacks fugue_task_followup")
	}
	_, err := f.tools.Call(ctx, f.memberBinding, taskFollowUpToolName, []byte(`{"task_id":"t-sib","message":"x"}`))
	requireStable(t, err, errcode.NotFound)
}

func TestFollowUpRefusals(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	call := func(b SessionBinding, args string) error {
		var a followUpArgs
		if err := decodeStrictArgs([]byte(args), &a); err != nil {
			return err
		}
		_, err := f.rt.teamTasks.FollowUp(ctx, b.SessionID, &a)
		return err
	}
	mem := `"task_id":"` + f.memberTaskID + `"`

	// Running: not done.
	requireStable(t, call(f.managerBinding, `{`+mem+`,"message":"fix"}`), errcode.TasksTaskNotDone)
	mustCallTool(t, f, f.memberBinding, taskDoneToolName, `{"summary":"ok","status":"succeeded"}`)
	// Review: points at reject.
	err := call(f.managerBinding, `{`+mem+`,"message":"fix"}`)
	requireStable(t, err, errcode.TasksTaskNotDone)
	if !strings.Contains(err.Error(), "fugue_task_reject") {
		t.Fatalf("review refusal = %v, want it to name fugue_task_reject", err)
	}
	mustCallTool(t, f, f.managerBinding, taskAcceptToolName, `{`+mem+`}`)

	// Not the direct delegator: the lead of a grandchild, a manager of a sibling's task.
	requireStable(t, call(f.leadBinding, `{`+mem+`,"message":"fix"}`), errcode.PermissionDenied)
	requireStable(t, call(f.managerBinding, `{"task_id":"`+f.siblingTaskID+`","message":"fix"}`), errcode.PermissionDenied)
	// Scope outside what the manager was given; bad arguments.
	requireStable(t, call(f.managerBinding, `{`+mem+`,"message":"fix","write_scope":["src/**"]}`), errcode.PermissionDenied)
	requireStable(t, call(f.managerBinding, `{`+mem+`,"message":"  "}`), errcode.InvalidArgument)
	requireStable(t, call(f.managerBinding, `{`+mem+`,"message":"fix","deliverable":"zip"}`), errcode.InvalidArgument)

	// Team not active.
	rec, _, err := f.hp.vendorStore.TeamSnapshot(ctx, f.teamID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.hp.vendorStore.AppendTeamEvent(ctx, f.teamID, rec.LastSeq, &vendorstore.AppendTeamEventInput{EventID: "fr", EventType: vendorstore.EventTeamFinalReview}); err != nil {
		t.Fatal(err)
	}
	requireStable(t, call(f.managerBinding, `{`+mem+`,"message":"fix"}`), errcode.FailedPrecondition)
}

func TestFollowUpOfAFailedTaskPointsAtRetry(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	mustCallTool(t, f, f.memberBinding, taskDoneToolName, `{"summary":"bad","status":"failed"}`)
	_, err := f.rt.teamTasks.FollowUp(t.Context(), f.managerBinding.SessionID, &followUpArgs{TaskID: f.memberTaskID, Message: "fix"})
	requireStable(t, err, errcode.TasksTaskNotDone)
	if !strings.Contains(err.Error(), "fugue_task_retry") {
		t.Fatalf("failed refusal = %v, want it to name fugue_task_retry", err)
	}
}

func TestFollowUpLimitRisesOnlyThroughAnApprovedAmend(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	teamID := proposeApprovedTeam(t, f, "fu-amend")
	taskA := durableTaskID(teamID, teamTestTaskA)
	rec, tasks := f.teamSnapshot(t, teamID)
	svc := f.rt.teamTasks
	if got := svc.followUpChainLimit(t.Context(), &rec, tasks, taskA); got != defaultFollowUpChainLimit {
		t.Fatalf("default limit = %d, want %d", got, defaultFollowUpChainLimit)
	}
	text := f.amendThroughTool(t, map[string]any{amendArgTeamID: teamID, "follow_up_limits": []map[string]any{{amendArgBudgetTask: taskA, "limit": 6}}})
	if !containsWaitText(text) {
		t.Fatalf("amend result = %q, want it to wait for the user", text)
	}
	rec, tasks = f.teamSnapshot(t, teamID)
	if got := svc.followUpChainLimit(t.Context(), &rec, tasks, taskA); got != defaultFollowUpChainLimit {
		t.Fatalf("limit before approval = %d, want the default", got)
	}
	if err := f.answerCard(t, "fu-amend-ok", teamAmendToolName, teamAmendQuestionID, decisionApprove, ""); err != nil {
		t.Fatal(err)
	}
	rec, tasks = f.teamSnapshot(t, teamID)
	if got := svc.followUpChainLimit(t.Context(), &rec, tasks, taskA); got != 6 {
		t.Fatalf("limit after approval = %d, want 6", got)
	}
	// Any task of the chain resolves to its root.
	chain := append(slices.Clone(tasks), vendorstore.TaskRecord{TaskID: taskA + "~f1", FollowUpOf: taskA})
	if got := svc.followUpChainLimit(t.Context(), &rec, chain, taskA+"~f1"); got != 6 {
		t.Fatalf("limit seen from a follow-up = %d, want 6", got)
	}
	for _, bad := range []int{3, 17} {
		if err := validateFollowUpLimitEdits([]followUpLimitEdit{{TaskID: taskA, Limit: bad}}); err == nil {
			t.Fatalf("limit %d accepted", bad)
		}
	}
}
