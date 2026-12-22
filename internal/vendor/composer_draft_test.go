package vendor

import (
	"fmt"
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// Ported from desktop/src/renderer/modules/session/composer/draftModel.test.ts.

func draftSession(over func(*DraftSession)) DraftSession {
	s := DraftSession{Vendor: vendorCodex, WorkspaceID: wsOne, RootName: rootMain, Model: modelGPT5, Effort: effortHighT, UpdatedAt: "2026-12-01T10:00:00Z"}
	if over != nil {
		over(&s)
	}
	return s
}

func TestDefaultDraftChoice(t *testing.T) {
	t.Parallel()
	roots := []string{rootMain, rootDocs}
	cases := []struct {
		name     string
		sessions []DraftSession
		want     DraftChoice
	}{
		{
			name: "latest session of the workspace wins",
			sessions: []DraftSession{
				draftSession(func(s *DraftSession) {
					s.Vendor, s.Model, s.UpdatedAt = vendorClaude, modelSonnet, "2026-11-01T00:00:00Z"
				}),
				draftSession(func(s *DraftSession) { s.RootName = rootDocs }),
				draftSession(func(s *DraftSession) { s.WorkspaceID, s.Vendor, s.UpdatedAt = "ws2", vendorAgy, "2027-01-01T00:00:00Z" }),
			},
			want: DraftChoice{Vendor: vendorCodex, Model: modelGPT5, Effort: effortHighT, WorkspaceID: wsOne, RootName: rootDocs},
		},
		{name: "no session reads Claude and the vendor defaults", want: DraftChoice{Vendor: vendorClaude, WorkspaceID: wsOne, RootName: rootMain}},
		{
			name:     "a missing root falls back to the first usable one",
			sessions: []DraftSession{draftSession(func(s *DraftSession) { s.RootName = "gone" })},
			want:     DraftChoice{Vendor: vendorCodex, Model: modelGPT5, Effort: effortHighT, WorkspaceID: wsOne, RootName: rootMain},
		},
		{
			name:     "a vendor the host does not know is skipped",
			sessions: []DraftSession{draftSession(func(s *DraftSession) { s.Vendor = "nobody" })},
			want:     DraftChoice{Vendor: vendorClaude, WorkspaceID: wsOne, RootName: rootMain},
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if diff := cmp.Diff(tc.want, DefaultDraftChoice(wsOne, roots, tc.sessions)); diff != "" {
				t.Fatalf("choice mismatch (-want +got):\n%s", diff)
			}
		})
	}
	if got := DefaultDraftChoice(wsOne, nil, nil).RootName; got != "" {
		t.Fatalf("root with no usable root = %q, want empty", got)
	}
}

func TestModelChipLabel(t *testing.T) {
	t.Parallel()
	cases := []struct {
		vendor, model, effort string
		hasEffort             bool
		wantModel, wantEffort string
	}{
		{vendorClaude, modelSonnet, effortHighT, true, modelSonnet, effortHighT},
		{vendorClaude, "", "", true, "Claude default", ""},
		{vendorCodex, modelGPT5, effortHighT, false, modelGPT5, ""},
		{vendorAgy, "", "", false, "Antigravity default", ""},
	}
	for _, tc := range cases {
		model, effort := ModelChipLabel(tc.vendor, tc.model, tc.effort, tc.hasEffort)
		if model != tc.wantModel || effort != tc.wantEffort {
			t.Errorf("ModelChipLabel(%q, %q, %q, %v) = (%q, %q), want (%q, %q)", tc.vendor, tc.model, tc.effort, tc.hasEffort, model, effort, tc.wantModel, tc.wantEffort)
		}
	}
}

func listing(ids []string, over func(*Listing)) *Listing {
	l := &Listing{}
	for i, id := range ids {
		l.Models = append(l.Models, Model{ID: id, Label: upper(id), IsDefault: i == 0})
	}
	if over != nil {
		over(l)
	}
	return l
}

func upper(s string) string {
	out := []rune(s)
	for i, r := range out {
		if r >= 'a' && r <= 'z' {
			out[i] = r - 32
		}
	}
	return string(out)
}

func menuChoice() *DraftChoice {
	return &DraftChoice{Vendor: vendorClaude, Model: modelSonnet, WorkspaceID: wsOne, RootName: rootMain}
}

func menuInputs(over map[string]MenuVendorInput) []MenuVendorInput {
	base := map[string]MenuVendorInput{
		vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Login: loggedIn, Listing: listing([]string{modelSonnet, modelOpus}, nil)},
		vendorCodex:  {Vendor: vendorCodex, ProbeKnown: true, Outcome: "ok", Login: loggedIn, Listing: listing([]string{modelGPT5, "o4"}, nil)},
		vendorAgy:    {Vendor: vendorAgy, ProbeKnown: true, Outcome: "ok", Login: loggedIn, Listing: listing([]string{modelGemini}, nil)},
	}
	out := make([]MenuVendorInput, 0, len(MenuVendors()))
	for _, v := range MenuVendors() {
		if o, ok := over[v]; ok {
			out = append(out, o)
			continue
		}
		out = append(out, base[v])
	}
	return out
}

type rowKey struct {
	Default bool
	ID      string
	Checked bool
}

func rowKeys(rows []MenuRow) []rowKey {
	out := make([]rowKey, 0, len(rows))
	for _, r := range rows {
		out = append(out, rowKey{r.Default, r.ID, r.Checked})
	}
	return out
}

func rowIDs(rows []MenuRow) []string {
	out := make([]string, 0, len(rows))
	for _, r := range rows {
		out = append(out, r.ID)
	}
	return out
}

func aliasListing() *Listing {
	return &Listing{Models: []Model{
		{ID: modelDefault, Label: "Default (recommended)", IsDefault: true},
		{ID: modelOpus, Label: "Opus"},
	}}
}

// each vendor starts with Default, checks the current model and notes the default model's name.
func TestMenuStartsWithDefaultAndChecksTheCurrentModel(t *testing.T) {
	t.Parallel()
	claude := BuildModelMenu(menuInputs(nil), menuChoice(), "")[0]
	want := []rowKey{{true, "", false}, {false, modelSonnet, true}, {false, modelOpus, false}}
	if diff := cmp.Diff(want, rowKeys(claude.Rows)); diff != "" {
		t.Fatalf("rows (-want +got):\n%s", diff)
	}
	if claude.Rows[0].Sub != "SONNET" {
		t.Fatalf("Default sub = %q, want SONNET", claude.Rows[0].Sub)
	}
}

// a vendor's own default alias is one Default row with no note.
func TestMenuFoldsADefaultAliasIntoOneDefaultRow(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Listing: aliasListing()}})
	claude := BuildModelMenu(in, menuChoice(), "")[0]
	if diff := cmp.Diff([]rowKey{{true, "", false}, {false, modelOpus, false}}, rowKeys(claude.Rows)); diff != "" {
		t.Fatalf("rows (-want +got):\n%s", diff)
	}
	if claude.Rows[0].Sub != "" || claude.Rows[1].Label != "Opus" {
		t.Fatalf("rows = %+v", claude.Rows)
	}
}

// a vendor without a default entry keeps one Default row.
func TestMenuKeepsOneDefaultRowWithoutADefaultEntry(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{vendorAgy: {Vendor: vendorAgy, ProbeKnown: true, Outcome: "ok", Listing: &Listing{Models: []Model{{ID: modelGemini, Label: "Gemini"}}}}})
	agy := BuildModelMenu(in, menuChoice(), "")[2]
	if diff := cmp.Diff([]string{"", modelGemini}, rowIDs(agy.Rows)); diff != "" || agy.Rows[0].Sub != "" {
		t.Fatalf("rows = %+v (diff %s)", agy.Rows, diff)
	}
}

// searching finds the alias as a row that selects its own id.
func TestMenuSearchFindsTheAliasAsItsOwnRow(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Listing: aliasListing()}})
	for _, q := range []string{modelDefault, "recommended"} {
		claude := BuildModelMenu(in, menuChoice(), q)[0]
		if len(claude.Rows) != 1 || claude.Rows[0].Default || claude.Rows[0].ID != modelDefault {
			t.Errorf("query %q rows = %+v, want the alias model row", q, claude.Rows)
		}
	}
	if got := rowIDs(BuildModelMenu(in, menuChoice(), modelOpus)[0].Rows); !cmp.Equal(got, []string{modelOpus}) {
		t.Errorf("opus rows = %v", got)
	}
}

// search crosses vendors, ignores case, matches id and label, and hides Default.
func TestMenuSearchCrossesVendorsAndIgnoresCase(t *testing.T) {
	t.Parallel()
	var got [][]string
	for _, g := range BuildModelMenu(menuInputs(nil), menuChoice(), "GPT") {
		got = append(got, rowIDs(g.Rows))
	}
	if diff := cmp.Diff([][]string{{}, {modelGPT5}, {}}, got); diff != "" {
		t.Fatalf("rows per vendor (-want +got):\n%s", diff)
	}
	if got := rowIDs(BuildModelMenu(menuInputs(nil), menuChoice(), modelOpus)[0].Rows); !cmp.Equal(got, []string{modelOpus}) {
		t.Fatalf("opus rows = %v", got)
	}
}

// the first eight rows show and the rest go under More models.
func TestMenuFoldsRowsPastEightUnderMore(t *testing.T) {
	t.Parallel()
	ids := make([]string, 0, 12)
	for i := range 12 {
		ids = append(ids, fmt.Sprintf("m%d", i))
	}
	in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Listing: listing(ids, nil)}})
	g := BuildModelMenu(in, menuChoice(), "")[0]
	if len(g.Rows) != MenuGroupRows || len(g.More) != 5 {
		t.Fatalf("rows = %d, more = %d, want 8 and 5", len(g.Rows), len(g.More))
	}
}

// a vendor that cannot be used is dimmed with its reason and no rows.
func TestMenuDimsAVendorThatCannotBeUsed(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{
		vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "not_installed"},
		vendorCodex:  {Vendor: vendorCodex, ProbeKnown: true, Outcome: "ok", Login: "logged_out", Listing: listing(nil, nil)},
	})
	groups := BuildModelMenu(in, menuChoice(), "")
	if groups[0].Reason != "Not installed" || len(groups[0].Rows) != 0 {
		t.Errorf("claude = %+v", groups[0])
	}
	if groups[1].Reason != "Signed out" || len(groups[1].Rows) != 0 {
		t.Errorf("codex = %+v", groups[1])
	}
	if groups[2].Reason != "" || len(groups[2].Rows) == 0 {
		t.Errorf("agy stays selectable: %+v", groups[2])
	}
}

// a not-installed listing reads like a not-installed probe.
func TestMenuReadsANotInstalledListingLikeAProbe(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, Listing: &Listing{UnavailableReason: "not_installed"}}})
	g := BuildModelMenu(in, menuChoice(), "")[0]
	if g.Reason != "Not installed" || len(g.Rows) != 0 {
		t.Fatalf("group = %+v", g)
	}
}

// Default stays selectable when listing is unsupported, timed out or failed.
func TestMenuKeepsDefaultWhenListingFails(t *testing.T) {
	t.Parallel()
	for reason, text := range map[string]string{
		"listing_unsupported": "Model list not supported",
		"timeout":             "Timed out",
		"failed":              "Could not list models",
	} {
		in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Listing: &Listing{UnavailableReason: reason}}})
		g := BuildModelMenu(in, menuChoice(), "")[0]
		if g.Reason != text || len(g.Rows) != 1 || !g.Rows[0].Default {
			t.Errorf("%s: group = %+v", reason, g)
		}
	}
}

// an empty list leaves only Default and a refreshing list shows loading.
func TestMenuShowsLoadingForARefreshingList(t *testing.T) {
	t.Parallel()
	in := menuInputs(map[string]MenuVendorInput{vendorClaude: {Vendor: vendorClaude, ProbeKnown: true, Outcome: "ok", Listing: listing(nil, func(l *Listing) { l.Refreshing = true })}})
	g := BuildModelMenu(in, menuChoice(), "")[0]
	if len(g.Rows) != 1 || !g.Rows[0].Default || !g.Loading {
		t.Fatalf("group = %+v", g)
	}
}

func TestRecentModels(t *testing.T) {
	t.Parallel()
	sessions := make([]DraftSession, 0, 8)
	for i, model := range []string{"a", "b", "a", "c", "d", "e", "f"} {
		sessions = append(sessions, draftSession(func(s *DraftSession) { s.Model, s.UpdatedAt = model, fmt.Sprintf("2026-12-0%dT00:00:00Z", 7-i) }))
	}
	sessions = append(sessions, draftSession(func(s *DraftSession) { s.Vendor, s.Model = vendorClaude, "x" }))
	if diff := cmp.Diff([]string{"a", "b", "c", "d", "e"}, RecentModels(sessions, vendorCodex, wsOne)); diff != "" {
		t.Fatalf("recent models (-want +got):\n%s", diff)
	}
}

func TestDraftSendGuard(t *testing.T) {
	t.Parallel()
	usable := []string{rootMain, rootDocs}
	cases := []struct {
		name        string
		known       bool
		roots       []string
		root        string
		wantBlocked bool
		wantHint    string
	}{
		{"a workspace still loading blocks nothing", false, nil, "", false, ""},
		{"no source folder", true, nil, "", true, hintNoRoot},
		{"the only root is missing on disk", true, []string{}, "", true, hintNoRoot},
		{"a usable root passes", true, usable, rootDocs, false, ""},
		{"a root outside the usable ones blocks and says to pick one", true, usable, "gone", true, hintPickRoot},
		{"no root chosen blocks and says to pick one", true, usable, "", true, hintPickRoot},
	}
	for _, tc := range cases {
		blocked, hint := DraftSendGuard(tc.known, tc.roots, tc.root)
		if blocked != tc.wantBlocked || hint != tc.wantHint {
			t.Errorf("%s: got (%v, %q), want (%v, %q)", tc.name, blocked, hint, tc.wantBlocked, tc.wantHint)
		}
	}
}

func TestEffortsForModel(t *testing.T) {
	t.Parallel()
	base := CapabilityEfforts(true, nil)
	entry := func(id string, efforts []string, known, isDefault bool) Model {
		return Model{ID: id, Label: id, IsDefault: isDefault, Efforts: efforts, EffortsKnown: known}
	}
	list := func(models ...Model) *Listing { return &Listing{Models: models} }
	cases := []struct {
		name    string
		base    []string
		listing *Listing
		model   string
		want    []string
	}{
		{"the listing's own levels", base, list(entry("a", []string{effortHighT}, true, false)), "a", []string{effortHighT}},
		{"two levels in the listing's order", base, list(entry("b", []string{effortHighT, effortMediumT}, true, false)), "b", []string{effortHighT, effortMediumT}},
		{"an older listing falls back to the capability", base, list(entry(modelOld, nil, false, false)), modelOld, base},
		{"an unlisted model falls back", base, list(entry(modelOld, nil, false, false)), "unlisted", base},
		{"a missing listing falls back", base, nil, modelOld, base},
		{"an unavailable listing falls back", base, &Listing{Models: []Model{entry(modelOld, nil, false, false)}, UnavailableReason: "failed"}, modelOld, base},
		{"a model with no effort offers none", base, list(entry("n", nil, true, false)), "n", nil},
		{"never more than the capability", base, list(entry("x", []string{effortHighT, "ultra"}, true, false)), "x", []string{effortHighT}},
		{"a vendor without effort offers none", nil, list(entry("x", []string{effortHighT}, true, false)), "x", nil},
		{"an empty model id reads the default entry", base, list(entry(modelDefault, []string{effortHighT}, true, true), entry("b", []string{effortHighT, effortMediumT}, true, false)), "", []string{effortHighT}},
	}
	for _, tc := range cases {
		if diff := cmp.Diff(tc.want, EffortsForModel(tc.base, tc.listing, tc.model)); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.name, diff)
		}
	}
}

func TestEffortResetNote(t *testing.T) {
	t.Parallel()
	cases := []struct {
		effort, model string
		offered       []string
		want          string
	}{
		{effortMediumT, modelOpus, []string{effortHighT}, "medium is not available for opus; effort reset to the default."},
		{effortMediumT, "", []string{effortHighT}, "medium is not available for the vendor default; effort reset to the default."},
		{effortHighT, modelOpus, []string{effortHighT}, ""},
		{"", modelOpus, []string{effortHighT}, ""},
	}
	for _, tc := range cases {
		if got := EffortResetNote(tc.effort, tc.model, tc.offered); got != tc.want {
			t.Errorf("EffortResetNote(%q, %q, %v) = %q, want %q", tc.effort, tc.model, tc.offered, got, tc.want)
		}
	}
}

func TestMenuGroupSaysCouldNotCheckAndStaysUsable(t *testing.T) {
	t.Parallel()
	for _, outcome := range []string{string(CheckOutcomeFailed), string(CheckOutcomeTimedOut)} {
		g := buildMenuGroup(&MenuVendorInput{Vendor: vendorClaude, ProbeKnown: true, Outcome: outcome}, &DraftChoice{}, "")
		if g.Reason != "Could not check" || len(g.Rows) == 0 || !g.Rows[0].Default {
			t.Errorf("%s: group = %+v", outcome, g)
		}
	}
}

// The composer offers only what the vendor accepts at start (FUG-577).
func TestCapabilityEffortsFollowTheVendorsAcceptedLevels(t *testing.T) {
	t.Parallel()
	accepted := []string{"low", "medium", "high"}
	if got := CapabilityEfforts(true, accepted); !slices.Equal(got, accepted) {
		t.Fatalf("efforts = %q, want %q", got, accepted)
	}
}
