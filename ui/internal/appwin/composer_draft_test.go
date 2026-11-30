package appwin

import (
	"image"
	"strings"
	"testing"

	"gioui.org/io/key"
	"gioui.org/layout"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

const (
	draftTestWS2           = "ws2"
	draftTestSonnetModel   = "claude-sonnet-4-5"
	draftTestOpusModel     = "claude-opus-4"
	draftTestGPT5Model     = "gpt-5"
	draftTestClaudeVersion = "2.1.331"
	draftTestCodexVersion  = "0.167.0"
	draftTestCapacityCode  = "vendor.capacity"
	draftTestCapacityScope = "machine"
)

func seedDraftWorkspaces(sc *screens, twoRoots bool) {
	sc.applyResult(session.Result{
		Kind: session.ResultWorkspaces,
		Workspaces: []client.WorkspaceSummary{
			{ID: testWorkspace, Name: testBackend, ConfigRevision: 1},
			{ID: draftTestWS2, Name: testSetRootDocs, ConfigRevision: 1},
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
			ID: draftTestWS2, Name: testSetRootDocs, ConfigHash: "h2", ConfigRevision: 1,
			Roots: []client.WorkspaceRoot{{Name: testSetRootDocs, Path: "/repo/docs", Access: "rw"}},
		},
	})
}

func assertDraftOpenNoRPC(t *testing.T, fx *composerFixture, wantWS string, wantFromStart bool) {
	t.Helper()
	d := fx.c.draft
	if !d.active || d.wsID != wantWS || d.fromStartScreen != wantFromStart || !d.focusWanted {
		t.Fatalf("draft = %+v, want active=true ws=%q fromStart=%v focus=true", d, wantWS, wantFromStart)
	}
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("opening draft issued RPCs: %+v", calls)
	}
}

func TestDraftOpensWithoutRPCsFromEveryEntry(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openSession("") // start at empty main slot

	fx.sc.openDraft(testWorkspace)
	assertDraftOpenNoRPC(t, fx, testWorkspace, false)

	fx.sc.closeDraft()
	fx.sc.openDraft("")
	assertDraftOpenNoRPC(t, fx, testWorkspace, true)

	fx.sc.closeDraft()
	h := newFrameRunner(t)
	var box image.Rectangle
	h.frame(t, image.Pt(800, 600), func(gtx *layout.Context) {
		box = fx.sc.layoutMainEmptyStateDims(gtx, h.env)
	})
	if box.Empty() {
		t.Fatal("empty state rendered empty box")
	}
	if ref := fx.sc.grid.mainRef(); ref.Kind != KindSession || ref.ID != "" {
		t.Fatalf("main slot ref = %+v, want KindSession with empty ID", ref)
	}
}

func assertStartThenSendCalls(t *testing.T, calls []vendorCall, prompt string) {
	t.Helper()
	if len(calls) != 2 || calls[0].method != callStart || calls[1].method != callSend {
		t.Fatalf("calls = %+v, want [StartSession Send]", calls)
	}
	if calls[1].session != startedID || calls[1].text != prompt {
		t.Fatalf("send call = %+v, want session=%q prompt=%q", calls[1], startedID, prompt)
	}
	if calls[0].commandID == "" || calls[1].commandID == "" || calls[0].commandID == calls[1].commandID {
		t.Fatalf("command IDs = (%q, %q), want distinct non-empty IDs", calls[0].commandID, calls[1].commandID)
	}
}

func TestDraftFirstSendStartsSessionThenSendsPrompt(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.vendor = client.VendorClaude
	d.model = draftTestSonnetModel
	d.effort = testStartEffort
	d.rootSel = testRootWeb
	const prompt = "Explain this codebase"
	d.area.SetText(prompt)

	fx.c.submitDraft(fx.sc)
	if !d.starting {
		t.Fatal("submitDraft did not mark start in flight")
	}
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart || calls[0].workspace != testWorkspace ||
		calls[0].root != testRootWeb || calls[0].model != draftTestSonnetModel || calls[0].effort != testStartEffort {
		t.Fatalf("first RPC = %+v, want StartSession with chosen profile and root", calls)
	}

	startedSess := client.Session{
		ID: startedID, Vendor: client.VendorClaude, State: stateReady,
		WorkspaceID: testWorkspace, Model: draftTestSonnetModel, Effort: testStartEffort, RootName: testRootWeb,
	}
	fx.sc.applyPostResult(session.PostResult{
		Kind:           session.PostStart,
		Started:        startedID,
		StartedSession: startedSess,
	})
	if d.active || fx.sc.open != startedID {
		t.Fatalf("post-start active=%v open=%q, want active=false open=%q", d.active, fx.sc.open, startedID)
	}
	assertStartThenSendCalls(t, fx.awaitWrite(), prompt)
}

func assertDraftRefused(t *testing.T, err error, wantRefused bool, wantSubstr string) {
	t.Helper()
	const customModel, keepPrompt = "custom-model", "keep my prompt"
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	d := fx.c.draft
	d.model = customModel
	d.effort = testStartEffort
	d.area.SetText(keepPrompt)
	d.trackStart("refuse-start", &pendingDraftStart{
		draftGen: d.gen, prompt: keepPrompt, vendor: d.vendor, wsID: d.wsID, model: customModel, effort: testStartEffort,
	})
	fx.sc.applyPostResult(session.PostResult{Kind: session.PostStart, CommandID: "refuse-start", Err: err})
	if !d.active || d.starting {
		t.Fatalf("after refusal: active=%v starting=%v, want active=true starting=false", d.active, d.starting)
	}
	if d.area.Text() != keepPrompt || d.model != customModel || d.effort != testStartEffort {
		t.Fatalf("draft state lost on refusal: text=%q model=%q effort=%q", d.area.Text(), d.model, d.effort)
	}
	if d.refused != wantRefused {
		t.Fatalf("refused = %v, want %v (err=%q)", d.refused, wantRefused, d.lastErr)
	}
	if !strings.Contains(strings.ToLower(d.lastErr), strings.ToLower(wantSubstr)) {
		t.Fatalf("lastErr = %q, want substring %q", d.lastErr, wantSubstr)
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
			err:         capacityRefusal(t, &hostv1.ErrorDetail{Code: draftTestCapacityCode, RunningSessions: 8, SessionLimit: 8, SessionLimitScope: draftTestCapacityScope}),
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
			assertDraftRefused(t, tc.err, tc.wantRefused, tc.wantSubstr)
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
	if len(calls) != 1 || calls[0].method != callStart {
		t.Fatalf("calls = %+v, want exactly one StartSession", calls)
	}
}

func TestDraftDisabledVendorCannotBeChosen(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	fx.c.applyProbes([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, Login: client.AccountLoginLoggedOut, Capability: client.Capability{}},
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
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: false}},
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
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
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
			Model: draftTestSonnetModel, Effort: "low", RootName: testMainRoot,
			UpdatedAt: "2026-11-29T10:00:00Z",
		},
		{
			ID: "new-s", Vendor: client.VendorAGY, WorkspaceID: testWorkspace,
			Model: "gemini-3-pro", Effort: testStartEffort, RootName: testRootWeb,
			UpdatedAt: "2026-11-29T12:00:00Z",
		},
	}})

	fx.sc.closeDraft()
	fx.sc.openDraft(testWorkspace)
	if fx.c.draft.vendor != client.VendorAGY || fx.c.draft.model != "gemini-3-pro" ||
		fx.c.draft.effort != testStartEffort || fx.c.draft.rootSel != testRootWeb {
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
		{ID: "8", Vendor: client.VendorClaude, WorkspaceID: draftTestWS2, Model: "other-ws", UpdatedAt: "2026-11-29T08:00:00Z"},
		{ID: "9", Vendor: client.VendorCodex, WorkspaceID: testWorkspace, Model: draftTestGPT5Model, UpdatedAt: "2026-11-29T09:00:00Z"},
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
		WorkspaceID: testWorkspace, Model: draftTestOpusModel, Effort: testStartEffort, RootName: testRootWeb,
	}}})
	fx.sc.openSession("s-prof")

	chips := fx.c.sessionChipItems(fx.sc, session.Session{
		ID: "s-prof", Vendor: client.VendorClaude, State: stateReady,
		WorkspaceID: testWorkspace, Model: draftTestOpusModel, Effort: testStartEffort, RootName: testRootWeb,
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
	_ = kit.IconCPU
	_ = workspace.EventConfigChanged
	_ = key.NameReturn
	_ = connect.CodeInvalidArgument
}

func startDraftA(t *testing.T, prompt string) (*composerFixture, string) {
	t.Helper()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft(testWorkspace)
	fx.c.draft.area.SetText(prompt)
	fx.c.submitDraft(fx.sc)
	calls := fx.awaitWrite()
	if len(calls) != 1 || calls[0].method != callStart || calls[0].commandID == "" {
		t.Fatalf("start A calls = %+v, want one StartSession with command id", calls)
	}
	return fx, calls[0].commandID
}

func TestDraftStartSuccessWhileNewDraftOpenSendsToAAndKeepsB(t *testing.T) {
	t.Parallel()
	const (
		promptA = "first draft prompt"
		promptB = "draft B stays untouched"
	)
	fx, startAID := startDraftA(t, promptA)

	fx.sc.openDraft(draftTestWS2)
	fx.c.draft.area.SetText(promptB)

	fx.sc.applyPostResult(session.PostResult{
		Kind:      session.PostStart,
		CommandID: startAID,
		Started:   startedID,
		StartedSession: client.Session{
			ID: startedID, Vendor: client.VendorClaude, State: stateReady, WorkspaceID: testWorkspace,
		},
	})

	d := fx.c.draft
	if !d.active || d.wsID != draftTestWS2 || d.area.Text() != promptB {
		t.Fatalf("draft B = (active=%v ws=%q text=%q), want active ws2 with B's text", d.active, d.wsID, d.area.Text())
	}
	if fx.sc.open == startedID {
		t.Fatalf("open session switched to %q; draft B must not be promoted away", fx.sc.open)
	}
	assertStartThenSendCalls(t, fx.awaitWrite(), promptA)
}

func TestDraftStartSuccessAfterDraftClosedStillSendsPrompt(t *testing.T) {
	t.Parallel()
	const prompt = "send even after closing draft"
	fx, startID := startDraftA(t, prompt)

	fx.sc.closeDraft()
	if fx.c.draft.active {
		t.Fatal("draft still active after closeDraft")
	}

	fx.sc.applyPostResult(session.PostResult{
		Kind:      session.PostStart,
		CommandID: startID,
		Started:   startedID,
		StartedSession: client.Session{
			ID: startedID, Vendor: client.VendorClaude, State: stateReady, WorkspaceID: testWorkspace,
		},
	})

	if fx.c.draft.active {
		t.Fatal("closed draft became active unexpectedly")
	}
	if _, ok := fx.sc.sidebar.Lookup(startedID); !ok {
		t.Fatalf("started session %q was not added to sidebar", startedID)
	}
	assertStartThenSendCalls(t, fx.awaitWrite(), prompt)
}

func TestDraftStartFailureWhileNewDraftOpenShowsNoErrorInB(t *testing.T) {
	t.Parallel()
	const promptB = "draft B ignores A failure"
	fx, startAID := startDraftA(t, "doomed draft A")

	fx.sc.openDraft(draftTestWS2)
	fx.c.draft.area.SetText(promptB)

	fx.sc.applyPostResult(session.PostResult{
		Kind:      session.PostStart,
		CommandID: startAID,
		Err: capacityRefusal(t, &hostv1.ErrorDetail{
			Code: draftTestCapacityCode, RunningSessions: 8, SessionLimit: 8, SessionLimitScope: draftTestCapacityScope,
		}),
	})

	d := fx.c.draft
	if !d.active || d.area.Text() != promptB || d.lastErr != "" || d.refused {
		t.Fatalf("draft B polluted by A failure: active=%v text=%q err=%q refused=%v", d.active, d.area.Text(), d.lastErr, d.refused)
	}
}
