package app

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
)

const (
	testObsSite    = "acme.atlassian.net"
	testObsProject = "ENG"
	testObsBranch  = "feat/ENG-20-branch"
	testObsTurnID  = "turn-1"
	testObsPlanID  = "plan-1"
	testObsPlanRef = "sess-plan-1"
)

type observerTestFixture struct {
	hp      *HostProcess
	clk     *clock.Fake
	wsID    string
	repoDir string
	obs     *workItemsObserver
}

func newObserverTestFixture(t *testing.T) *observerTestFixture {
	t.Helper()
	ctx := t.Context()
	clk := clock.NewFake(time.Date(2026, 11, 29, 12, 0, 0, 0, time.UTC))
	fugueHome := filepath.Join(t.TempDir(), "Fugue")
	if err := os.MkdirAll(fugueHome, 0o700); err != nil {
		t.Fatal(err)
	}
	cfg := "[tasks]\nkey_prefix = \"PAY\"\n[workitems.jira]\nsites = [\"" + testObsSite + "\"]\nprojects = [\"" + testObsProject + "\"]\nfields = [\"Sprint\"]\n[[workitems.jira.mcp_tools]]\nmatch = \"mcp__*atlassian*__getJiraIssue\"\nkey_input = \"issueIdOrKey\"\n"
	if err := os.WriteFile(filepath.Join(fugueHome, "config.toml"), []byte(cfg), 0o600); err != nil {
		t.Fatal(err)
	}

	deps := testHostDeps(t, cheapvault.DataDir(t), clk, newScriptedTransport())
	deps.WorkspaceEnv = config.MapEnv{config.EnvFugueHome: fugueHome}
	hp, err := StartHost(ctx, deps)
	if err != nil {
		t.Fatalf("StartHost: %v", err)
	}
	closeAppStateHost(t, hp)
	cheapvault.Unlock(t, hp.Vault())

	ws, err := hp.rt.workspaces.Create(ctx, testAppStateOwner, "obs-ws")
	if err != nil {
		t.Fatalf("Create workspace: %v", err)
	}
	repoDir := t.TempDir()
	initFakeGitBranch(t, repoDir, testObsBranch)
	if _, err := hp.rt.workspaces.AddRoot(ctx, testAppStateOwner, ws.ID, teamTestRootName, repoDir, "rw", ws.ConfigHash); err != nil {
		t.Fatalf("AddRoot: %v", err)
	}
	obs, ok := hp.rt.transcripts.deps.WorkItemObserver.(*workItemsObserver)
	if !ok {
		t.Fatal("WorkItemObserver is not *workItemsObserver")
	}

	return &observerTestFixture{
		hp:      hp,
		clk:     clk,
		wsID:    ws.ID,
		repoDir: repoDir,
		obs:     obs,
	}
}

func initFakeGitBranch(t *testing.T, repoDir, branch string) {
	t.Helper()
	gitDir := filepath.Join(repoDir, ".git")
	if err := os.MkdirAll(gitDir, 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(gitDir, "HEAD"), []byte("ref: refs/heads/"+branch+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
}

func (f *observerTestFixture) seedSession(t *testing.T, sessionID string) {
	t.Helper()
	ctx := t.Context()
	if err := f.hp.vendorStore.CreateSession(ctx, &vendorstore.Session{
		ID:            sessionID,
		Vendor:        VendorClaude,
		AccountID:     vendorDefaultAccount,
		Role:          string(vendorstore.RoleLead),
		State:         vendorstore.StateReady,
		WorkspaceID:   f.wsID,
		WorkspaceRoot: teamTestRootName,
		Model:         "fake-model",
		Effort:        carryoverHigh,
	}); err != nil {
		t.Fatalf("CreateSession: %v", err)
	}
	if _, err := f.hp.vendorStore.Append(ctx, sessionID, 1, &vendorstore.Event{
		Type:       vendorstore.VendorTurnStarted,
		TurnID:     testObsTurnID,
		TurnOrigin: vendorstore.TurnOriginFugue,
		State:      vendorstore.StateRunning,
	}); err != nil {
		t.Fatalf("Append VendorTurnStarted: %v", err)
	}
}

func (f *observerTestFixture) drainObserver(t *testing.T) {
	t.Helper()
	if err := f.obs.Stop(); err != nil {
		t.Fatalf("observer Stop: %v", err)
	}
}

func TestTHE02ObserverSourcesManyToManyAndDismissed(t *testing.T) {
	t.Parallel()
	f := newObserverTestFixture(t)
	ctx := t.Context()

	localItem, err := f.hp.rt.workitems.CreateLocalItem(ctx, &workitems.CreateLocalInput{
		WorkspaceID: f.wsID, WorkspaceName: "obs-ws", KeyPrefixOverride: "PAY", Title: "Local",
	})
	if err != nil {
		t.Fatalf("CreateLocalItem: %v", err)
	}
	existingJira, _, err := f.hp.rt.workitems.GetOrCreateJiraItem(ctx, f.wsID, testObsSite, "ENG-30")
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem(ENG-30): %v", err)
	}
	if _, dErr := f.hp.rt.workitems.DismissLink(ctx, workitems.DismissInput{
		ItemID: existingJira.ItemID, TargetKind: workitems.TargetSession, TargetRef: expirySessionID,
	}); dErr != nil {
		t.Fatalf("DismissLink: %v", dErr)
	}

	f.seedSession(t, expirySessionID)
	f.seedSession(t, "sess-2")

	recordUserAndMCPObservations(t, f, localItem.BoardKey)
	recordSuggestedObservations(t, f)
	f.drainObserver(t)

	assertTHE02PromptAndBranchLinks(t, f, localItem.ItemID)
	assertTHE02MCPAndSuggestedLinks(t, f, existingJira.ItemID)
	assertDismissedMutationProbe(t, f, existingJira.ItemID)
}

func recordUserAndMCPObservations(t *testing.T, f *observerTestFixture, localKey string) {
	t.Helper()
	ctx := t.Context()
	tr := f.hp.rt.transcripts

	if err := tr.RecordItem(ctx, expirySessionID, 2, &transcript.Item{
		ID: "i1", SessionID: expirySessionID, TurnID: testObsTurnID, Kind: transcript.UserMessage, UpdatedAt: f.clk.Now(),
		Metadata: transcript.UserMessageMetadata{Origin: decidedByUser},
		Content: transcript.UserMessageContent{
			Text: "```\nENG-10\n``` https://" + testObsSite + "/browse/OPS-5 and " + localKey + " and ENG-30",
		},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(user_message): %v", err)
	}

	if err := tr.RecordItem(ctx, "sess-2", 2, &transcript.Item{
		ID: "i2", SessionID: "sess-2", TurnID: testObsTurnID, Kind: transcript.UserMessage, UpdatedAt: f.clk.Now(),
		Metadata: transcript.UserMessageMetadata{Origin: decidedByUser},
		Content:  transcript.UserMessageContent{Text: "Checking ENG-10"},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(sess-2 user_message): %v", err)
	}

	mcpOut := `{"key":"ENG-40","names":{"cf1":"Sprint"},"fields":{"summary":"MCP issue","status":{"name":"In Progress","statusCategory":{"key":"indeterminate"}},"cf1":"S1"}}`
	if err := tr.RecordItem(ctx, "sess-2", 3, &transcript.Item{
		ID: "i3", SessionID: "sess-2", TurnID: testObsTurnID, Kind: transcript.ToolCall, UpdatedAt: f.clk.Now(),
		Metadata: transcript.ToolCallMetadata{ToolName: "mcp__atlassian__getJiraIssue", Status: LoginSucceeded},
		Content:  transcript.ToolCallContent{Input: `{"issueIdOrKey":"ENG-40"}`, Output: mcpOut},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(mcp_read): %v", err)
	}
}

func recordSuggestedObservations(t *testing.T, f *observerTestFixture) {
	t.Helper()
	ctx := t.Context()
	tr := f.hp.rt.transcripts

	if _, _, err := f.hp.rt.workitems.GetOrCreateJiraItem(ctx, f.wsID, testObsSite, "ENG-50"); err != nil {
		t.Fatalf("seed ENG-50: %v", err)
	}
	if _, _, err := f.hp.rt.workitems.GetOrCreateJiraItem(ctx, f.wsID, testObsSite, "ENG-51"); err != nil {
		t.Fatalf("seed ENG-51: %v", err)
	}

	if err := tr.RecordItem(ctx, expirySessionID, 3, &transcript.Item{
		ID: "i4", SessionID: expirySessionID, TurnID: testObsTurnID, Kind: transcript.AssistantMessage, UpdatedAt: f.clk.Now(),
		Metadata: transcript.AssistantMessageMetadata{ModelID: "m1"},
		Content:  transcript.AssistantMessageContent{Text: "See ENG-50 and ENG-999"},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(assistant): %v", err)
	}

	if err := tr.RecordItem(ctx, expirySessionID, 4, &transcript.Item{
		ID: "i5", SessionID: expirySessionID, TurnID: testObsTurnID, Kind: transcript.Command, UpdatedAt: f.clk.Now(),
		Metadata: transcript.CommandMetadata{Source: amendArgVendor},
		Content:  transcript.CommandContent{Name: "open", Args: []string{"https://" + testObsSite + "/browse/ENG-51"}},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(command): %v", err)
	}
}

func mustFindSingleJira(t *testing.T, st *workitems.Store, key string) workitems.WorkItem {
	t.Helper()
	ctx := t.Context()
	matches, err := st.FindJiraByKey(ctx, key)
	if err != nil || len(matches) != 1 {
		t.Fatalf("FindJiraByKey(%s) = (%+v, %v), want 1", key, matches, err)
	}
	item, gErr := st.GetWorkItem(ctx, matches[0].ItemID)
	if gErr != nil {
		t.Fatalf("GetWorkItem(%s): %v", key, gErr)
	}
	return item
}

func assertTHE02PromptAndBranchLinks(t *testing.T, f *observerTestFixture, localID string) {
	t.Helper()
	st := f.hp.rt.workitems

	w10 := mustFindSingleJira(t, st, "ENG-10")
	if len(w10.Links) != 2 {
		t.Fatalf("ENG-10 links = %d, want 2", len(w10.Links))
	}

	wLocal, err := st.GetWorkItem(t.Context(), localID)
	if err != nil || !hasLink(wLocal.Links, workitems.TargetSession, expirySessionID, workitems.LinkSourcePrompt, workitems.LinkStateLinked) {
		t.Fatalf("local item missing prompt link: %+v (err=%v)", wLocal.Links, err)
	}

	w20 := mustFindSingleJira(t, st, "ENG-20")
	if !hasLink(w20.Links, workitems.TargetBranch, teamTestRootName+":"+testObsBranch, workitems.LinkSourceBranch, workitems.LinkStateLinked) ||
		!hasLink(w20.Links, workitems.TargetSession, expirySessionID, workitems.LinkSourceBranch, workitems.LinkStateLinked) {
		t.Fatalf("ENG-20 missing branch links: %+v", w20.Links)
	}
}

func assertTHE02MCPAndSuggestedLinks(t *testing.T, f *observerTestFixture, dismissedJiraID string) {
	t.Helper()
	ctx := t.Context()
	st := f.hp.rt.workitems

	w40 := mustFindSingleJira(t, st, "ENG-40")
	if !hasLink(w40.Links, workitems.TargetSession, "sess-2", workitems.LinkSourceMCPRead, workitems.LinkStateLinked) || w40.Snapshot == nil {
		t.Fatalf("ENG-40 missing mcp_read link or snapshot")
	}

	w50 := mustFindSingleJira(t, st, "ENG-50")
	if !hasLink(w50.Links, workitems.TargetSession, expirySessionID, workitems.LinkSourceMention, workitems.LinkStateSuggested) {
		t.Fatalf("ENG-50 missing suggested mention link: %+v", w50.Links)
	}
	w51 := mustFindSingleJira(t, st, "ENG-51")
	if !hasLink(w51.Links, workitems.TargetSession, expirySessionID, workitems.LinkSourceMention, workitems.LinkStateSuggested) {
		t.Fatalf("ENG-51 missing suggested command link: %+v", w51.Links)
	}
	m999, err := st.FindJiraByKey(ctx, "ENG-999")
	if err != nil || len(m999) != 0 {
		t.Fatalf("FindJiraByKey(ENG-999) = (%+v, %v), want 0", m999, err)
	}

	w30, err := st.GetWorkItem(ctx, dismissedJiraID)
	if err != nil || !hasLink(w30.Links, workitems.TargetSession, expirySessionID, workitems.LinkSourceManual, workitems.LinkStateDismissed) {
		t.Fatalf("ENG-30 did not stay dismissed: %+v (err=%v)", w30.Links, err)
	}
}

func assertDismissedMutationProbe(t *testing.T, f *observerTestFixture, dismissedJiraID string) {
	t.Helper()
	got, err := f.hp.rt.workitems.LinkItem(t.Context(), &workitems.LinkInput{
		ItemID:     dismissedJiraID,
		TargetKind: workitems.TargetSession,
		TargetRef:  expirySessionID,
		Source:     workitems.LinkSourcePrompt,
		State:      workitems.LinkStateLinked,
	})
	if err != nil {
		t.Fatalf("LinkItem mutation probe: %v", err)
	}
	if got.State != workitems.LinkStateDismissed {
		t.Fatalf("mutation probe failed: non-manual source overwrote dismissed link to %s", got.State)
	}
}

func hasLink(links []workitems.Link, kind workitems.LinkTargetKind, ref string, src workitems.LinkSource, st workitems.LinkState) bool {
	for i := range links {
		l := &links[i]
		if l.TargetKind == kind && l.TargetRef == ref && l.Source == src && l.State == st {
			return true
		}
	}
	return false
}

func TestObserverVaultLockedSkips(t *testing.T) {
	t.Parallel()
	f := newObserverTestFixture(t)
	ctx := t.Context()

	f.hp.Vault().Lock()
	f.obs.ObserveTranscriptItem("sess-locked", &transcript.Item{
		ID: "il", SessionID: "sess-locked", TurnID: testObsTurnID, Kind: transcript.UserMessage, UpdatedAt: f.clk.Now(),
		Metadata: transcript.UserMessageMetadata{Origin: decidedByUser},
		Content:  transcript.UserMessageContent{Text: "ENG-77"},
	})
	if len(f.obs.queue) != 0 {
		t.Fatalf("queued %d items while locked, want 0", len(f.obs.queue))
	}
	m, err := f.hp.rt.workitems.FindJiraByKey(ctx, "ENG-77")
	if err != nil || len(m) != 0 {
		t.Fatalf("FindJiraByKey(ENG-77) = (%+v, %v), want 0", m, err)
	}
}

func TestObserverWorkerOverflowAndWriteError(t *testing.T) {
	t.Parallel()
	f := newObserverTestFixture(t)
	ctx := t.Context()

	if err := f.obs.Stop(); err != nil {
		t.Fatalf("Stop: %v", err)
	}
	fullObs := &workItemsObserver{
		vault:  f.hp.Vault(),
		queue:  make(chan workItemObservation, 1),
		stopCh: make(chan struct{}),
	}
	item := &transcript.Item{
		ID: "ov-1", SessionID: "sess-ov", TurnID: "t1", Kind: transcript.UserMessage, UpdatedAt: f.clk.Now(),
		Metadata: transcript.UserMessageMetadata{Origin: decidedByUser},
		Content:  transcript.UserMessageContent{Text: "ENG-88"},
	}
	fullObs.ObserveTranscriptItem("sess-ov", item)
	fullObs.ObserveTranscriptItem("sess-ov", item)
	if fullObs.dropped.Load() != 1 {
		t.Fatalf("dropped = %d, want 1", fullObs.dropped.Load())
	}

	errObs := &workItemsObserver{
		store:       f.hp.rt.workitems,
		workspaces:  f.hp.rt.workspaces,
		vendorStore: f.hp.vendorStore,
		vault:       f.hp.Vault(),
		queue:       make(chan workItemObservation, 2),
		stopCh:      make(chan struct{}),
	}
	errObs.processObservation(ctx, &workItemObservation{sessionID: "missing-session", item: *item})
	if errObs.errors.Load() != 1 {
		t.Fatalf("errors = %d, want 1", errObs.errors.Load())
	}
}

func TestGetWorkItemSessionPlansUnlockedAndLocked(t *testing.T) {
	t.Parallel()
	f := newObserverTestFixture(t)
	ctx := t.Context()

	wiSvc, err := f.hp.Runtime().WorkitemsService()
	if err != nil {
		t.Fatalf("WorkitemsService: %v", err)
	}
	created, err := wiSvc.CreateLocalWorkItem(ctx, &CreateLocalWorkItemCommand{
		Principal: string(KindApp), CommandID: "cmd-plans-1", WorkspaceID: f.wsID, Title: "Plans item",
	})
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	f.seedSession(t, testObsPlanRef)
	if _, lErr := wiSvc.LinkWorkItem(ctx, &LinkWorkItemCommand{
		Principal: string(KindApp), ItemID: created.ItemID,
		TargetKind: workitems.TargetSession, TargetRef: testObsPlanRef,
	}); lErr != nil {
		t.Fatalf("LinkWorkItem: %v", lErr)
	}
	if rErr := f.hp.rt.transcripts.RecordItem(ctx, testObsPlanRef, 2, &transcript.Item{
		ID: testObsPlanID, SessionID: testObsPlanRef, TurnID: testObsTurnID, Kind: transcript.Plan,
		CreatedAt: f.clk.Now(), UpdatedAt: f.clk.Now(),
		Metadata: transcript.PlanMetadata{Steps: 3, Current: 2},
		Content:  transcript.PlanContent{Steps: []string{"Step 1", "Step 2", "Step 3"}},
	}, []byte("{}")); rErr != nil {
		t.Fatalf("RecordItem(plan): %v", rErr)
	}

	assertSessionPlansDetail(t, wiSvc, created.ItemID)

	f.hp.Vault().Lock()
	locked, err := wiSvc.GetWorkItem(ctx, string(KindApp), created.ItemID)
	if err != nil {
		t.Fatalf("GetWorkItem(locked): %v", err)
	}
	if len(locked.SessionPlans) != 0 {
		t.Fatalf("SessionPlans while locked = %d, want 0", len(locked.SessionPlans))
	}
}

func assertSessionPlansDetail(t *testing.T, wiSvc *WorkitemsService, itemID string) {
	t.Helper()
	detail, err := wiSvc.GetWorkItem(t.Context(), string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem(unlocked): %v", err)
	}
	if len(detail.SessionPlans) != 1 || detail.SessionPlans[0].SessionID != testObsPlanRef || detail.SessionPlans[0].ItemID != testObsPlanID {
		t.Fatalf("SessionPlans = %+v, want 1 plan", detail.SessionPlans)
	}
	steps := detail.SessionPlans[0].Steps
	if len(steps) != 3 || steps[0].Status != testStateDone || steps[1].Status != "in_progress" || steps[2].Status != "pending" {
		t.Fatalf("plan step statuses = %+v", steps)
	}
}
