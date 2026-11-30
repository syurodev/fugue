package appwin

import (
	"context"
	"fmt"
	"image"
	"sync/atomic"
	"testing"
	"time"

	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

const (
	menuTestCodexModel = "gpt-5.2"
	menuTestHaikuModel = "claude-haiku-4-5"
	menuTestDefaultLbl = "Default (recommended)"
	menuTestUpdatedAt  = "2026-11-29T12:00:00Z"
	menuTestGPTLabel   = "GPT 5.2"
)

func menuFixture(t *testing.T, codexLogin string) *composerFixture {
	t.Helper()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	fx.c.applyProbes([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, Login: codexLogin, Capability: client.Capability{}},
	})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.sc.applyModelsResults([]modelsResult{
		{Vendor: client.VendorClaude, Models: client.VendorModels{Models: []client.VendorModel{
			{ID: "default", Label: menuTestDefaultLbl, IsDefault: true},
			{ID: draftTestSonnetModel, Label: "Sonnet 4.5"},
			{ID: menuTestHaikuModel, Label: "Haiku 4.5"},
		}}},
		{Vendor: client.VendorCodex, Models: client.VendorModels{Models: []client.VendorModel{
			{ID: menuTestCodexModel, Label: menuTestGPTLabel, IsDefault: true},
		}}},
	})
	return fx
}

func groupByID(groups []kit.GroupedMenuGroup, id string) (kit.GroupedMenuGroup, bool) {
	for i := range groups {
		if groups[i].ID == id {
			return groups[i], true
		}
	}
	return kit.GroupedMenuGroup{}, false
}

func TestModelMenuGroupsEachVendorWithItsDefaultFirstAndACheck(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	fx.c.draft.model = draftTestSonnetModel
	groups := fx.c.modelMenuGroups(fx.sc)
	cl, ok := groupByID(groups, client.VendorClaude)
	if !ok || cl.Title != "Claude" || len(cl.Items) != 3 {
		t.Fatalf("claude group = %+v, want the default, Sonnet and Haiku", cl)
	}
	if cl.Items[0].Label != labelDefaultModel || cl.Items[0].Secondary != "" || cl.Items[0].Checked {
		t.Fatalf("default entry = %+v, want it first, without a note that repeats its label, unchecked", cl.Items[0])
	}
	if !cl.Items[1].Checked || cl.Items[2].Checked {
		t.Fatalf("checks = %v %v, want the current Sonnet only", cl.Items[1].Checked, cl.Items[2].Checked)
	}
	assertCodexAndCustomGroups(t, groups)
}

func assertCodexAndCustomGroups(t *testing.T, groups []kit.GroupedMenuGroup) {
	t.Helper()
	cx, _ := groupByID(groups, client.VendorCodex)
	if len(cx.Items) != 2 || cx.Items[0].Label != labelDefaultModel || cx.Items[1].Search != menuTestCodexModel {
		t.Fatalf("codex group = %+v, want the default entry, then its listed default model", cx)
	}
	last := groups[len(groups)-1]
	if last.ID != customModelID || !last.Pinned || last.Items[0].Label != labelCustomModel {
		t.Fatalf("last group = %+v, want the pinned Custom model entry", last)
	}
}

func TestModelMenuRecentModelsFormATopGroupHiddenOnSearch(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	fx.sc.sidebar.Upsert(&session.Session{
		ID: "r1", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: testWorkspace,
		Model: menuTestHaikuModel, UpdatedAt: menuTestUpdatedAt,
	})
	groups := fx.c.modelMenuGroups(fx.sc)
	if groups[0].ID != "recent" || !groups[0].HideOnSearch || len(groups[0].Items) != 1 || groups[0].Items[0].Search != menuTestHaikuModel {
		t.Fatalf("first group = %+v, want Recent with the workspace's model, hidden while searching", groups[0])
	}
}

func TestModelMenuDisabledVendorShowsItsReasonAndCannotBeChosen(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedOut)
	groups := fx.c.modelMenuGroups(fx.sc)
	cx, _ := groupByID(groups, client.VendorCodex)
	if cx.Note != "Signed out" || len(cx.Items) != 0 {
		t.Fatalf("codex group = %+v, want the reason and no rows, though a list is cached", cx)
	}
	agy, _ := groupByID(groups, client.VendorAGY)
	if agy.Note == "" || len(agy.Items) != 0 {
		t.Fatalf("agy group = %+v, want its reason and no rows", agy)
	}
	d := fx.c.draft
	before := *d
	fx.c.chooseModelItem(fx.sc, client.VendorCodex+modelIDSep+menuTestCodexModel)
	if d.vendor != before.vendor || d.model != before.model {
		t.Fatalf("a disabled vendor's model changed the draft to %q/%q", d.vendor, d.model)
	}
}

func TestModelMenuUnavailableReasonsReachTheGroup(t *testing.T) {
	t.Parallel()
	for reason, want := range map[string]string{
		client.ModelUnavailableNotInstalled: "Not installed",
		client.ModelUnavailableLoggedOut:    "Signed out",
		client.ModelUnavailableUnsupported:  "Model list not supported",
		client.ModelUnavailableTimeout:      "Timed out",
		client.ModelUnavailableFailed:       "Could not list models",
	} {
		t.Run(reason, func(t *testing.T) {
			t.Parallel()
			fx := menuFixture(t, client.AccountLoginLoggedIn)
			fx.sc.applyModelsResults([]modelsResult{{Vendor: client.VendorCodex, Models: client.VendorModels{UnavailableReason: reason}}})
			g, _ := groupByID(fx.c.modelMenuGroups(fx.sc), client.VendorCodex)
			if g.Note != want {
				t.Errorf("note = %q, want %q", g.Note, want)
			}
		})
	}
}

func TestModelMenuChoosingAModelSetsVendorAndModelForTheFirstSend(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	d := fx.c.draft
	fx.c.chooseModelItem(fx.sc, client.VendorCodex+modelIDSep+menuTestCodexModel)
	if d.vendor != client.VendorCodex || d.model != menuTestCodexModel || !d.touched || d.effort != "" {
		t.Fatalf("draft = %q/%q touched=%v effort=%q, want codex/%s, no effort", d.vendor, d.model, d.touched, d.effort, menuTestCodexModel)
	}
	d.area.SetText("hello")
	fx.c.submitDraft(fx.sc)
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart || calls[0].text != "VENDOR_CODEX" || calls[0].model != menuTestCodexModel {
		t.Fatalf("calls = %+v, want StartSession for codex with the chosen model", calls)
	}
}

func TestModelMenuDefaultEntryClearsTheModel(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	d := fx.c.draft
	d.model = draftTestSonnetModel
	fx.c.chooseModelItem(fx.sc, client.VendorClaude+modelIDSep)
	if d.vendor != client.VendorClaude || d.model != "" {
		t.Fatalf("draft = %q/%q, want the claude default (empty model)", d.vendor, d.model)
	}
}

func TestModelMenuCustomModelStillOpensTheFreeTextField(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	d := fx.c.draft
	d.modelMenu.Open()
	fx.c.chooseModelItem(fx.sc, customModelID)
	if !d.modelPop.IsOpen() {
		t.Fatal("Custom model did not open the free-text field")
	}
	d.modelField.SetText("  my-private-model ")
	h := newFrameRunner(t)
	h.frame(t, image.Pt(900, 700), func(gtx *layout.Context) {
		fx.c.layoutDraftOverlays(h.env, gtx, fx.sc, image.Point{})
	})
	d.model = "my-private-model"
	d.area.SetText("go")
	fx.c.submitDraft(fx.sc)
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].model != "my-private-model" {
		t.Fatalf("calls = %+v, want the free-text model passed to the host", calls)
	}
}

func TestModelMenuEmptyListShowsOnlyTheDefaultAndCustomEntries(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	fx.sc.applyModelsResults([]modelsResult{{Vendor: client.VendorClaude, Models: client.VendorModels{}}})
	groups := fx.c.modelMenuGroups(fx.sc)
	cl, _ := groupByID(groups, client.VendorClaude)
	if len(cl.Items) != 1 || cl.Items[0].Label != labelDefaultModel || cl.Note != "" || cl.Busy {
		t.Fatalf("claude group = %+v, want only the default entry", cl)
	}
	if _, ok := groupByID(groups, customModelID); !ok {
		t.Fatal("the custom entry is missing")
	}
}

func TestModelMenuRefreshingShowsASpinnerRowAndRecallStopsWhenTheMenuCloses(t *testing.T) {
	t.Parallel()
	fx := menuFixture(t, client.AccountLoginLoggedIn)
	w := newModelsWorker(func() modelsClient { return nil }, nil)
	fx.sc.modelsWorker = w
	fx.sc.applyModelsResults([]modelsResult{{Vendor: client.VendorClaude, Models: client.VendorModels{
		Models: []client.VendorModel{{ID: draftTestSonnetModel, Label: "Sonnet 4.5"}}, Refreshing: true,
	}}})
	if g, _ := groupByID(fx.c.modelMenuGroups(fx.sc), client.VendorClaude); !g.Busy || g.BusyLabel != labelRefreshing {
		t.Fatalf("claude group = %+v, want a spinner row while refreshing", g)
	}
	d := fx.c.draft
	h := newFrameRunner(t)
	tick := func(step time.Duration) {
		h.now = h.now.Add(step)
		h.frame(t, image.Pt(900, 700), func(*layout.Context) { fx.c.tickModels(h.env, fx.sc) })
	}
	d.modelMenu.Open()
	tick(0)
	if len(w.reqs) != 1 {
		t.Fatalf("queued calls = %d, want one when the refreshing answer is first seen open", len(w.reqs))
	}
	fx.sc.applyModelsResults([]modelsResult{{Vendor: client.VendorClaude, Models: client.VendorModels{Refreshing: true}}})
	tick(time.Second)
	if len(w.reqs) != 1 {
		t.Fatalf("queued calls = %d, want no second call inside 2 s", len(w.reqs))
	}
	tick(2 * time.Second)
	if len(w.reqs) != 2 {
		t.Fatalf("queued calls = %d, want one more after 2 s", len(w.reqs))
	}
	fx.sc.applyModelsResults([]modelsResult{{Vendor: client.VendorClaude, Models: client.VendorModels{Refreshing: true}}})
	d.modelMenu.Close()
	tick(10 * time.Second)
	if len(w.reqs) != 2 {
		t.Fatalf("queued calls = %d, want none once the menu is closed", len(w.reqs))
	}
}

type countingModels struct{ calls atomic.Int32 }

func (c *countingModels) ListVendorModels(ctx context.Context, vendor, _ string, _ bool) (client.VendorModels, error) {
	c.calls.Add(1)
	if vendor == client.VendorCodex {
		<-ctx.Done()
		return client.VendorModels{}, fmt.Errorf("canceled: %w", ctx.Err())
	}
	return client.VendorModels{Models: []client.VendorModel{{ID: "m"}}}, nil
}

func TestModelsWorkerDeliversAnswersAndStopsCleanly(t *testing.T) {
	t.Parallel()
	cm := &countingModels{}
	w := newModelsWorker(func() modelsClient { return cm }, nil)
	w.Start(t.Context())
	w.Do(modelsRequest{Vendor: client.VendorClaude})
	w.Do(modelsRequest{Vendor: client.VendorCodex})
	// A vendor that never answers must not hold the others, nor Stop; a hang
	// here fails by the test timeout.
	res := <-w.Results()
	if res.Vendor != client.VendorClaude || len(res.Models.Models) != 1 {
		t.Fatalf("result = %+v, want claude's list", res)
	}
	w.Stop()
}

func TestModelMenuDefaultEntryDoesNotRepeatItsLabelInTheNote(t *testing.T) {
	t.Parallel()
	for name, want := range map[string]string{
		"Default":               "",
		"default (recommended)": "",
		"Default (recommended)": "",
		menuTestGPTLabel:        menuTestGPTLabel,
		"Not default":           "Not default",
	} {
		if got := defaultNote(name); got != want {
			t.Errorf("defaultNote(%q) = %q, want %q", name, got, want)
		}
	}
}
