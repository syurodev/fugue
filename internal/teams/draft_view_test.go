package teams

import (
	"slices"
	"strings"
	"testing"
)

func warnedTasks(v *DraftView, kind string) []string {
	var out []string
	for _, w := range v.Warnings {
		if w.Kind == kind {
			out = append(out, w.TaskID)
		}
	}
	return out
}

func equalStrings(t *testing.T, what string, got, want []string) {
	t.Helper()
	if !slices.Equal(got, want) {
		t.Errorf("%s = %v, want %v", what, got, want)
	}
}

func listedModels() map[string][]string { return map[string][]string{vendorClaude: {modelSonnet}} }

func TestDraftWarningsOfRolesModelsAndScopes(t *testing.T) {
	t.Parallel()
	facts := &DraftFacts{CatalogRoles: map[string]struct{}{roleAPI: {}}, ModelsByVendor: listedModels()}
	v := viewOK(t, overlapFixture(), &DraftEdits{}, facts)
	equalStrings(t, "new_role", warnedTasks(v, DraftWarnNewRole), []string{"team-1.ui", "team-1.db"})
	got := warnedTasks(v, DraftWarnModelUnavailable)
	if !slices.Contains(got, "team-1.api") || slices.Contains(got, "team-1.ui") { // codex has no known list
		t.Errorf("model_unavailable = %v", got)
	}
	overlap := warnedTasks(v, DraftWarnOverlap)
	slices.Sort(overlap)
	equalStrings(t, "overlap", overlap, []string{"team-1.api", "team-1.db"})
}

func TestDraftWarningsStaySilentWhenUnknownOrRemoved(t *testing.T) {
	t.Parallel()
	unknownCatalog := viewOK(t, draftFixture(), &DraftEdits{}, &DraftFacts{ModelsByVendor: listedModels()})
	equalStrings(t, "new_role while the catalog is unknown", warnedTasks(unknownCatalog, DraftWarnNewRole), nil)
	removed := viewOK(t, overlapFixture(), &DraftEdits{Removed: []string{"db"}}, nil)
	equalStrings(t, "overlap with a removed node", warnedTasks(removed, DraftWarnOverlap), nil)
}

func TestDraftWarningsJudgeTheEditedModel(t *testing.T) {
	t.Parallel()
	facts := &DraftFacts{ModelsByVendor: map[string][]string{vendorClaude: {modelOpus}}}
	fixed := viewOK(t, draftFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelOpus)}}}, facts)
	equalStrings(t, "the listed model", warnedTasks(fixed, DraftWarnModelUnavailable), nil)
	retired := viewOK(t, draftFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr("retired")}}}, facts)
	if len(warnedTasks(retired, DraftWarnModelUnavailable)) == 0 {
		t.Error("a retired model raised no warning")
	}
}

func TestDraftWarningsOfEffortPerModel(t *testing.T) {
	t.Parallel()
	perModel := func(_, model string) ([]string, bool) {
		if model == modelOpus {
			return []string{effortHighID}, true
		}
		return []string{effortLowID}, true
	}
	base := effortFixture()
	equalStrings(t, "proposed", warnedTasks(viewOK(t, base, &DraftEdits{}, &DraftFacts{EffortIDs: perModel}), DraftWarnEffortUnsupport), nil)
	switched := viewOK(t, base, &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelSonnet), Effort: ptr(effortHighID)}}}, &DraftFacts{EffortIDs: perModel})
	equalStrings(t, "switched", warnedTasks(switched, DraftWarnEffortUnsupport), []string{"team-1.api"})
	unknown := &DraftFacts{EffortIDs: func(_, _ string) ([]string, bool) { return nil, false }}
	equalStrings(t, "unknown", warnedTasks(viewOK(t, base, &DraftEdits{}, unknown), DraftWarnEffortUnsupport), nil)
}

func TestScopesOverlap(t *testing.T) {
	t.Parallel()
	const dir = "src/a"
	cases := []struct {
		a, b string
		want bool
	}{
		{dir, dir, true},
		{"src", "src/a/b.ts", true},
		{"src/**", dir, true},
		{dir, "src/ab", false},
		{"web", "server", false},
		{"**", "anything", true},
		{"", "x", false},
	}
	for _, tc := range cases {
		if got := draftScopesOverlap(tc.a, tc.b); got != tc.want {
			t.Errorf("draftScopesOverlap(%q, %q) = %v, want %v", tc.a, tc.b, got, tc.want)
		}
	}
}

func rowsByID(v *DraftView) map[string]DraftRow {
	out := map[string]DraftRow{}
	for i := range v.Rows {
		out[v.Rows[i].ID] = v.Rows[i]
	}
	return out
}

func TestDraftViewMarksEditedRows(t *testing.T) {
	t.Parallel()
	v := viewOK(t, draftFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelSonnet)}}, Removed: []string{roleUI}}, nil)
	rows := rowsByID(v)
	if !rows[roleAPI].Edited || !rows["tests"].Edited || !rows[roleUI].Edited || !rows[roleUI].Removed {
		t.Errorf("rows %+v: the role's nodes and the removed node are edited", v.Rows)
	}
	if rows[idLead].Edited {
		t.Error("the lead is not edited")
	}
	if rows["tests"].Model != modelSonnet || v.AgentCount != 2 {
		t.Errorf("tests model = %q, agents = %d", rows["tests"].Model, v.AgentCount)
	}
	for _, r := range viewOK(t, draftFixture(), &DraftEdits{}, nil).Rows {
		if r.Edited {
			t.Errorf("row %s is edited with no edits", r.ID)
		}
	}
}

func TestDraftViewPicksThePrimaryNodeOfARole(t *testing.T) {
	t.Parallel()
	rows := rowsByID(viewOK(t, draftFixture(), &DraftEdits{}, nil))
	if !rows[roleAPI].Primary || rows["tests"].Primary || !rows[roleUI].Primary || rows[idLead].Primary {
		t.Errorf("primary: api=%v tests=%v ui=%v lead=%v; the first node of a role edits it", rows[roleAPI].Primary, rows["tests"].Primary, rows[roleUI].Primary, rows[idLead].Primary)
	}
	moved := rowsByID(viewOK(t, draftFixture(), &DraftEdits{Removed: []string{roleAPI}}, nil))
	if moved[roleAPI].Primary || !moved["tests"].Primary {
		t.Error("with the first node removed the next node of the role edits it")
	}
}

func TestDraftViewChoicesAndNotes(t *testing.T) {
	t.Parallel()
	facts := &DraftFacts{
		CatalogRoles: map[string]struct{}{roleAPI: {}, roleDocs: {}}, CatalogModels: map[string][]string{vendorClaude: {"haiku"}},
		ModelsByVendor: map[string][]string{vendorClaude: {modelOpus, modelSonnet}}, EffortIDs: levels,
	}
	v := viewOK(t, effortFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelMini)}}}, facts)
	api := v.Roles[0]
	equalStrings(t, "model choices", api.ModelChoices, []string{modelOpus, modelSonnet, "haiku", modelMini})
	equalStrings(t, "effort choices", api.EffortChoices, []string{effortLowID})
	if !api.EffortKnown || api.Effort != "" || !strings.Contains(api.EffortNote, "high is not available for mini") {
		t.Errorf("api = %+v", api)
	}
	equalStrings(t, "addable roles", v.AddableRoles, []string{roleAPI, roleDocs, roleUI})
	named := viewOK(t, effortFixture(), &DraftEdits{Roles: []RoleChoice{{Name: roleAPI, Model: ptr(modelMini), Effort: ptr(effortHighID)}}}, facts)
	if named.Roles[0].EffortNote != "" || named.Roles[0].Effort != effortHighID {
		t.Errorf("an effort the owner named is kept: %+v", named.Roles[0])
	}
}

func TestDraftViewBlocksApprovalWithoutRepositories(t *testing.T) {
	t.Parallel()
	multi := multiRepoFixture()
	v := viewOK(t, multi, &DraftEdits{}, nil)
	equalStrings(t, "missing", v.MissingRepos, []string{roleUI})
	if v.RepoBlock != "Choose a repository for 1 agent before approving: the workspace folder is not a repository." {
		t.Errorf("block = %q", v.RepoBlock)
	}
	picked := viewOK(t, multi, &DraftEdits{TaskRepos: []TaskRepoChoice{{TaskID: roleUI, Repo: repoB}}}, nil)
	if picked.RepoBlock != "" || len(picked.MissingRepos) != 0 {
		t.Errorf("a picked repository still blocks: %q", picked.RepoBlock)
	}
	equalStrings(t, "a removed task", viewOK(t, multi, &DraftEdits{Removed: []string{roleUI}}, nil).MissingRepos, nil)
	none := multiRepoFixture()
	none.Repos = nil
	if got := viewOK(t, none, &DraftEdits{}, nil).RepoBlock; !strings.Contains(got, "found no repositories") {
		t.Errorf("block = %q", got)
	}
}

func TestDraftViewCountsTheAgentsMissingARepository(t *testing.T) {
	t.Parallel()
	unpicked := multiRepoFixture()
	unpicked.Tasks = []DraftTask{draftTask(idLead), draftTask(roleAPI), draftTask(roleUI)}
	v := viewOK(t, unpicked, &DraftEdits{}, nil)
	if !strings.Contains(v.RepoBlock, "2 agents") {
		t.Errorf("block = %q", v.RepoBlock)
	}
	if lead := rowsByID(v)[idLead]; lead.Repo != "" || slices.Contains(v.MissingRepos, idLead) {
		t.Error("the lead needs no repository")
	}
}

func TestDraftViewNeedsNoRepositoryUnderARepository(t *testing.T) {
	t.Parallel()
	edits := &DraftEdits{Added: []AddedAgent{{Role: roleAPI, Goal: "x", Repo: repoA}}}
	v := viewOK(t, draftFixture(), edits, nil)
	if v.RepoBlock != "" || strings.Contains(buildOK(t, draftFixture(), edits, nil).Document, `"repo"`) {
		t.Error("a root that is a repository needs and sends no repository")
	}
}

func TestDraftViewTeamItems(t *testing.T) {
	t.Parallel()
	base := itemsFixture()
	v := viewOK(t, base, &DraftEdits{WorkItemsSet: true, WorkItems: []string{itemP1, "new-3"}}, nil)
	want := []TeamItem{{Key: itemP1}, {Key: itemUnknown, Removed: true}, {Key: "NEW-3"}}
	if !slices.Equal(v.TeamItems, want) {
		t.Errorf("items = %v, want %v", v.TeamItems, want)
	}
	if plain := viewOK(t, base, &DraftEdits{}, nil); plain.Changed || len(plain.TeamItems) != 2 || plain.TeamItems[1].Removed {
		t.Errorf("unedited items = %+v", plain.TeamItems)
	}
}

func TestDraftViewBudgetAndBase(t *testing.T) {
	t.Parallel()
	v := viewOK(t, baseFixture(), &DraftEdits{MaxAgents: ptr(8), Base: ptr(branchMain)}, nil)
	if v.MaxAgents != 8 || v.MaxDurationSeconds != 3600 || v.Base != branchMain || !v.BaseEdited || !v.Changed {
		t.Errorf("view = %+v", v)
	}
	bad := viewOK(t, baseFixture(), &DraftEdits{MaxAgents: ptr(99)}, nil)
	if !isProblem(bad.Problem, "tasks.proposal_budget_invalid") || bad.MaxAgents != 6 || bad.Changed {
		t.Errorf("an invalid budget is a problem and keeps the proposal's: %+v", bad)
	}
}
