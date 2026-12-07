package app

// FUG-223 evidence: a role proposed with an effort goes back to the vendor
// default on approve-with-edits, the clear reaches the task start profile and
// the task node, it never falls back to the catalog role, and the old edit
// document keeps its meaning.

import (
	"encoding/json"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func clearEditAnswer(t *testing.T, edit *teams.RoleEdit) string {
	t.Helper()
	raw, err := json.Marshal(teams.EditSet{Version: teams.EditSetVersion, Roles: []teams.RoleEdit{*edit}})
	if err != nil {
		t.Fatalf("marshal the edit set: %v", err)
	}
	return string(raw)
}

func approveWithClear(t *testing.T, f *teamProposalFixture, id, role string) {
	t.Helper()
	answer := clearEditAnswer(t, &teams.RoleEdit{Name: role, ClearEffort: true})
	if err := f.answerCard(t, id, teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, answer); err != nil {
		t.Fatalf("approve with the clear: %v", err)
	}
}

// TestClearedEffortStartsTheTaskWithoutEffort proposes high, approves with
// Auto, and asserts the resolved task profile and the task node are empty.
func TestClearedEffortStartsTheTaskWithoutEffort(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	args := effortProposalArgs(effortTestScout)
	args.Roles = []teams.ProposedRole{{Name: effortTestScout, Vendor: teams.VendorClaude, Effort: effortHigh, Permission: teams.PermissionRead}}
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	taskA := durableTaskID(teamID, teamTestTaskA)
	approveWithClear(t, f, "decide-clear", effortTestScout)
	if got := taskNodeEffort(t, f, teamID, taskA); got != "" {
		t.Fatalf("task node effort after the clear = %q, want empty", got)
	}
	_, role, failure, err := resolveTaskProfile(t.Context(), f.hp.vendorStore, teamID, taskA, effortTestScout)
	if err != nil || failure != "" {
		t.Fatalf("resolveTaskProfile: failure=%q err=%v", failure, err)
	}
	if role.Effort != "" {
		t.Fatalf("task start profile effort = %q, want empty", role.Effort)
	}
}

// TestClearedEffortDoesNotFallBackToTheCatalogRole asserts a catalog role
// with an effort starts without one after the clear.
func TestClearedEffortDoesNotFallBackToTheCatalogRole(t *testing.T) {
	t.Parallel()
	extra := "[[roles]]\nname = \"" + effortTestAnalyst + "\"\nvendor = \"claude\"\neffort = \"medium\"\npermission = \"read\"\n"
	f := newTeamProposalFixture(t, extra)
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, effortProposalArgs(effortTestAnalyst))
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	taskA := durableTaskID(teamID, teamTestTaskA)
	approveWithClear(t, f, "decide-clear-catalog", effortTestAnalyst)
	if got := taskNodeEffort(t, f, teamID, taskA); got != "" {
		t.Fatalf("task node effort = %q, want empty, not the catalog medium", got)
	}
	_, role, failure, err := resolveTaskProfile(t.Context(), f.hp.vendorStore, teamID, taskA, effortTestAnalyst)
	if err != nil || failure != "" {
		t.Fatalf("resolveTaskProfile: failure=%q err=%v", failure, err)
	}
	if role.Effort != "" {
		t.Fatalf("task start profile effort = %q, want empty", role.Effort)
	}
}

// TestClearEffortWithAnEffortIsRefused asserts the combination is refused
// typed and leaves the proposal pending.
func TestClearEffortWithAnEffortIsRefused(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	answer := clearEditAnswer(t, &teams.RoleEdit{Name: teamTestRole, Effort: effortLow, ClearEffort: true})
	answerErr := f.answerCard(t, "decide-clear-and-effort", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, answer)
	if errcode.CodeOf(answerErr) != errcode.InvalidArgument {
		t.Fatalf("clear with an effort error = %v, want invalid argument", answerErr)
	}
	if rec, _ := f.teamSnapshot(t, teamID); rec.State != vendorstore.TeamStateProposed {
		t.Fatalf("team state after the refusal = %s, want proposed", rec.State)
	}
}

// TestEditWithoutClearKeepsTheRoleEffort asserts an old edit document (no
// clear_effort, no effort) leaves the proposed effort unchanged.
func TestEditWithoutClearKeepsTheRoleEffort(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, "")
	args := effortProposalArgs(effortTestScout)
	args.Roles = []teams.ProposedRole{{Name: effortTestScout, Vendor: teams.VendorClaude, Effort: effortHigh, Permission: teams.PermissionRead}}
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	old := `{"version":1,"roles":[{"name":"` + effortTestScout + `","model":"sonnet"}]}`
	if answerErr := f.answerCard(t, "decide-old-edit", teamProposeToolName, teamDecisionQuestionID, decisionApproveEdited, old); answerErr != nil {
		t.Fatalf("approve with the old edit set: %v", answerErr)
	}
	taskA := durableTaskID(teamID, teamTestTaskA)
	if got := taskNodeEffort(t, f, teamID, taskA); got != effortHigh {
		t.Fatalf("task node effort = %q, want the unchanged %q", got, effortHigh)
	}
}
