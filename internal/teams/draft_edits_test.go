package teams

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestBuildDocumentFields(t *testing.T) {
	t.Parallel()
	runBuildCases(t, nil, []buildCase{
		{name: "starts unchanged", base: draftFixture(), want: noEdits},
		{
			name: "a model change and a removal use plan-local ids", base: draftFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleUI, Model: ptr("gpt-5-mini")}}, Removed: []string{roleAPI}},
			want:  `{"version":1,"roles":[{"name":"ui","model":"gpt-5-mini"}],"remove_tasks":["api"]}`,
		},
		{
			name: "reverting an edit is unchanged", base: draftFixture(),
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleUI, Model: ptr(modelGPT5)}}}, want: noEdits,
		},
		{
			name: "removals are sorted and deduplicated", base: draftFixture(), changed: true,
			edits: DraftEdits{Removed: []string{roleUI, roleAPI, roleUI}}, want: `{"version":1,"remove_tasks":["api","ui"]}`,
		},
		{
			name: "text is not escaped for HTML", base: draftFixture(), changed: true,
			edits: DraftEdits{Added: []AddedAgent{{Role: roleAPI, Goal: "a < b && c > d"}}},
			want:  `{"version":1,"add_tasks":[{"id":"added-1","parent_task_id":"lead","team_role":"member","role":"api","goal":"a < b && c > d","write_scope":[],"deliverable":"report"}]}`,
		},
	})
}

func TestBuildBudget(t *testing.T) {
	t.Parallel()
	runBuildCases(t, nil, []buildCase{
		{
			name: "a field left at the default is omitted", base: draftFixture(), changed: true,
			edits: DraftEdits{MaxAgents: ptr(8), MaxDurationSeconds: ptr(0)}, want: `{"version":1,"team_budget":{"max_agents":8}}`,
		},
		{
			name: "both limits are accepted at their top", base: draftFixture(), changed: true,
			edits: DraftEdits{MaxAgents: ptr(64), MaxDurationSeconds: ptr(604800)},
			want:  `{"version":1,"team_budget":{"max_agents":64,"max_duration_seconds":604800}}`,
		},
		{
			name: "the proposal's own budget is unchanged", base: draftFixture(),
			edits: DraftEdits{MaxAgents: ptr(6), MaxDurationSeconds: ptr(3600)}, want: noEdits,
		},
	})
}

func TestBuildRoleEffort(t *testing.T) {
	t.Parallel()
	runBuildCases(t, &DraftFacts{EffortIDs: levels}, []buildCase{
		{
			name: "effort alone for the role that changed", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Effort: ptr(effortLowID)}}},
			want:  `{"version":1,"roles":[{"name":"api","effort":"low"}]}`,
		},
		{
			name: "model and effort together", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr("opus-2"), Effort: ptr("medium")}}},
			want:  `{"version":1,"roles":[{"name":"api","model":"opus-2","effort":"medium"}]}`,
		},
		{
			name: "the effort stays when the new model offers it", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelSonnet)}}},
			want:  `{"version":1,"roles":[{"name":"api","model":"sonnet"}]}`,
		},
		{
			name: "the effort resets and the explicit clear is sent when the new model lacks it", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelMini)}}},
			want:  `{"version":1,"roles":[{"name":"api","model":"mini","clear_effort":true}]}`,
		},
		{
			name: "Auto on a role that had an effort sends clear_effort alone", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Effort: ptr("")}}},
			want:  `{"version":1,"roles":[{"name":"api","clear_effort":true}]}`,
		},
		{
			name: "Auto on a role that had none sends nothing", base: effortFixture(),
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleUI, Effort: ptr("")}}}, want: noEdits,
		},
		{
			name: "a model with no effort levels sends only the model", base: effortFixture(), changed: true,
			edits: DraftEdits{Roles: []RoleChoice{{Name: roleUI, Model: ptr("plain")}}},
			want:  `{"version":1,"roles":[{"name":"ui","model":"plain"}]}`,
		},
	})
}

func TestBuildBase(t *testing.T) {
	t.Parallel()
	runBuildCases(t, nil, []buildCase{
		{name: "the proposal's base is kept until another is picked", base: baseFixture(), edits: DraftEdits{Base: ptr(branchFeat)}, want: noEdits},
		{name: "a chosen base is sent", base: baseFixture(), changed: true, edits: DraftEdits{Base: ptr(branchMain)}, want: `{"version":1,"base":"main"}`},
		{name: "the empty base returns to the lead's branch", base: baseFixture(), changed: true, edits: DraftEdits{Base: ptr("")}, want: `{"version":1,"base":""}`},
	})
}

func TestProposalProblems(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		edits DraftEdits
		want  errcode.Code
	}{
		{"an empty model names the role", DraftEdits{Roles: []RoleChoice{{Name: roleUI, Model: ptr("   ")}}}, errcode.TasksProposalModelRequired},
		{"max agents over 64", DraftEdits{MaxAgents: ptr(65)}, errcode.TasksProposalBudgetInvalid},
		{"a negative budget", DraftEdits{MaxAgents: ptr(-1)}, errcode.TasksProposalBudgetInvalid},
		{"a deadline over a week", DraftEdits{MaxDurationSeconds: ptr(604801)}, errcode.TasksProposalBudgetInvalid},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := buildOK(t, draftFixture(), &tc.edits, nil)
			if !isProblem(got.Problem, tc.want) {
				t.Fatalf("problem = %v, want %s", got.Problem, tc.want)
			}
		})
	}
}

func TestProposalProblemNamesTheRole(t *testing.T) {
	t.Parallel()
	got := buildOK(t, draftFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleUI, Model: ptr("  ")}}}, nil)
	if got.Problem == nil || !containsText(got.Problem.Error(), roleUI) {
		t.Errorf("problem %v does not name the role", got.Problem)
	}
}

func TestProposalHardRefusals(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		base  *DraftBase
		edits DraftEdits
		want  errcode.Code
	}{
		{"removing the lead", draftFixture(), DraftEdits{Removed: []string{idLead}}, errcode.TasksProposalTaskUnknown},
		{"removing a task the plan lacks", draftFixture(), DraftEdits{Removed: []string{idNope}}, errcode.TasksProposalTaskUnknown},
		{"a role the plan lacks", draftFixture(), DraftEdits{Roles: []RoleChoice{{Name: roleGhost, Model: ptr("x")}}}, errcode.TasksProposalTaskUnknown},
		{"an effort word the host does not know", draftFixture(), DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Effort: ptr("turbo")}}}, errcode.TasksProposalValueInvalid},
		{"a model with a flag in front", draftFixture(), DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr("--yolo")}}}, errcode.TasksProposalValueInvalid},
		{"a team work item that is not a key", draftFixture(), DraftEdits{WorkItemsSet: true, WorkItems: []string{"not a key"}}, errcode.TasksProposalValueInvalid},
		{"a repeated team work item", draftFixture(), DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1, itemP1Lower}}, errcode.TasksProposalValueInvalid},
		{"a task work item for a task the plan lacks", draftFixture(), DraftEdits{TaskWorkItems: []TaskWorkItemChoice{{TaskID: idNope, WorkItem: itemP1}}}, errcode.TasksProposalTaskUnknown},
		{"a base the host did not list", baseFixture(), DraftEdits{Base: ptr("feat/other")}, errcode.TasksProposalValueInvalid},
		{"a repository under a root that is a repository", draftFixture(), DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: repoA}}}, errcode.TasksProposalRepoInvalid},
		{"the lead's repository", multiRepoFixture(), DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: idLead, Repo: repoA}}}, errcode.TasksProposalTaskUnknown},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			_, err := BuildProposalEdits(tc.base, &tc.edits, nil)
			requireCode(t, err, tc.want)
		})
	}
}

func containsText(s, sub string) bool {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}
