package app

// FUG-219 evidence: the role effort the card shows is the effort the task
// starts with, a client cannot send an effort the vendor refuses, and the
// task node reads the proposal role, then the decided (catalog) role.

import (
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	effortTestScout   = "scout"
	effortTestAnalyst = "analyst"
	effortHigh        = "high"
	effortLow         = "low"
)

func effortProposalArgs(role string) *ProposeArgs {
	args := validTeamProposalArgs()
	for i := range args.Tasks {
		args.Tasks[i].Role = role
	}
	return args
}

func effortEditAnswer(t *testing.T, role string, effort teams.Effort) string {
	t.Helper()
	raw, err := json.Marshal(teams.EditSet{Version: teams.EditSetVersion, Roles: []teams.RoleEdit{{Name: role, Effort: effort}}})
	if err != nil {
		t.Fatalf("marshal the edit set: %v", err)
	}
	return string(raw)
}

func taskNodeEffort(t *testing.T, f *teamProposalFixture, teamID, taskID string) string {
	t.Helper()
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	for i := range view.Tasks {
		if view.Tasks[i].TaskID == taskID {
			return view.Tasks[i].Effort
		}
	}
	t.Fatalf("task %s not in the team view", taskID)
	return ""
}

// TestEditedEffortReachesTheTaskStartProfile approves with a changed effort
// and asserts the task node, the decided role and the profile the task start
// resolves all carry it.
func TestEditedEffortReachesTheTaskStartProfile(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	args := effortProposalArgs(effortTestScout)
	args.Roles = []teams.ProposedRole{{Name: effortTestScout, Vendor: teams.VendorClaude, Effort: effortHigh, Permission: teams.PermissionRead}}
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	taskA := durableTaskID(teamID, teamTestTaskA)
	if got := taskNodeEffort(t, f, teamID, taskA); got != effortHigh {
		t.Fatalf("proposed task node effort = %q, want the proposal role's %q", got, effortHigh)
	}
	answer := effortEditAnswer(t, effortTestScout, effortLow)
	if answerErr := f.answerCard(t, "decide-effort", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, answer); answerErr != nil {
		t.Fatalf("approve with the effort edit: %v", answerErr)
	}
	if got := taskNodeEffort(t, f, teamID, taskA); got != effortLow {
		t.Fatalf("decided task node effort = %q, want %q", got, effortLow)
	}
	_, role, failure, err := resolveTaskProfile(t.Context(), f.hp.vendorStore, teamID, taskA, effortTestScout)
	if err != nil || failure != "" {
		t.Fatalf("resolveTaskProfile: failure=%q err=%v", failure, err)
	}
	if role.Effort != effortLow {
		t.Fatalf("task start profile effort = %q, want %q", role.Effort, effortLow)
	}
}

// TestInvalidEditedEffortIsRefused asserts an effort outside the vendor
// allowlist is refused typed and leaves the proposal pending.
func TestInvalidEditedEffortIsRefused(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	for _, bad := range []teams.Effort{"turbo", "--model", "HIGH"} {
		answerErr := f.answerCard(t, "decide-bad-effort-"+string(bad), teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, effortEditAnswer(t, teamTestRole, bad))
		if errcode.CodeOf(answerErr) != errcode.InvalidArgument {
			t.Fatalf("effort %q error = %v, want invalid argument", bad, answerErr)
		}
	}
	if rec, _ := f.teamSnapshot(t, teamID); rec.State != vendorstore.TeamStateProposed {
		t.Fatalf("team state after the refused efforts = %s, want proposed", rec.State)
	}
}

// TestTaskNodeEffortFallsBackToTheDecidedCatalogRole asserts a task without
// a profile override reads the decided catalog role's effort, and empty when
// the role names none.
func TestTaskNodeEffortFallsBackToTheDecidedCatalogRole(t *testing.T) {
	t.Parallel()
	extra := "[[roles]]\nname = \"" + effortTestAnalyst + "\"\nvendor = \"claude\"\neffort = \"medium\"\npermission = \"read\"\n"
	f := newTeamProposalFixture(t, extra)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, effortProposalArgs(effortTestAnalyst))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	if answerErr := f.answerCard(t, "decide-catalog-effort", teamProposeToolName, teamDecisionQuestionID, decisionApprove, ""); answerErr != nil {
		t.Fatalf("approve: %v", answerErr)
	}
	if got := taskNodeEffort(t, f, teamID, durableTaskID(teamID, teamTestTaskA)); got != "medium" {
		t.Fatalf("task node effort = %q, want the catalog role's medium", got)
	}
}

// TestTaskNodeEffortIsEmptyWithoutAnyRoleEffort asserts the vendor default
// shows as empty.
func TestTaskNodeEffortIsEmptyWithoutAnyRoleEffort(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	if got := taskNodeEffort(t, f, teamID, durableTaskID(teamID, teamTestTaskA)); got != "" {
		t.Fatalf("task node effort = %q, want empty", got)
	}
}
