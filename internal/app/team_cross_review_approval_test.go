package app

// FUG-587: the cross-review flag of a catalog role reaches the review through
// the real approval path (propose, card, sealed decision), not a seeded one.

import (
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/ocr"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const reviewedRoleTOML = "[[roles]]\nname = \"" + gateTestRoleCoder +
	"\"\nvendor = \"claude\"\npermission = \"write\"\ncross_review = true\n"

func reviewedProposalArgs() *ProposeArgs {
	args := validTeamProposalArgs()
	args.Tasks[1].Role = gateTestRoleCoder
	args.Tasks[1].WriteScope = []string{"pkg/**"}
	args.Tasks[1].Deliverable = teams.DeliverableDiff
	return args
}

func TestAnApprovedTeamRunsTheCatalogRolesCrossReview(t *testing.T) {
	t.Parallel()
	tests := []struct{ name, option, edits string }{
		{"approve", decisionApprove, ""},
		{"approve with edits", decisionApproveEdited, `{"version":1,"roles":[{"name":"` + gateTestRoleCoder + `","model":"` + teamTestModelEdited + `"}]}`},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			f := newTeamFixture(t, reviewedRoleTOML, true)
			initRepo(t, f.root)
			teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, reviewedProposalArgs())
			if err != nil {
				t.Fatalf("Propose: %v", err)
			}
			if answerErr := f.answerCard(t, "587-approve", teamProposeToolName, teamDecisionQuestionID, tt.option, tt.edits); answerErr != nil {
				t.Fatalf("approve: %v", answerErr)
			}
			if role := f.roleInForce(t, teamID, gateTestRoleCoder); !role.CrossReview {
				t.Fatalf("decided role = %+v, want cross review on", role)
			}
			assertMemberTaskIsCrossReviewed(t, f, teamID)
		})
	}
}

// assertMemberTaskIsCrossReviewed runs the approved member task to its report
// and asserts another vendor reviewed its diff.
func assertMemberTaskIsCrossReviewed(t *testing.T, f *teamProposalFixture, teamID string) {
	t.Helper()
	const memSess = "sess-587-mem"
	taskID := durableTaskID(teamID, teamTestTaskA)
	if err := f.hp.vendorStore.CreateSession(t.Context(), &vendorstore.Session{
		ID: memSess, Vendor: VendorClaude, AccountID: vendorDefaultAccount,
		Role: string(vendorstore.RoleMember), State: vendorstore.StateReady, ApprovalMode: string(interaction.ModeAuto),
		TeamID: teamID, TaskID: taskID, WorkspaceID: f.wsID, WorkspaceRoot: teamTestRootName,
	}); err != nil {
		t.Fatal(err)
	}
	if err := f.rt.transcripts.RegisterSession(memSess); err != nil {
		t.Fatal(err)
	}
	rec, tasks := f.teamSnapshot(t, teamID)
	task, ok := findTask(tasks, taskID)
	if !ok {
		t.Fatalf("no task %s", taskID)
	}
	seq := rec.LastSeq
	events := []vendorstore.AppendTeamEventInput{
		{EventID: "587-assigned", TaskID: taskID, EventType: vendorstore.EventTaskAssigned, SessionID: memSess},
		{EventID: "587-started", TaskID: taskID, EventType: vendorstore.EventTaskStarted},
	}
	for i := range events {
		var err error
		if seq, err = f.hp.vendorStore.AppendTeamEvent(t.Context(), teamID, seq, &events[i]); err != nil {
			t.Fatalf("event %d: %v", i, err)
		}
	}
	repoDir, err := filepath.EvalSymlinks(f.root)
	if err != nil {
		t.Fatal(err)
	}
	wt := createGateWorktree(t, f, teamID, repoDir, worktreeDirID(task))
	reviewer := &crossReviewFakeAdapter{}
	wireCrossReviewGate(t, f, reviewer, ocr.ProbeResult{})
	writeWorktreeFiles(t, wt, map[string]string{"pkg/api/handler.go": "package api\n\nfunc Handle() error { return nil }\n"})
	if _, err := f.rt.teamTasks.Done(t.Context(), memSess, "implemented", nil, taskStatusSucceeded); err != nil {
		t.Fatalf("Done: %v", err)
	}
	if len(reviewer.calls) != 1 {
		t.Fatalf("reviewer calls = %d, want 1", len(reviewer.calls))
	}
	report := readCrossReviewReport(t, &gateDiffFixture{teamProposalFixture: f, teamID: teamID, taskID: taskID})
	if report.ReviewerVendor != VendorCodex || report.Coverage.ReviewedFiles != 1 {
		t.Fatalf("report = %+v, want one file reviewed by codex", report)
	}
}

// A role the lead adds later under a catalog name keeps the catalog's cross
// review: otherwise proposing without it and amending it in would skip it.
func TestAnAddedCatalogRoleKeepsItsCrossReview(t *testing.T) {
	t.Parallel()
	f := newTeamProposalFixture(t, reviewedRoleTOML)
	teamID := proposeApprovedTeam(t, f, "587-add")
	f.amendThroughTool(t, map[string]any{
		amendArgTeamID: teamID,
		amendArgAddRoles: []map[string]any{
			{amendArgRoleName: gateTestRoleCoder, amendArgVendor: VendorClaude, amendArgPermission: testRiskWrite},
			{amendArgRoleName: "scribe", amendArgVendor: VendorClaude, amendArgPermission: testRiskWrite},
		},
	})
	f.approveAmendCard(t, "587-add-approve")
	if role := f.roleInForce(t, teamID, gateTestRoleCoder); !role.CrossReview {
		t.Fatalf("added role = %+v, want cross review on", role)
	}
	if role := f.roleInForce(t, teamID, "scribe"); role.CrossReview {
		t.Fatalf("new role = %+v, want no cross review", role)
	}
}
