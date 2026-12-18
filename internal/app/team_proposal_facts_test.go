package app

import (
	"context"
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendor"
)

// fakeProposalFacts answers a proposal draft's vendor reads with fixed inputs.
type fakeProposalFacts struct{ inputs []vendor.MenuVendorInput }

func (f fakeProposalFacts) menuInputsFor(context.Context, string, []string) []vendor.MenuVendorInput {
	return f.inputs
}

const (
	factsTestTeam   = "team-f"
	factsTestAPI    = "api"
	factsTestOpus   = "opus"
	factsTestSonnet = "sonnet"
	factsTestHigh   = "high"
)

func factsTestView() *TeamView {
	node := func(local, role, vendorName, model, effort string) TaskNodeView {
		return TaskNodeView{
			TaskID: factsTestTeam + "." + local, ParentTaskID: factsTestTeam + ".lead", HierarchyRole: string(teams.RoleMember),
			CatalogRole: role, Vendor: vendorName, Model: model, Effort: effort,
		}
	}
	lead := TaskNodeView{TaskID: factsTestTeam + ".lead", HierarchyRole: string(teams.RoleLead)}
	return &TeamView{
		Summary: TeamSummaryView{TeamID: factsTestTeam},
		Tasks:   []TaskNodeView{lead, node(factsTestAPI, factsTestAPI, vendor.MenuVendors()[0], factsTestSonnet, factsTestHigh)},
	}
}

func claudeInput(mods ...func(*vendor.MenuVendorInput)) vendor.MenuVendorInput {
	in := vendor.MenuVendorInput{
		Vendor: vendor.MenuVendors()[0], ProbeKnown: true, Outcome: CheckOK, HasEffort: true,
		Listing: &vendor.Listing{Models: []vendor.Model{
			{ID: factsTestOpus, Efforts: []string{pdEffortLow}, EffortsKnown: true},
			{ID: factsTestSonnet},
		}},
	}
	for _, m := range mods {
		m(&in)
	}
	return in
}

func draftWith(t *testing.T, in *vendor.MenuVendorInput, edits *ProposalEdits) *ProposalDraftView {
	t.Helper()
	s := &TasksService{}
	s.SetProposalFacts(fakeProposalFacts{inputs: []vendor.MenuVendorInput{*in}})
	view := factsTestView()
	facts := s.draftFacts(t.Context(), testAppPrincipal, view)
	got, err := teams.ViewDraft(draftBaseOf(view), edits, facts)
	if err != nil {
		t.Fatalf("ViewDraft: %v", err)
	}
	return got
}

func warningKinds(v *ProposalDraftView) []string {
	kinds := make([]string, 0, len(v.Warnings))
	for _, w := range v.Warnings {
		kinds = append(kinds, w.Kind)
	}
	return kinds
}

func TestProposalFactsFromAReadyVendor(t *testing.T) {
	t.Parallel()
	pick := func(model string, effort *string) *ProposalEdits {
		return &ProposalEdits{Roles: []ProposalRoleEdit{{Name: factsTestAPI, Model: ptrOf(model), Effort: effort}}}
	}
	cases := []struct {
		name         string
		edits        *ProposalEdits
		warnings     []string
		effort, note bool
	}{
		{"nothing edited: the listed model offers the effort", &ProposalEdits{}, nil, false, false},
		{"an unlisted model is flagged", pick("retired", nil), []string{teams.DraftWarnModelUnavailable}, false, false},
		{"a model without the effort resets it", pick(factsTestOpus, nil), nil, true, true},
		{"an effort the model lacks is flagged when named", pick(factsTestOpus, ptrOf(factsTestHigh)), []string{teams.DraftWarnEffortUnsupport}, false, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			v := draftWith(t, ptrOf(claudeInput()), tc.edits)
			if got := warningKinds(v); !slices.Equal(got, tc.warnings) {
				t.Errorf("warnings = %v, want %v", got, tc.warnings)
			}
			role := v.Roles[0]
			if (role.Effort == "") != tc.effort || (role.EffortNote != "") != tc.note {
				t.Errorf("effort = %q note = %q, reset = %v", role.Effort, role.EffortNote, tc.effort)
			}
			if !slices.Contains(role.ModelChoices, factsTestOpus) || !slices.Contains(role.ModelChoices, factsTestSonnet) || !role.EffortKnown {
				t.Errorf("choices = %v known = %v: the listing's models and its effort levels", role.ModelChoices, role.EffortKnown)
			}
		})
	}
}

// TestProposalFactsStaySilentWhenUnknown feeds the answers the real reads give
// when a probe fails, a listing is empty or a read times out: none may produce
// a warning or a reset.
func TestProposalFactsStaySilentWhenUnknown(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		mod  func(*vendor.MenuVendorInput)
	}{
		{"a probe failure", func(in *vendor.MenuVendorInput) { in.Outcome, in.Listing = CheckFailed, nil }},
		{"an empty listing", func(in *vendor.MenuVendorInput) { in.Listing = &vendor.Listing{} }},
		{"a listing that timed out", func(in *vendor.MenuVendorInput) { in.Listing = &vendor.Listing{Refreshing: true} }},
		{"a listing the vendor could not give", func(in *vendor.MenuVendorInput) { in.Listing = &vendor.Listing{UnavailableReason: "unlisted"} }},
	}
	edits := &ProposalEdits{Roles: []ProposalRoleEdit{{Name: factsTestAPI, Model: ptrOf("whatever")}}}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			v := draftWith(t, ptrOf(claudeInput(tc.mod)), edits)
			role := v.Roles[0]
			if len(v.Warnings) != 0 || role.Effort != factsTestHigh || role.EffortNote != "" {
				t.Errorf("warnings = %v effort = %q note = %q: an unknown answer never warns or resets", v.Warnings, role.Effort, role.EffortNote)
			}
			if role.EffortKnown != (tc.name != "a probe failure") {
				t.Errorf("effort known = %v", role.EffortKnown)
			}
		})
	}
}

func TestProposalFactsWithNoSourceSayNothing(t *testing.T) {
	t.Parallel()
	view := factsTestView()
	facts := (&TasksService{}).draftFacts(t.Context(), testAppPrincipal, view)
	got, err := teams.ViewDraft(draftBaseOf(view), &ProposalEdits{Roles: []ProposalRoleEdit{{Name: factsTestAPI, Model: ptrOf("x")}}}, facts)
	if err != nil || len(got.Warnings) != 0 || got.Roles[0].Effort != factsTestHigh {
		t.Errorf("draft = %+v, %v", got, err)
	}
}
