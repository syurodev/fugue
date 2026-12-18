package teams

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const repoNested = "a/b"

func TestAddedAgentRefusals(t *testing.T) {
	t.Parallel()
	facts := &DraftFacts{CatalogRoles: map[string]struct{}{roleAPI: {}, roleUI: {}}}
	cases := []struct {
		name string
		base *DraftBase
		add  AddedAgent
	}{
		{"without a goal", draftFixture(), AddedAgent{Role: roleAPI, Goal: "  "}},
		{"without a role", draftFixture(), AddedAgent{Goal: "x"}},
		{"under a proposal with no lead", &DraftBase{}, AddedAgent{Role: roleAPI, Goal: "x"}},
		{"with a role the catalog and the plan lack", draftFixture(), AddedAgent{Role: roleGhost, Goal: "x"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			_, err := BuildProposalEdits(tc.base, &DraftEdits{Added: []AddedAgent{tc.add}}, facts)
			requireCode(t, err, errcode.TasksProposalAddedInvalid)
		})
	}
}

func TestAddedAgentIDs(t *testing.T) {
	t.Parallel()
	got := buildOK(t, draftFixture(), &DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: "  Write docs "}, {Role: roleAPI, Goal: "More"}}}, nil)
	for _, want := range []string{
		`"id":"added-1","parent_task_id":"lead","team_role":"member","role":"docs","goal":"Write docs","write_scope":[],"deliverable":"report"`,
		`"id":"added-2"`,
	} {
		if !containsText(got.Document, want) {
			t.Errorf("document %s lacks %s", got.Document, want)
		}
	}
	taken := draftFixture()
	taken.Tasks = append(taken.Tasks, draftTask("added-1"))
	got = buildOK(t, taken, &DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: "x"}}}, nil)
	if !containsText(got.Document, `"id":"added-2"`) || containsText(got.Document, `"id":"added-1"`) {
		t.Errorf("an added id collides with a proposed one: %s", got.Document)
	}
}

func TestWorkItemEdits(t *testing.T) {
	t.Parallel()
	runBuildCases(t, nil, []buildCase{
		{name: "an unchanged list", base: itemsFixture(), edits: DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1, itemUnknown}}, want: noEdits},
		{name: "a dropped item", base: itemsFixture(), changed: true, edits: DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1}}, want: `{"version":1,"work_items":["PROJ-1"]}`},
		{name: "clearing all items sends an explicit empty list", base: itemsFixture(), changed: true, edits: DraftEdits{WorkItemsSet: true}, want: `{"version":1,"work_items":[]}`},
		{
			name: "keys are normalized", base: itemsFixture(), changed: true,
			edits: DraftEdits{WorkItemsSet: true, WorkItems: []string{" proj-1 ", "unk-9", "new-3"}}, want: `{"version":1,"work_items":["PROJ-1","UNK-9","NEW-3"]}`,
		},
		{
			name: "task items are set, cleared and sorted", base: itemsFixture(), changed: true,
			edits: DraftEdits{TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleUI, WorkItem: itemP3Lower}, {TaskID: roleAPI}}},
			want:  `{"version":1,"task_work_items":[{"task_id":"api"},{"task_id":"ui","work_item":"PROJ-3"}]}`,
		},
		{
			name: "a removed task's item is not sent", base: itemsFixture(), changed: true,
			edits: DraftEdits{Removed: []string{roleUI}, TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleUI, WorkItem: itemP3Lower}, {TaskID: roleAPI}}},
			want:  `{"version":1,"remove_tasks":["ui"],"task_work_items":[{"task_id":"api"}]}`,
		},
		{
			name: "an item back at the proposal's is unchanged", base: itemsFixture(),
			edits: DraftEdits{TaskWorkItems: []TaskWorkItemChoice{{TaskID: roleAPI, WorkItem: "proj-2"}, {TaskID: roleUI}}}, want: noEdits,
		},
	})
}

func TestRepositoryEdits(t *testing.T) {
	t.Parallel()
	runBuildCases(t, nil, []buildCase{
		{
			name: "a listed repository is sent", base: multiRepoFixture(), changed: true,
			edits: DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: roleAPI, Repo: repoB}}}, want: `{"version":1,"task_repos":[{"task_id":"api","repo":"svc-b"}]}`,
		},
		{
			name: "the proposal's own repository clears the edit", base: multiRepoFixture(),
			edits: DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: roleAPI, Repo: repoA}}}, want: noEdits,
		},
		{
			name: "a removed task's repository is not sent", base: multiRepoFixture(), changed: true,
			edits: DraftEdits{Removed: []string{roleUI}, TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: repoB}}}, want: `{"version":1,"remove_tasks":["ui"]}`,
		},
		{
			name: "an added agent carries its repository", base: multiRepoFixture(), changed: true,
			edits: DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: "Write docs", Repo: repoB}}},
			want:  `{"version":1,"add_tasks":[{"id":"added-1","parent_task_id":"lead","team_role":"member","role":"docs","goal":"Write docs","write_scope":[],"deliverable":"report","repo":"svc-b"}]}`,
		},
	})
}

func TestHostileRepositories(t *testing.T) {
	t.Parallel()
	for _, hostile := range []string{"..", "../svc-a", repoNested, "/etc", "svc-c"} {
		t.Run(hostile, func(t *testing.T) {
			t.Parallel()
			_, err := BuildProposalEdits(multiRepoFixture(), &DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: hostile}}}, nil)
			requireCode(t, err, errcode.TasksProposalRepoInvalid)
		})
	}
	for _, hostile := range []string{"", "..", repoNested, "svc-c"} {
		t.Run("added "+hostile, func(t *testing.T) {
			t.Parallel()
			_, err := BuildProposalEdits(multiRepoFixture(), &DraftEdits{Added: []AddedAgent{{Role: roleDocs, Goal: "x", Repo: hostile}}}, nil)
			requireCode(t, err, errcode.TasksProposalRepoInvalid)
		})
	}
}
