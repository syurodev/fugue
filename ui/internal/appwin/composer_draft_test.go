package appwin

import (
	"image"
	"strings"
	"testing"
	"time"

	"gioui.org/io/key"
	"gioui.org/layout"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

func seedDraftWorkspaces(sc *screens, twoRoots bool) {
	sc.applyResult(session.Result{
		Kind: session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{
			{ID: testWorkspace, Name: testBackend, ConfigRevision: 1},
			{ID: "ws2", Name: "docs", ConfigRevision: 1},
		},
	})
	roots := []client.WorkspaceRoot{{Name: testMainRoot, Path: "/repo/main", Access: "rw"}}
	if twoRoots {
		roots = append(roots, client.WorkspaceRoot{Name: testRootWeb, Path: testRootWebPath, Access: "rw"})
	}
	sc.applyResult(session.Result{
		Kind: session.ResultWorkspace,
		Workspace: client.Workspace{
			ID: testWorkspace, Name: testBackend, ConfigHash: "h1", ConfigRevision: 1, Roots: roots,
		},
	})
	sc.applyResult(session.Result{
		Kind: session.ResultWorkspace,
		Workspace: client.Workspace{
			ID: "ws2", Name: "docs", ConfigHash: "h2", ConfigRevision: 1,
			Roots: []client.WorkspaceRoot{{Name: "docs", Path: "/repo/docs", Access: "rw"}},
		},
	})
}

func TestDraftOpensWithoutRPCsFromEveryEntry(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openSession("") // start at empty main slot

	// Entry 1: direct openDraft(workspaceID).
	fx.sc.openDraft(testWorkspace)
	if !fx.c.draft.active || fx.c.draft.wsID != testWorkspace || fx.c.draft.fromStartScreen {
		t.Fatalf("draft after openDraft(ws1) = %+v, want active ws1 fromStartScreen=false", fx.c.draft)
	}
	if !fx.c.draft.focusWanted {
		t.Fatal("openDraft did not request focus on the draft composer")
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("openDraft issued RPCs: %+v", calls)
	}

	// Entry 2: openDraft("") from start screen shows workspace chip.
	fx.sc.closeDraft()
	fx.sc.openDraft("")
	if !fx.c.draft.active || !fx.c.draft.fromStartScreen || fx.c.draft.wsID != testWorkspace {
		t.Fatalf("draft after openDraft(\"\") = %+v, want active fromStartScreen=true", fx.c.draft)
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("openDraft(\"\") issued RPCs: %+v", calls)
	}

	// Entry 3: empty state "New session" click calls openDraft("").
	fx.sc.closeDraft()
	h := newFrameRunner(t)
	var box image.Rectangle
	h.frame(t, image.Pt(800, 600), func(gtx *layout.Context) {
		box = fx.sc.layoutMainEmptyStateDims(gtx, h.env)
	})
	if box.Empty() {
		t.Fatal("empty state rendered empty box")
	}
	// Layout document never persists draft state.
	if ref := fx.sc.grid.mainRef(); ref.Kind != KindSession || ref.ID != "" {
		t.Fatalf("main slot ref = %+v, want KindSession with empty ID", ref)
	}
}

func TestDraftFirstSendStartsSessionThenSendsPrompt(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.vendor = client.VendorClaude
	d.model = "claude-sonnet-4-5"
	d.effort = "high"
	d.rootSel = testRootWeb
	d.area.SetText("Explain this codebase")

	fx.c.submitDraft(fx.sc)
	if !d.starting {
		t.Fatal("submitDraft did not mark start in flight")
	}
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart || calls[0].workspace != testWorkspace ||
		calls[0].root != testRootWeb || calls[0].model != "claude-sonnet-4-5" || calls[0].effort != "high" {
		t.Fatalf("first RPC = %+v, want StartSession with chosen profile and root", calls)
	}

	// Simulate host returning the created session.
	startedSess := client.Session{
		ID: startedID, Vendor: client.VendorClaude, State: stateReady,
		WorkspaceID: testWorkspace, Model: "claude-sonnet-4-5", Effort: "high", RootName: testRootWeb,
	}
	fx.sc.applyPostResult(session.PostResult{
		Kind:           session.PostStart,
		Started:        startedID,
		StartedSession: startedSess,
	})
	if d.active {
		t.Fatal("draft remained active after StartSession succeeded")
	}
	if fx.sc.open != startedID {
		t.Fatalf("open session = %q, want %q", fx.sc.open, startedID)
	}

	// Poster should now deliver Send with the draft's prompt and a distinct command ID.
	calls = fx.awaitWrite()
	if len(calls) != 2 || calls[1].method != callSend || calls[1].session != startedID || calls[1].text != "Explain this codebase" {
		t.Fatalf("calls = %+v, want Send after StartSession", calls)
	}
	if calls[0].commandID == "" || calls[1].commandID == "" || calls[0].commandID == calls[1].commandID {
		t.Fatalf("command IDs = (%q, %q), want distinct non-empty IDs", calls[0].commandID, calls[1].commandID)
	}
}

func TestDraftRefusedStartKeepsTextAndChips(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name        string
		err         error
		wantRefused bool
		wantSubstr  string
	}{
		{
			name:        "capacity",
			err:         capacityRefusal(t, &hostv1.ErrorDetail{Code: "vendor.capacity", RunningSessions: 8, SessionLimit: 8, SessionLimitScope: "machine"}),
			wantRefused: true,
			wantSubstr:  "8 of 8 vendor sessions are running",
		},
		{
			name:        "vault locked",
			err:         scriptedCodedErr(t, "vendor.vault_locked", "the vault is locked; vendor sessions cannot start or take input"),
			wantRefused: false,
			wantSubstr:  "vault is locked",
		},
		{
			name:        "invalid model",
			err:         scriptedCodedErr(t, "vendor.invalid_profile", "a session profile value is not allowed"),
			wantRefused: false,
			wantSubstr:  "not valid",
		},
		{
			name:        "vendor missing",
			err:         scriptedCodedErr(t, "vendor.unsupported", "the vendor or operation is not supported in this phase"),
			wantRefused: false,
			wantSubstr:  "unavailable",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
			seedDraftWorkspaces(fx.sc, false)
			fx.sc.openDraft(testWorkspace)
			d := fx.c.draft
			d.model = "custom-model"
			d.effort = "high"
			d.area.SetText("keep my prompt")
			d.starting = true
			d.pendingPrompt = "keep my prompt"

			fx.sc.applyPostResult(session.PostResult{Kind: session.PostStart, Err: tc.err})
			if !d.active || d.starting {
				t.Fatalf("after refusal: active=%v starting=%v, want active=true starting=false", d.active, d.starting)
			}
			if d.area.Text() != "keep my prompt" || d.model != "custom-model" || d.effort != "high" {
				t.Fatalf("draft state lost on refusal: text=%q model=%q effort=%q", d.area.Text(), d.model, d.effort)
			}
			if d.refused != tc.wantRefused {
				t.Fatalf("refused = %v, want %v (err=%q)", d.refused, tc.wantRefused, d.lastErr)
			}
			if !strings.Contains(strings.ToLower(d.lastErr), strings.ToLower(tc.wantSubstr)) {
				t.Fatalf("lastErr = %q, want substring %q", d.lastErr, tc.wantSubstr)
			}
		})
	}
}

func TestDraftClosingUntouchedSendsNothing(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.sc.closeDraft()
	if fx.c.draft.active {
		t.Fatal("draft still active after closeDraft")
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("closing untouched draft sent RPCs: %+v", calls)
	}
}

func TestDraftDoubleSendStartsOneSession(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.c.draft.area.SetText("first prompt")

	fx.c.submitDraft(fx.sc)
	fx.c.submitDraft(fx.sc)

	calls := fx.awaitWrite()
	// Give the poster goroutine a brief moment; no second StartSession should appear.
	time.Sleep(30 * time.Millisecond)
	calls = fx.fake.taken()
	if len(calls) != 1 || calls[0].method != callStart {
		t.Fatalf("calls = %+v, want exactly one StartSession", calls)
	}
}

func TestDraftDisabledVendorCannotBeChosen(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	fx.c.applyProbes([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: "2.1.331", Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: "0.167.0", Login: client.AccountLoginLoggedOut, Capability: client.Capability{}},
		// VendorAGY absent -> not installed.
	})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)

	if reason := fx.c.vendorDisabledReason(fx.sc, client.VendorClaude); reason != "" {
		t.Fatalf("claude disabled reason = %q, want empty", reason)
	}
	if reason := fx.c.vendorDisabledReason(fx.sc, client.VendorCodex); reason == "" {
		t.Fatal("logged-out codex had empty disabled reason")
	}
	if reason := fx.c.vendorDisabledReason(fx.sc, client.VendorAGY); reason == "" {
		t.Fatal("missing agy had empty disabled reason")
	}

	// Attempting to select a disabled vendor leaves draft.vendor unchanged.
	fx.c.chooseDraftVendor(fx.sc, client.VendorCodex)
	if fx.c.draft.vendor != client.VendorClaude {
		t.Fatalf("draft vendor changed to disabled codex: %q", fx.c.draft.vendor)
	}
	fx.c.chooseDraftVendor(fx.sc, client.VendorAGY)
	if fx.c.draft.vendor != client.VendorClaude {
		t.Fatalf("draft vendor changed to missing agy: %q", fx.c.draft.vendor)
	}
}

func TestDraftEffortChipHidesWithoutCapability(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: false})
	fx.c.applyProbes([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: "2.1.331", Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: "0.167.0", Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: false}},
	})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)

	fx.c.draft.vendor = client.VendorClaude
	if !fx.c.draftShowsEffort() {
		t.Fatal("expected effort chip when Capability.Effort is true")
	}
	fx.c.draft.vendor = client.VendorCodex
	if fx.c.draftShowsEffort() {
		t.Fatal("expected effort chip to hide when Capability.Effort is false")
	}
}

func TestDraftRootChipHidesWithSingleRoot(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	if fx.c.draftShowsRoot(fx.sc) {
		t.Fatal("root chip should hide with one root")
	}

	seedDraftWorkspaces(fx.sc, true)
	if !fx.c.draftShowsRoot(fx.sc) {
		t.Fatal("root chip should show with two roots")
	}
}

func TestDraftDefaultsFromLatestWorkspaceSessionOrClaude(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	fx.c.applyProbes([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: "2.1.331", Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorAGY, Version: "1.5.10", Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
	})
	seedDraftWorkspaces(fx.sc, true)

	// No sessions yet -> defaults to Claude with vendor default.
	fx.sc.openDraft(testWorkspace)
	if fx.c.draft.vendor != client.VendorClaude || fx.c.draft.model != "" || fx.c.draft.effort != "" {
		t.Fatalf("empty workspace defaults = %+v, want claude with empty model/effort", fx.c.draft)
	}

	// Add sessions: ws1 has older Claude and newer AGY session; ws2 has none.
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{
			ID: "old-s", Vendor: client.VendorClaude, WorkspaceID: testWorkspace,
			Model: "claude-sonnet-4-5", Effort: "low", RootName: testMainRoot,
			UpdatedAt: "2026-11-29T10:00:00Z",
		},
		{
			ID: "new-s", Vendor: client.VendorAGY, WorkspaceID: testWorkspace,
			Model: "gemini-3-pro", Effort: "high", RootName: testRootWeb,
			UpdatedAt: "2026-11-29T12:00:00Z",
		},
	}})

	fx.sc.openDraft(testWorkspace)
	if fx.c.draft.vendor != client.VendorAGY || fx.c.draft.model != "gemini-3-pro" ||
		fx.c.draft.effort != "high" || fx.c.draft.rootSel != testRootWeb {
		t.Fatalf("defaults from latest session = %+v, want agy/gemini-3-pro/high/web", fx.c.draft)
	}

	// Start screen (openDraft("")) picks last-used workspace (ws1).
	fx.sc.openDraft("")
	if fx.c.draft.wsID != testWorkspace || !fx.c.draft.fromStartScreen {
		t.Fatalf("openDraft(\"\") picked %q (fromStart=%v), want %q", fx.c.draft.wsID, fx.c.draft.fromStartScreen, testWorkspace)
	}
}

func TestDraftRecentModelsUpToFivePerVendorAndWorkspace(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{ID: "1", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m1", UpdatedAt: "2026-11-29T01:00:00Z"},
		{ID: "2", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m2", UpdatedAt: "2026-11-29T02:00:00Z"},
		{ID: "3", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m3", UpdatedAt: "2026-11-29T03:00:00Z"},
		{ID: "4", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m4", UpdatedAt: "2026-11-29T04:00:00Z"},
		{ID: "5", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m5", UpdatedAt: "2026-11-29T05:00:00Z"},
		{ID: "6", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m6", UpdatedAt: "2026-11-29T06:00:00Z"},
		{ID: "7", Vendor: client.VendorClaude, WorkspaceID: testWorkspace, Model: "m6", UpdatedAt: "2026-11-29T07:00:00Z"}, // duplicate
		{ID: "8", Vendor: client.VendorClaude, WorkspaceID: "ws2", Model: "other-ws", UpdatedAt: "2026-11-29T08:00:00Z"},
		{ID: "9", Vendor: client.VendorCodex, WorkspaceID: testWorkspace, Model: "gpt-5", UpdatedAt: "2026-11-29T09:00:00Z"},
	}})
	fx.sc.openDraft(testWorkspace)
	recent := fx.c.recentModels(fx.sc, testWorkspace, client.VendorClaude)
	want := []string{"m6", "m5", "m4", "m3", "m2"}
	if len(recent) != len(want) {
		t.Fatalf("recent models = %v, want %v", recent, want)
	}
	for i := range want {
		if recent[i] != want[i] {
			t.Fatalf("recent[%d] = %q, want %q (all=%v)", i, recent[i], want[i], recent)
		}
	}
}

func TestStartedSessionShowsReadOnlyChipsWithTooltip(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{
		ID: "s-prof", Vendor: client.VendorClaude, State: stateReady,
		WorkspaceID: testWorkspace, Model: "claude-opus-4", Effort: "high", RootName: testRootWeb,
	}}})
	fx.sc.openSession("s-prof")

	chips := fx.c.sessionChipItems(fx.sc, session.Session{
		ID: "s-prof", Vendor: client.VendorClaude, State: stateReady,
		WorkspaceID: testWorkspace, Model: "claude-opus-4", Effort: "high", RootName: testRootWeb,
	})
	if len(chips) != 3 {
		t.Fatalf("session chips count = %d, want 3 (model, effort, root)", len(chips))
	}
	for i, ch := range chips {
		if !ch.Props.ReadOnly {
			t.Fatalf("session chip %d (%q) ReadOnly = false, want true", i, ch.Props.Label)
		}
		if ch.Props.Tooltip != readOnlyChipTooltip {
			t.Fatalf("session chip %d tooltip = %q, want %q", i, ch.Props.Tooltip, readOnlyChipTooltip)
		}
	}
	// Suppress unused import warnings if any helper uses kit/workspace/key/connect.
	_ = kit.IconCpu
	_ = workspace.EventConfigChanged
	_ = key.NameReturn
	_ = connect.CodeInvalidArgument
}
