package appwin

import (
	"errors"
	"strings"
	"testing"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/session"
)

const draftSyncPrompt = "typed before detail"

var errDraftStartRefused = errors.New("host refused the start")

func TestDraftSubmitWaitsForWorkspaceDetail(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	reads := &recordingReader{}
	fx.sc.wsReads = reads
	fx.sc.applyResult(session.Result{
		Kind:       session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{{ID: testWorkspace, Name: testBackend, ConfigRevision: 1}},
	})

	fx.sc.openDraft(testWorkspace)
	if len(reads.details) != 1 || reads.details[0] != testWorkspace {
		t.Fatalf("detail reads on open = %v, want one for %q", reads.details, testWorkspace)
	}
	d := fx.c.draft
	d.area.SetText(draftSyncPrompt)
	fx.c.submitDraft(fx.sc)
	if d.starting || d.area.Text() != draftSyncPrompt {
		t.Fatalf("submit before detail: starting=%v text=%q, want refused with text kept", d.starting, d.area.Text())
	}
	if got := fx.c.draftHelper(fx.sc); got != helperLoadingWorkspace {
		t.Fatalf("helper = %q, want %q", got, helperLoadingWorkspace)
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("RPCs before detail: %+v", calls)
	}

	twoRootDetail(fx, "h1", 1, 0)
	fx.c.submitDraft(fx.sc)
	if !d.starting {
		t.Fatal("submit after detail did not start the session")
	}
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart || calls[0].root == "" {
		t.Fatalf("start = %+v, want StartSession with a resolved root", calls)
	}
}

func TestDraftChoosingWorkspaceRequestsDetail(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	reads := &recordingReader{}
	fx.sc.wsReads = reads
	fx.sc.applyResult(session.Result{
		Kind: session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{
			{ID: testWorkspace, Name: testBackend, ConfigRevision: 1},
			{ID: draftTestWS2, Name: testSetRootDocs, ConfigRevision: 1},
		},
	})
	fx.sc.openDraft("")
	fx.c.applyDraftDefaults(fx.sc, draftTestWS2)
	found := false
	for _, id := range reads.details {
		found = found || id == draftTestWS2
	}
	if !found {
		t.Fatalf("detail reads = %v, want one for %q", reads.details, draftTestWS2)
	}
}

func TestDraftWorkspaceRemovedSurfacesChipInsteadOfRetargeting(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	if d.fromStartScreen {
		t.Fatal("workspace-bound draft already shows the chip")
	}

	fx.sc.applyResult(session.Result{
		Kind:       session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{{ID: draftTestWS2, Name: testSetRootDocs, ConfigRevision: 1}},
	})
	if !d.fromStartScreen || d.wsID != draftTestWS2 || d.lastErr == "" {
		t.Fatalf("draft = ws %q chip %v err %q, want chip shown, fallback workspace and a notice", d.wsID, d.fromStartScreen, d.lastErr)
	}

	fx.sc.applyResult(session.Result{Kind: session.ResultWorkspaces})
	if !d.fromStartScreen {
		t.Fatal("draft without any workspace lost its chip")
	}
}

func TestDraftReopenSameWorkspaceKeepsText(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.c.draft.area.SetText("keep me")
	gen := fx.c.draft.gen

	fx.sc.openDraft(testWorkspace)
	if fx.c.draft.area.Text() != "keep me" || fx.c.draft.gen != gen || !fx.c.draft.focusWanted {
		t.Fatalf("reopen reset the draft: text=%q gen=%d->%d", fx.c.draft.area.Text(), gen, fx.c.draft.gen)
	}
	fx.sc.openDraft(draftTestWS2)
	if fx.c.draft.area.Text() != "" {
		t.Fatal("opening another workspace kept the text")
	}
}

func TestDraftClosesWhenMainSlotLeavesEmptySession(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.sc.closeDraftWhenMainMoved()
	if !fx.c.draft.active {
		t.Fatal("draft closed while the main slot is still the empty session")
	}
	fx.sc.grid.openMain(SlotRef{Kind: KindTeam, ID: "t1"})
	fx.sc.closeDraftWhenMainMoved()
	if fx.c.draft.active || fx.c.draftOverlayOpen() {
		t.Fatal("draft stayed active after the main slot moved to a team")
	}
}

func TestDraftLostStartFailureIsReported(t *testing.T) {
	t.Parallel()
	const prompt = "prompt of a closed draft"
	fx, startID := startDraftA(t, prompt)
	fx.sc.closeDraft()

	fx.sc.applyPostResult(session.PostResult{Kind: session.PostStart, CommandID: startID, Err: errDraftStartRefused})
	if !strings.Contains(fx.sc.lastErr, testBackend) || !strings.Contains(fx.sc.lastErr, errDraftStartRefused.Error()) {
		t.Fatalf("lastErr = %q, want the workspace name and the cause", fx.sc.lastErr)
	}
}

func TestDraftLostStartFailureRestoresPromptIntoEmptyDraft(t *testing.T) {
	t.Parallel()
	const prompt = "prompt of a closed draft"
	fx, startID := startDraftA(t, prompt)
	fx.sc.closeDraft()
	fx.sc.openDraft(draftTestWS2)
	fx.sc.applyPostResult(session.PostResult{Kind: session.PostStart, CommandID: startID, Err: errDraftStartRefused})
	if fx.c.draft.area.Text() != prompt {
		t.Fatalf("empty open draft text = %q, want the lost prompt restored", fx.c.draft.area.Text())
	}
}

func TestDraftVendorReasonIsCheckingWhileProbesPending(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	c := fx.c
	c.probes = map[string]client.VendorProbe{}
	c.probeFailed = false
	if got := c.vendorDisabledReason(fx.sc, client.VendorCodex); got != "Checking…" {
		t.Fatalf("pending reason = %q, want Checking…", got)
	}
	c.probeFailed = true
	if got := c.vendorDisabledReason(fx.sc, client.VendorCodex); got == "Not installed" {
		t.Fatalf("failed-probe reason = %q, must not claim not installed", got)
	}
}

func TestDraftSubmitRetriesAfterFailedDetailRead(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	reads := &recordingReader{}
	fx.sc.wsReads = reads
	fx.sc.applyResult(session.Result{
		Kind:       session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{{ID: testWorkspace, Name: testBackend, ConfigRevision: 1}},
	})
	fx.sc.openDraft(testWorkspace)
	fx.c.draft.area.SetText(draftSyncPrompt)
	gen := reads.gens[0]

	fx.sc.applyResult(session.Result{
		Kind: session.ResultWorkspace, WorkspaceID: testWorkspace, Generation: gen, Err: errDraftStartRefused,
	})
	fx.c.submitDraft(fx.sc)
	if len(reads.details) != 2 {
		t.Fatalf("detail reads = %v, want a re-read after the failure", reads.details)
	}
	if fx.c.draft.starting {
		t.Fatal("submit started without detail")
	}

	twoRootDetail(fx, "h1", 1, 0)
	fx.c.submitDraft(fx.sc)
	if !fx.c.draft.starting {
		t.Fatal("submit after the retried detail did not start")
	}
	fx.awaitWrite()
}
