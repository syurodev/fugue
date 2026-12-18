package hostapi

import (
	"errors"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	tasksv1 "github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1/tasksv1connect"
)

const proposalTestBase = "release"

func TestProposalRPCsDenySessionPrincipal(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	v.readySession(t, "cmd-lead", "", t.TempDir())
	_, attachHTTP, attachErr := attachSession(t, v.sockPath, sessionTokens(t, 1)[0])
	if attachErr != nil {
		t.Fatal(attachErr)
	}
	tasks := tasksv1connect.NewTaskServiceClient(attachHTTP, "http://fugue")
	_, draftErr := tasks.GetProposalDraft(t.Context(), connect.NewRequest(&tasksv1.GetProposalDraftRequest{TeamId: testTasksTeamID}))
	_, answerErr := tasks.BuildProposalAnswer(t.Context(), connect.NewRequest(&tasksv1.BuildProposalAnswerRequest{
		TeamId: testTasksTeamID, Choice: tasksv1.ProposalChoice_PROPOSAL_CHOICE_APPROVE,
	}))
	for name, err := range map[string]error{"GetProposalDraft": draftErr, "BuildProposalAnswer": answerErr} {
		if !errors.Is(err, ErrSessionPrincipalDenied) && connect.CodeOf(err) != connect.CodePermissionDenied {
			t.Errorf("session principal %s err = %v, want permission_denied", name, err)
		}
	}
}

func TestProposalEditsOfMapsTheWireEdits(t *testing.T) {
	t.Parallel()
	got, err := proposalEditsOf(&tasksv1.ProposalEdits{
		Roles:         []*tasksv1.ProposalRoleEdit{{Name: "api", Model: new("m"), Effort: new("")}},
		RemovedTasks:  []string{"b"},
		AddedAgents:   []*tasksv1.ProposalAddedAgent{{Role: "docs", Goal: "g", Repo: "svc"}},
		MaxAgents:     new(int32(8)),
		WorkItems:     &tasksv1.ProposalWorkItems{},
		TaskWorkItems: []*tasksv1.ProposalTaskWorkItem{{TaskId: "a", WorkItem: "P-1"}},
		TaskRepos:     []*tasksv1.ProposalTaskRepo{{TaskId: "a", Repo: "svc"}},
		Base:          new(proposalTestBase),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Roles) != 1 || got.Roles[0].Effort == nil || *got.Roles[0].Effort != "" || *got.Roles[0].Model != "m" {
		t.Errorf("roles = %+v: an effort set to empty is Auto, not unset", got.Roles)
	}
	if len(got.Added) != 1 || len(got.TaskWorkItems) != 1 || len(got.TaskRepos) != 1 || len(got.Removed) != 1 {
		t.Errorf("lists = %+v", got)
	}
}

func TestProposalEditsOfKeepsUnsetFieldsUnset(t *testing.T) {
	t.Parallel()
	got, err := proposalEditsOf(&tasksv1.ProposalEdits{MaxAgents: new(int32(8)), WorkItems: &tasksv1.ProposalWorkItems{}, Base: new(proposalTestBase)})
	if err != nil {
		t.Fatal(err)
	}
	if !got.WorkItemsSet || len(got.WorkItems) != 0 || *got.MaxAgents != 8 || got.MaxDurationSeconds != nil || *got.Base != proposalTestBase {
		t.Errorf("edits = %+v: an empty work item list clears, unset budget fields stay unset", got)
	}
	if none, noneErr := proposalEditsOf(&tasksv1.ProposalEdits{}); noneErr != nil || none.WorkItemsSet || none.Base != nil || none.MaxAgents != nil {
		t.Errorf("empty edits = %+v, %v", none, noneErr)
	}
}

func TestProposalEditsOfRefusesOversizedInput(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("x", proposalMaxString+1)
	many := make([]string, proposalMaxList+1)
	cases := map[string]*tasksv1.ProposalEdits{
		"a long model":   {Roles: []*tasksv1.ProposalRoleEdit{{Name: "a", Model: &long}}},
		"a long base":    {Base: &long},
		"many removals":  {RemovedTasks: many},
		"a long goal":    {AddedAgents: []*tasksv1.ProposalAddedAgent{{Role: "a", Goal: strings.Repeat("x", 4*proposalMaxString+1)}}},
		"a long task id": {TaskRepos: []*tasksv1.ProposalTaskRepo{{TaskId: long}}},
	}
	for name, edits := range cases {
		if _, err := proposalEditsOf(edits); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Errorf("%s: %v, want invalid_argument", name, err)
		}
	}
	if _, err := proposalRequestEdits(long, "r", nil); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Errorf("a long team id: %v", err)
	}
}

func TestProtoProposalDraftCarriesTheProblemCode(t *testing.T) {
	t.Parallel()
	res := app.ProposalDraftResult{
		Draft:   &app.ProposalDraftView{Problem: errcode.New(errcode.TasksProposalBudgetInvalid, "too many"), AgentCount: 2, MaxAgents: 70},
		Offered: []string{"reject", "approve"},
	}
	got := protoProposalDraft("team", "req", &res)
	if got.ProblemCode != string(errcode.TasksProposalBudgetInvalid) || got.Problem != "too many" || got.AgentCount != 2 || got.TeamId != "team" {
		t.Errorf("draft = %+v", got)
	}
	want := []tasksv1.ProposalChoice{tasksv1.ProposalChoice_PROPOSAL_CHOICE_APPROVE, tasksv1.ProposalChoice_PROPOSAL_CHOICE_REJECT}
	if len(got.Offered) != 2 || got.Offered[0] != want[0] || got.Offered[1] != want[1] {
		t.Errorf("offered = %v, want %v in card order", got.Offered, want)
	}
}
