package teams

import (
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// The names the draft tests share.
const (
	roleAPI      = "api"
	roleUI       = "ui"
	roleDocs     = "docs"
	roleGhost    = "ghost"
	idLead       = "lead"
	idNope       = "nope"
	repoA        = "svc-a"
	repoB        = "svc-b"
	itemP1       = "PROJ-1"
	itemP1Lower  = "proj-1"
	itemP3Lower  = "proj-3"
	itemUnknown  = "UNK-9"
	modelOpus    = "opus"
	modelSonnet  = "sonnet"
	modelGPT5    = "gpt-5"
	modelMini    = "mini"
	branchMain   = "main"
	branchFeat   = "feat/kong-v1"
	noEdits      = `{"version":1}`
	effortLowID  = string(EffortLow)
	effortHighID = string(EffortHigh)
	vendorClaude = string(VendorClaude)
	vendorCodex  = string(VendorCodex)
)

func ptr[T any](v T) *T { return &v }

// draftTask builds a member task of the proposal fixture, like the card's own.
func draftTask(local string, mods ...func(*DraftTask)) DraftTask {
	t := DraftTask{
		ID: local, FullID: "team-1." + local, ParentID: idLead, HierarchyRole: string(RoleMember), CatalogRole: local,
		Vendor: vendorClaude, Model: modelOpus, Goal: "goal " + local, WriteScope: []string{},
	}
	if local == idLead {
		t.ParentID, t.HierarchyRole, t.CatalogRole = "", string(RoleLead), ""
	}
	for _, m := range mods {
		m(&t)
	}
	return t
}

func asCodex(t *DraftTask) { t.Vendor, t.Model = vendorCodex, modelGPT5 }

// draftFixture is the proposal the TypeScript tests used: a lead and three
// agents, two of them sharing the api role.
func draftFixture() *DraftBase {
	return &DraftBase{
		Budget: &TeamBudget{MaxAgents: 6, MaxDurationSeconds: 3600},
		Tasks: []DraftTask{
			draftTask(idLead),
			draftTask(roleAPI, func(t *DraftTask) { t.WriteScope = []string{"server/api/**"} }),
			draftTask(roleUI, asCodex, func(t *DraftTask) { t.WriteScope = []string{"web"} }),
			draftTask("tests", func(t *DraftTask) { t.CatalogRole = roleAPI }),
		},
	}
}

func multiRepoFixture() *DraftBase {
	b := draftFixture()
	b.RepoRequired, b.Repos = true, []string{repoA, repoB}
	b.Tasks = []DraftTask{
		draftTask(idLead),
		draftTask(roleAPI, func(t *DraftTask) { t.Repo = repoA }),
		draftTask(roleUI, asCodex),
		draftTask("tests", func(t *DraftTask) { t.CatalogRole, t.Repo = roleAPI, repoA }),
	}
	return b
}

func baseFixture() *DraftBase {
	b := draftFixture()
	b.Base, b.BaseBranches = branchFeat, []string{branchMain, branchFeat}
	return b
}

func effortFixture() *DraftBase {
	b := draftFixture()
	b.Tasks = []DraftTask{
		draftTask(idLead),
		draftTask(roleAPI, func(t *DraftTask) { t.Effort = effortHighID }),
		draftTask(roleUI, asCodex),
	}
	return b
}

func itemsFixture() *DraftBase {
	b := draftFixture()
	b.WorkItems = []string{itemP1, itemUnknown}
	b.Tasks[1].WorkItem = "PROJ-2"
	return b
}

func overlapFixture() *DraftBase {
	b := draftFixture()
	b.Tasks = append(b.Tasks, draftTask("db", func(t *DraftTask) { t.WriteScope = []string{"server/api/db"} }))
	return b
}

// levels is the fixture's effort answer: a model named "mini" offers one level,
// "plain" none, every other model three.
func levels(_, model string) ([]string, bool) {
	switch model {
	case modelMini:
		return []string{effortLowID}, true
	case "plain":
		return []string{}, true
	}
	return []string{effortLowID, "medium", effortHighID}, true
}

func requireCode(t *testing.T, err error, want errcode.Code) {
	t.Helper()
	if err == nil {
		t.Fatalf("no error, want %s", want)
	}
	if got := errcode.CodeOf(err); got != want {
		t.Fatalf("code = %s (%v), want %s", got, err, want)
	}
}

func buildOK(t *testing.T, base *DraftBase, edits *DraftEdits, facts *DraftFacts) *ProposalEdits {
	t.Helper()
	got, err := BuildProposalEdits(base, edits, facts)
	if err != nil {
		t.Fatalf("BuildProposalEdits: %v", err)
	}
	return got
}

func viewOK(t *testing.T, base *DraftBase, edits *DraftEdits, facts *DraftFacts) *DraftView {
	t.Helper()
	v, err := ViewDraft(base, edits, facts)
	if err != nil {
		t.Fatalf("ViewDraft: %v", err)
	}
	return v
}

func isProblem(err error, code errcode.Code) bool {
	var coded *errcode.Error
	return errors.As(err, &coded) && coded.Code() == code
}

// buildCase is one edit and the document it must build.
type buildCase struct {
	name    string
	base    *DraftBase
	edits   DraftEdits
	want    string
	changed bool
}

func runBuildCases(t *testing.T, facts *DraftFacts, cases []buildCase) {
	t.Helper()
	for i := range cases {
		tc := &cases[i]
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := buildOK(t, tc.base, &tc.edits, facts)
			if got.Document != tc.want || got.Changed != tc.changed || got.Problem != nil {
				t.Errorf("document = %s changed = %v problem = %v\nwant %s changed = %v and no problem", got.Document, got.Changed, got.Problem, tc.want, tc.changed)
			}
		})
	}
}
