package app

import (
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	draftTestNoSuchTeam = "no-such-team"
	draftTestNoSuchTask = "nope"
	draftTestNotOffered = "maybe"
)

func ptrOf[T any](v T) *T { return &v }

// proposalDraftFixture proposes the valid proposal under a git repository and
// returns its team and its pending card's request.
func proposalDraftFixture(t *testing.T) (*teamProposalFixture, string, string) {
	t.Helper()
	return proposalDraftFixtureIn(t, true)
}

// proposalDraftFixtureIn is proposalDraftFixture with the workspace root a git
// repository or, when asRepo is false, a plain folder (a root that needs a
// repository per agent).
func proposalDraftFixtureIn(t *testing.T, asRepo bool) (*teamProposalFixture, string, string) {
	t.Helper()
	f := newTeamProposalFixture(t, "")
	if asRepo {
		setupTeamReadGitRepo(t, f)
	}
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, validTeamProposalArgs())
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	cards := f.pendingCards(t)
	if len(cards) != 1 {
		t.Fatalf("pending cards = %d, want 1", len(cards))
	}
	return f, teamID, cards[0].RequestID
}

func TestProposalDraftReadsThePendingCard(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	res, err := f.rt.tasksService.ProposalDraft(t.Context(), testAppPrincipal, teamID, requestID, &ProposalEdits{})
	if err != nil {
		t.Fatalf("ProposalDraft: %v", err)
	}
	if want := []string{decisionApprove, decisionApproveEdited, decisionSolo, decisionReject}; !slices.Equal(res.Offered, want) {
		t.Errorf("offered = %v, want %v", res.Offered, want)
	}
	d := res.Draft
	if d.Changed || d.AgentCount != 2 || len(d.Roles) != 1 || d.Roles[0].Name != teamTestRole || len(d.Rows) != 3 {
		t.Errorf("draft = changed %v, agents %d, roles %+v, rows %d", d.Changed, d.AgentCount, d.Roles, len(d.Rows))
	}
	for _, row := range d.Rows {
		if row.ID == teamTestTaskA && (row.FullID != durableTaskID(teamID, teamTestTaskA) || row.ParentID != teamTestLeadTask) {
			t.Errorf("row ids are plan-local with the durable id beside: %+v", row)
		}
	}
}

func TestProposalDraftAppliesEdits(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	svc := f.rt.tasksService
	edited, err := svc.ProposalDraft(t.Context(), testAppPrincipal, teamID, requestID, &ProposalEdits{Removed: []string{teamTestTaskB}})
	if err != nil || !edited.Draft.Changed || edited.Draft.AgentCount != 1 {
		t.Errorf("removed draft = %+v, %v", edited.Draft, err)
	}
	_, err = svc.ProposalDraft(t.Context(), testAppPrincipal, teamID, requestID, &ProposalEdits{Removed: []string{draftTestNoSuchTask}})
	if code := errcode.CodeOf(err); code != errcode.TasksProposalTaskUnknown {
		t.Errorf("an unknown task: %v", err)
	}
}

func TestProposalDraftRefusesWhatIsNotPending(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	svc := f.rt.tasksService
	for _, tc := range []struct {
		name, team, request string
		want                errcode.Code
	}{
		{"another request", teamID, "no-such-request", errcode.TasksProposalNotPending},
		{"no request", teamID, "", errcode.TasksProposalNotPending},
		{"another team", draftTestNoSuchTeam, requestID, errcode.TasksTeamNotFound},
	} {
		if _, err := svc.ProposalDraft(t.Context(), testAppPrincipal, tc.team, tc.request, nil); errcode.CodeOf(err) != tc.want {
			t.Errorf("%s: %v, want %s", tc.name, err, tc.want)
		}
	}
	if _, err := svc.ProposalDraft(t.Context(), "vendor-session:x", teamID, requestID, nil); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Errorf("a vendor session principal: %v", err)
	}
}

func askProposal(t *testing.T, f *teamProposalFixture, teamID, requestID, choice, note string, edits *ProposalEdits) (ProposalAnswerView, error) {
	t.Helper()
	return f.rt.tasksService.ProposalAnswer(t.Context(), testAppPrincipal, &ProposalAnswerQuery{
		TeamID: teamID, RequestID: requestID, Choice: choice, Note: note, Edits: edits,
	})
}

func TestProposalAnswerBuildsTheDecisionText(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	ask := func(choice, note string, edits *ProposalEdits) (ProposalAnswerView, error) {
		return askProposal(t, f, teamID, requestID, choice, note, edits)
	}
	if got, err := ask(decisionApprove, "ignored", &ProposalEdits{Removed: []string{teamTestTaskB}}); err != nil || got != (ProposalAnswerView{QuestionID: "decision", OptionID: decisionApprove}) {
		t.Errorf("approve = %+v, %v: no text, whatever the edits", got, err)
	}
	if got, err := ask(decisionSolo, "do it yourself", nil); err != nil || got.Text != "do it yourself" || got.OptionID != decisionSolo {
		t.Errorf("solo = %+v, %v", got, err)
	}
	if got, err := ask(decisionReject, "no", nil); err != nil || got.Text != "no" {
		t.Errorf("reject = %+v, %v", got, err)
	}
	edits := &ProposalEdits{Roles: []ProposalRoleEdit{{Name: teamTestRole, Model: ptrOf(teamTestModelEdited)}}, Removed: []string{teamTestTaskB}}
	got, err := ask(decisionApproveEdited, "ignored note", edits)
	want := `{"version":1,"roles":[{"name":"` + teamTestRole + `","model":"` + teamTestModelEdited + `"}],"remove_tasks":["` + teamTestTaskB + `"]}`
	if err != nil || got.Text != want {
		t.Fatalf("approve_edited = %q, %v\nwant %q", got.Text, err, want)
	}
	if _, decodeErr := teams.DecodeEditSet([]byte(got.Text)); decodeErr != nil {
		t.Errorf("the host's decoder refuses its own document: %v", decodeErr)
	}
}

func TestProposalAnswerRefusals(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	for _, tc := range []struct {
		name   string
		choice string
		note   string
		edits  *ProposalEdits
		want   errcode.Code
	}{
		{"no edits", decisionApproveEdited, "", nil, errcode.TasksProposalEditsEmpty},
		{"edits that change nothing", decisionApproveEdited, "", &ProposalEdits{}, errcode.TasksProposalEditsEmpty},
		{"a budget over its limit", decisionApproveEdited, "", &ProposalEdits{MaxAgents: ptrOf(65)}, errcode.TasksProposalBudgetInvalid},
		{"a task the plan lacks", decisionApproveEdited, "", &ProposalEdits{Removed: []string{draftTestNoSuchTask}}, errcode.TasksProposalTaskUnknown},
		{"a note over 4 KiB", decisionReject, string(make([]byte, 4097)), nil, errcode.TasksProposalTooLarge},
		{"a choice the card does not offer", draftTestNotOffered, "", nil, errcode.TasksProposalChoiceNotOffered},
	} {
		if _, err := askProposal(t, f, teamID, requestID, tc.choice, tc.note, tc.edits); errcode.CodeOf(err) != tc.want {
			t.Errorf("%s: %v, want %s", tc.name, err, tc.want)
		}
	}
}

// TestProposalAnswerTextIsAcceptedByTheAnswerPath sends the text the host
// built through the unchanged interaction answer path and reads the decided
// plan: the document a client gets here is the one the decide path applies.
func TestProposalAnswerTextIsAcceptedByTheAnswerPath(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixture(t)
	edits := &ProposalEdits{Roles: []ProposalRoleEdit{{Name: teamTestRole, Model: ptrOf(teamTestModelEdited)}}, Removed: []string{teamTestTaskB}}
	ans, err := askProposal(t, f, teamID, requestID, decisionApproveEdited, "", edits)
	if err != nil {
		t.Fatalf("ProposalAnswer: %v", err)
	}
	if answerErr := f.answerCard(t, "cmd-draft-1", teamProposeToolName, ans.QuestionID, ans.OptionID, ans.Text); answerErr != nil {
		t.Fatalf("the answer path refused the host's own document: %v", answerErr)
	}
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatal(err)
	}
	var models []string
	for i := range view.Tasks {
		if view.Tasks[i].HierarchyRole != string(teams.RoleLead) && view.Tasks[i].State != string(vendorstore.TaskStateCancelled) {
			models = append(models, view.Tasks[i].Model)
		}
	}
	if !slices.Equal(models, []string{teamTestModelEdited}) {
		t.Errorf("member models after the edited approval = %v, want one live task on %s", models, teamTestModelEdited)
	}
}

func TestProposalAnswerBlocksApprovalWithoutRepositories(t *testing.T) {
	t.Parallel()
	f, teamID, requestID := proposalDraftFixtureIn(t, false)
	res, err := f.rt.tasksService.ProposalDraft(t.Context(), testAppPrincipal, teamID, requestID, nil)
	if err != nil || res.Draft.RepoBlock == "" || len(res.Draft.MissingRepos) != 2 {
		t.Fatalf("draft = %+v, %v: a plain folder with no repositories blocks both agents", res.Draft, err)
	}
	for _, choice := range []string{decisionApprove, decisionApproveEdited} {
		_, askErr := askProposal(t, f, teamID, requestID, choice, "", &ProposalEdits{Removed: []string{teamTestTaskB}})
		if code := errcode.CodeOf(askErr); code != errcode.TasksProposalRepoInvalid {
			t.Errorf("%s: %v, want %s", choice, askErr, errcode.TasksProposalRepoInvalid)
		}
	}
	if got, askErr := askProposal(t, f, teamID, requestID, decisionSolo, "n", nil); askErr != nil || got.Text != "n" {
		t.Errorf("work solo needs no repository: %+v, %v", got, askErr)
	}
}
