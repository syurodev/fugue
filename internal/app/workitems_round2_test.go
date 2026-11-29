package app

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
)

func recordRedactedPlanFixture(t *testing.T, ctx context.Context, hp *HostProcess, clk *clock.Fake, knownSecret string) string {
	t.Helper()
	const sessRedactID = "sess-redact-1"
	if _, sErr := hp.rt.secretService.PutSecret(ctx, &PutSecretCommand{
		Principal: string(KindApp),
		CommandID: "cmd-sec-plan-1",
		ScopeKind: SecretScopeGlobal,
		Name:      "PLAN_TEST_SECRET",
		Value:     []byte(knownSecret),
	}); sErr != nil {
		t.Fatalf("PutSecret: %v", sErr)
	}
	ws, err := hp.rt.workspaces.Create(ctx, testAppStateOwner, "redact-ws")
	if err != nil {
		t.Fatalf("Create workspace: %v", err)
	}
	wiSvc, err := hp.Runtime().WorkitemsService()
	if err != nil {
		t.Fatalf("WorkitemsService: %v", err)
	}
	created, err := wiSvc.CreateLocalWorkItem(ctx, &CreateLocalWorkItemCommand{
		Principal: string(KindApp), CommandID: "cmd-redact-plan", WorkspaceID: ws.ID, Title: "Redact plan",
	})
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	if cErr := hp.vendorStore.CreateSession(ctx, &vendorstore.Session{
		ID: sessRedactID, Vendor: VendorClaude, AccountID: vendorDefaultAccount,
		Role: string(vendorstore.RoleLead), State: vendorstore.StateReady,
		WorkspaceID: ws.ID, WorkspaceRoot: teamTestRootName, Model: "m", Effort: carryoverHigh,
	}); cErr != nil {
		t.Fatalf("CreateSession: %v", cErr)
	}
	if _, aErr := hp.vendorStore.Append(ctx, sessRedactID, 1, &vendorstore.Event{
		Type: vendorstore.VendorTurnStarted, TurnID: testObsTurnID, TurnOrigin: vendorstore.TurnOriginFugue, State: vendorstore.StateRunning,
	}); aErr != nil {
		t.Fatalf("Append VendorTurnStarted: %v", aErr)
	}
	if _, lErr := wiSvc.LinkWorkItem(ctx, &LinkWorkItemCommand{
		Principal: string(KindApp), ItemID: created.ItemID,
		TargetKind: workitems.TargetSession, TargetRef: sessRedactID,
	}); lErr != nil {
		t.Fatalf("LinkWorkItem: %v", lErr)
	}
	if rErr := hp.rt.transcripts.RecordItem(ctx, sessRedactID, 2, &transcript.Item{
		ID: "plan-redact-1", SessionID: sessRedactID, TurnID: testObsTurnID, Kind: transcript.Plan,
		CreatedAt: clk.Now(), UpdatedAt: clk.Now(),
		Metadata: transcript.PlanMetadata{Steps: 1, Current: 1},
		Content:  transcript.PlanContent{Steps: []string{"Use " + knownSecret + " to deploy"}},
	}, []byte("{}")); rErr != nil {
		t.Fatalf("RecordItem(plan): %v", rErr)
	}
	return created.ItemID
}

func TestSessionPlansRedactedForKnownSecret(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	clk := clock.NewFake(time.Date(2026, 11, 29, 12, 0, 0, 0, time.UTC))
	const knownSecret = "SUPER_SECRET_TOKEN_XYZ"

	deps := testHostDeps(t, cheapvault.DataDir(t), clk, newScriptedTransport())
	hp, err := StartHost(ctx, deps)
	if err != nil {
		t.Fatalf("StartHost: %v", err)
	}
	closeAppStateHost(t, hp)
	cheapvault.Unlock(t, hp.Vault())

	itemID := recordRedactedPlanFixture(t, ctx, hp, clk, knownSecret)
	wiSvc, err := hp.Runtime().WorkitemsService()
	if err != nil {
		t.Fatalf("WorkitemsService: %v", err)
	}
	detail, err := wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if len(detail.SessionPlans) != 1 || len(detail.SessionPlans[0].Steps) != 1 {
		t.Fatalf("SessionPlans = %+v, want 1 plan with 1 step", detail.SessionPlans)
	}
	if strings.Contains(detail.SessionPlans[0].Steps[0].Text, knownSecret) {
		t.Fatal("raw secret leaked in GetWorkItem.session_plans")
	}
}

func TestSelectSessionRootSkipsWhenMissing(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	ws := &workspace.Workspace{
		Roots: []workspace.Root{{Name: teamTestRootName, Path: dir}},
	}
	if _, ok := selectSessionRoot(ws, "other-root", ""); ok {
		t.Fatal("selectSessionRoot fell back to Roots[0] for unknown root name")
	}
	if _, ok := selectSessionRoot(ws, "", t.TempDir()); ok {
		t.Fatal("selectSessionRoot matched unrelated cwd")
	}
	sub := filepath.Join(dir, "pkg", "sub")
	if err := os.MkdirAll(sub, 0o750); err != nil {
		t.Fatal(err)
	}
	if got, ok := selectSessionRoot(ws, "", sub); !ok || got.Name != teamTestRootName {
		t.Fatalf("selectSessionRoot(sub cwd) = (%+v, %v), want main", got, ok)
	}
}

func TestMCPReadSnapshotKeyMismatchIgnored(t *testing.T) {
	t.Parallel()
	f := newObserverTestFixture(t)
	ctx := t.Context()
	f.seedSession(t, "sess-mismatch")

	mismatchOut := `{"key":"ENG-99","fields":{"summary":"Wrong issue","status":{"name":"Done","statusCategory":{"key":"done"}}}}`
	if err := f.hp.rt.transcripts.RecordItem(ctx, "sess-mismatch", 2, &transcript.Item{
		ID: "i-mismatch", SessionID: "sess-mismatch", TurnID: testObsTurnID, Kind: transcript.ToolCall, UpdatedAt: f.clk.Now(),
		Metadata: transcript.ToolCallMetadata{ToolName: "mcp__atlassian__getJiraIssue", Status: LoginSucceeded},
		Content:  transcript.ToolCallContent{Input: `{"issueIdOrKey":"ENG-41"}`, Output: mismatchOut},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem: %v", err)
	}
	f.drainObserver(t)

	if f.obs.malformedSnapshots.Load() != 1 {
		t.Fatalf("malformedSnapshots = %d, want 1", f.obs.malformedSnapshots.Load())
	}
	w41 := mustFindSingleJira(t, f.hp.rt.workitems, "ENG-41")
	if w41.Snapshot != nil {
		t.Fatalf("ENG-41 received snapshot from mismatched output key: %+v", w41.Snapshot)
	}
	if m99, err := f.hp.rt.workitems.FindJiraByKey(ctx, "ENG-99"); err != nil || len(m99) != 0 {
		t.Fatalf("ENG-99 should not be created from mismatched output: (%+v, %v)", m99, err)
	}
}
