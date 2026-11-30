package appwin

import (
	"image"
	"testing"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

const testEffortHighSuffix = "· high"

func TestModelChipMergesModelAndEffort(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name                         string
		vendor, model, effort        string
		supported                    bool
		wantLabel, wantSuffix, wantT string
	}{
		{
			"effort set", client.VendorClaude, "claude-sonnet-4-5", testStartEffort, true,
			"claude-sonnet-4-5", testEffortHighSuffix, "Claude · claude-sonnet-4-5 · effort high",
		},
		{
			"vendor without effort", client.VendorCodex, draftTestGPT5Model, testStartEffort, false,
			draftTestGPT5Model, "", "Codex · gpt-5",
		},
		{
			"empty model", client.VendorClaude, "", testStartEffort, true,
			"Claude default", testEffortHighSuffix, "Claude · Claude default · effort high",
		},
		{
			"auto effort", client.VendorClaude, "claude-opus-4", "", true,
			"claude-opus-4", "", "Claude · claude-opus-4",
		},
	}
	for _, tc := range cases {
		if got := modelLabel(tc.vendor, tc.model); got != tc.wantLabel {
			t.Errorf("%s: label = %q, want %q", tc.name, got, tc.wantLabel)
		}
		if got := effortSuffix(tc.effort, tc.supported); got != tc.wantSuffix {
			t.Errorf("%s: suffix = %q, want %q", tc.name, got, tc.wantSuffix)
		}
		if got := modelChipTooltip(tc.vendor, tc.model, tc.effort, tc.supported); got != tc.wantT {
			t.Errorf("%s: tooltip = %q, want %q", tc.name, got, tc.wantT)
		}
	}
}

func TestDraftChipRowIsTheTwoMergedChips(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft("")
	fx.c.draft.effort = "high"
	fx.c.draft.model = draftTestSonnetModel
	fx.c.draft.rootSel = testRootWeb

	items := fx.c.draftChipItems(fx.sc, false)
	if len(items) != 2 {
		t.Fatalf("draft chips = %d, want the model chip and the place chip", len(items))
	}
	model, place := items[modelChipIdx].Props, items[placeChipIdx].Props
	if model.Label != draftTestSonnetModel || model.Suffix != testEffortHighSuffix || model.TrailingIcon == "" {
		t.Fatalf("model chip = %+v", model)
	}
	if place.Prefix != testBackend+" ›" || place.Label != testRootWeb || place.ReadOnly {
		t.Fatalf("place chip = %+v, want an interactive %q › %q", place, testBackend, testRootWeb)
	}
	if !items[modelChipIdx].Shrink || items[placeChipIdx].Shrink {
		t.Fatal("only the model chip gives up width first")
	}
}

func TestPlaceChipShowsWorkspaceAloneForASingleRoot(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft("")
	place := fx.c.draftPlaceChipProps(fx.sc, false)
	if place.Prefix != "" || place.Label != testBackend {
		t.Fatalf("single-root place chip = prefix %q label %q, want %q alone", place.Prefix, place.Label, testBackend)
	}
}

func TestPlaceMenuHasWorkspaceThenRootSections(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft("")

	ids := menuIDs(fx.c.placeMenuItems(fx.sc))
	want := []string{
		placeHeaderWorkspace, placeWorkspacePrefix + testWorkspace, placeWorkspacePrefix + draftTestWS2, "",
		placeHeaderRoot, placeRootPrefix + testMainRoot, placeRootPrefix + testRootWeb,
	}
	if !equalStrings(ids, want) {
		t.Fatalf("start-screen draft menu = %v, want %v", ids, want)
	}
	items := fx.c.placeMenuItems(fx.sc)
	if items[1].Icon != kit.IconCheck || items[2].Icon == kit.IconCheck {
		t.Fatal("the current workspace, and only it, carries the check")
	}
	if items[5].Icon != kit.IconCheck {
		t.Fatal("the resolved root carries the check")
	}

	seedDraftWorkspaces(fx.sc, false)
	for _, id := range menuIDs(fx.c.placeMenuItems(fx.sc)) {
		if id == placeHeaderRoot {
			t.Fatal("a single-root workspace shows no Root section")
		}
	}
}

func TestPlaceMenuLocksTheWorkspaceWhenOpenedFromOne(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft(testWorkspace)

	ids := menuIDs(fx.c.placeMenuItems(fx.sc))
	want := []string{placeHeaderRoot, placeRootPrefix + testMainRoot, placeRootPrefix + testRootWeb}
	if !equalStrings(ids, want) {
		t.Fatalf("workspace-opened draft menu = %v, want only the roots %v", ids, want)
	}
	if fx.c.draftPlaceChipProps(fx.sc, false).ReadOnly {
		t.Fatal("with several roots the place chip stays interactive")
	}

	seedDraftWorkspaces(fx.sc, false)
	locked := fx.c.draftPlaceChipProps(fx.sc, false)
	if !locked.ReadOnly || locked.TrailingIcon != "" || locked.Label != testBackend {
		t.Fatalf("locked single-root chip = %+v, want a visible read-only workspace", locked)
	}
}

func TestStartedSessionKeepsBothChipsReadOnly(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	sess := session.Session{
		ID: "s-prof", Vendor: client.VendorClaude, State: stateRunning,
		WorkspaceID: testWorkspace, Model: draftTestOpusModel, Effort: testStartEffort, RootName: testRootWeb,
	}
	chips := fx.c.sessionChipItems(fx.sc, sess)
	if len(chips) != 2 {
		t.Fatalf("session chips = %d, want the merged model and place chips", len(chips))
	}
	for i, ch := range chips {
		p := ch.Props
		if !p.ReadOnly || p.TrailingIcon != "" || p.Tooltip != readOnlyChipTooltip {
			t.Fatalf("session chip %d = %+v, want read-only, no chevron, the fixed-for-session tooltip", i, p)
		}
	}
	if chips[0].Props.Suffix != "· "+testStartEffort {
		t.Fatalf("session model chip suffix = %q", chips[0].Props.Suffix)
	}
	if chips[1].Props.Prefix != testBackend+" ›" || chips[1].Props.Label != testRootWeb {
		t.Fatalf("session place chip = %+v", chips[1].Props)
	}
}

func TestRoundActionsFollowTheSessionState(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Steer: true, Interrupt: true})
	c := fx.c
	sess := func(state string) session.Session {
		return session.Session{ID: "s1", Vendor: client.VendorClaude, State: state}
	}
	check := func(name string, got []roundAction, want ...roundAction) {
		t.Helper()
		if len(got) != len(want) {
			t.Fatalf("%s: actions = %+v, want %+v", name, got, want)
		}
		for i := range want {
			if got[i] != want[i] {
				t.Fatalf("%s: action %d = %+v, want %+v", name, i, got[i], want[i])
			}
		}
	}
	check("empty ready", c.roundActions(sess(stateReady), false, false),
		roundAction{label: tipSend, disabled: true})
	check("typed ready", c.roundActions(sess(stateReady), true, false),
		roundAction{label: tipSend})
	check("typed but disconnected", c.roundActions(sess(stateReady), true, true),
		roundAction{label: tipSend, disabled: true})
	check("running, nothing typed", c.roundActions(sess(stateRunning), false, false),
		roundAction{stop: true, label: tipStop})
	check("running, typed: steer beside stop", c.roundActions(sess(stateRunning), true, false),
		roundAction{label: tipSteer}, roundAction{stop: true, label: tipStop})

	c.applyProbes([]client.VendorProbe{{Vendor: client.VendorClaude, Capability: client.Capability{Interrupt: true}}})
	check("running, vendor cannot steer", c.roundActions(sess(stateRunning), true, false),
		roundAction{stop: true, label: tipStop})
}

func TestDraftSendButtonShowsASpinnerWhileStarting(t *testing.T) {
	t.Parallel()
	ready := arrowButtonProps(tipSend, false, false)
	if ready.Busy || ready.Disabled || ready.Icon != kit.IconArrowUp || ready.Variant != kit.IconButtonPrimaryRound {
		t.Fatalf("ready arrow = %+v", ready)
	}
	starting := arrowButtonProps(tipStarting, true, true)
	if !starting.Busy || starting.Disabled {
		t.Fatalf("starting arrow = %+v, want a busy (spinner) button that is not dimmed", starting)
	}
	stop := stopButtonProps(false)
	if stop.Icon != kit.IconSquare || !stop.IconFilled || stop.Label != tipStop {
		t.Fatalf("stop button = %+v", stop)
	}
}

func menuIDs(items []kit.MenuItem) []string {
	ids := make([]string, 0, len(items))
	for i := range items {
		ids = append(ids, items[i].ID)
	}
	return ids
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// TestDraftBoxHeightIsTextPlusOneChipRow pins the one-line row: however long
// the chips are, the box is the text area plus one chip row and the row stays
// inside it.
func TestDraftBoxHeightIsTextPlusOneChipRow(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft("")
	fx.c.draft.area.SetText("hello")
	h := newFrameRunner(t)
	measure := func() (total int, row image.Point) {
		h.frame(t, image.Pt(520, 400), func(gtx *layout.Context) {
			total = fx.c.measureDraft(h.env, gtx, fx.sc)
			cg := *gtx
			cg.Constraints = layout.Constraints{Max: image.Pt(420, 400)}
			row = fx.c.layoutDraftChipRow(h.env, &cg, fx.sc, false).Size
		})
		return total, row
	}
	shortTotal, shortRow := measure()
	fx.c.draft.model = "claude-sonnet-4-5-20250929-with-a-very-long-name"
	fx.c.draft.rootSel = testRootWeb
	longTotal, longRow := measure()
	if shortTotal != longTotal {
		t.Fatalf("draft height %d with short chips, %d with long ones: it must not change", shortTotal, longTotal)
	}
	if shortRow.Y != longRow.Y || shortRow.Y > 28 {
		t.Fatalf("chip row height %d / %d, want one chip row", shortRow.Y, longRow.Y)
	}
}
