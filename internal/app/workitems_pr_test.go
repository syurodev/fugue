package app

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/workitems"
)

const (
	testPRSite    = "acme.atlassian.net"
	testPRRepo    = "acme/backend"
	testPRTitle   = "ENG-42: Fix webhook retries"
	testPRBranch  = "feat/ENG-42-retries"
	testPRKey     = "ENG-42"
	testPRNumber  = 128
	testPRURL     = "https://github.com/acme/backend/pull/128"
	testPRRootOne = "repo-one"
	testPRRootTwo = "repo-two"
)

type prTestFixture struct {
	hp    *HostProcess
	clk   *clock.Fake
	wsID  string
	wiSvc *WorkitemsService
	sub   *Subscription
}

func writePRFakeGH(t *testing.T, body string) string {
	t.Helper()
	binPath := filepath.Join(t.TempDir(), "gh")
	testutil.WriteExecutable(t, binPath, []byte("#!/bin/sh\nset -eu\n"+body))
	return binPath
}

func startPRHostFixture(t *testing.T, ghBinary string, ghTimeout time.Duration) *prTestFixture {
	t.Helper()
	ctx := t.Context()
	clk := clock.NewFake(time.Date(2026, 11, 29, 12, 0, 0, 0, time.UTC))
	fugueHome := writePRTestConfig(t)

	deps := testHostDeps(t, cheapvault.DataDir(t), clk, newScriptedTransport())
	deps.WorkspaceEnv = config.MapEnv{config.EnvFugueHome: fugueHome}
	deps.VendorHostEnv = append(os.Environ(), "HOME="+t.TempDir())
	deps.GHBinary = ghBinary
	deps.GHTimeout = ghTimeout

	hp, err := StartHost(ctx, deps)
	if err != nil {
		t.Fatalf("StartHost: %v", err)
	}
	closeAppStateHost(t, hp)
	cheapvault.Unlock(t, hp.Vault())

	wsID := setupPRWorkspaceRoots(t, hp)
	wiSvc, err := hp.Runtime().WorkitemsService()
	if err != nil {
		t.Fatalf("WorkitemsService: %v", err)
	}
	sub, err := hp.Runtime().Subscribe(ctx, SubscribeParams{Principal: string(KindApp), Topic: TopicWorkitems})
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	t.Cleanup(func() { sub.Close() })

	return &prTestFixture{hp: hp, clk: clk, wsID: wsID, wiSvc: wiSvc, sub: sub}
}

func writePRTestConfig(t *testing.T) string {
	t.Helper()
	fugueHome := filepath.Join(t.TempDir(), "Fugue")
	if err := os.MkdirAll(fugueHome, 0o700); err != nil {
		t.Fatal(err)
	}
	cfg := "[workitems.jira]\nsites = [\"" + testPRSite + "\"]\nprojects = [\"ENG\"]\n"
	if err := os.WriteFile(filepath.Join(fugueHome, "config.toml"), []byte(cfg), 0o600); err != nil {
		t.Fatal(err)
	}
	return fugueHome
}

func setupPRWorkspaceRoots(t *testing.T, hp *HostProcess) string {
	t.Helper()
	ctx := t.Context()
	ws, err := hp.rt.workspaces.Create(ctx, testAppStateOwner, "pr-ws")
	if err != nil {
		t.Fatalf("Create workspace: %v", err)
	}
	r1 := t.TempDir()
	r2 := t.TempDir()
	initFakeGitBranch(t, r1, testPRBranch)
	ws, err = hp.rt.workspaces.AddRoot(ctx, testAppStateOwner, ws.ID, testPRRootOne, r1, "rw", ws.ConfigHash)
	if err != nil {
		t.Fatalf("AddRoot 1: %v", err)
	}
	if _, addErr := hp.rt.workspaces.AddRoot(ctx, testAppStateOwner, ws.ID, testPRRootTwo, r2, "rw", ws.ConfigHash); addErr != nil {
		t.Fatalf("AddRoot 2: %v", addErr)
	}
	return ws.ID
}

func createJiraPRWorkItem(t *testing.T, f *prTestFixture) string {
	t.Helper()
	lnk, err := f.wiSvc.LinkWorkItem(t.Context(), &LinkWorkItemCommand{
		Principal:   string(KindApp),
		WorkspaceID: f.wsID,
		Key:         testPRKey,
		TargetKind:  workitems.TargetSession,
		TargetRef:   "sess-pr-1",
	})
	if err != nil {
		t.Fatalf("LinkWorkItem(%s): %v", testPRKey, err)
	}
	return lnk.ItemID
}

// awaitPREvent waits for the PR event of itemID and then for the refresher to
// finish that item. The refresher records the event before it clears the
// in-flight mark, so a test that triggers the next refresh right after the
// event would otherwise have it skipped as in flight and wait for an event that
// never comes.
func awaitPREvent(t *testing.T, f *prTestFixture, itemID string) Event {
	t.Helper()
	waitCtx, cancel := context.WithTimeout(t.Context(), testutil.HangTimeout)
	defer cancel()
	for {
		ev, ok := f.sub.Next(waitCtx)
		if !ok {
			t.Fatalf("workitems subscription closed or timed out waiting for %s", itemID)
		}
		if ev.Type == workitems.EventPRUpdated && ev.Key == itemID {
			waitForRefreshDone(t, f, itemID, time.Time{})
			return ev
		}
	}
}

func currentPRFetchedAt(f *prTestFixture, itemID string) time.Time {
	ref := f.wiSvc.getPRRefresher()
	ref.mu.RLock()
	ts := ref.entries[itemID].fetchedAt
	ref.mu.RUnlock()
	return ts
}

func waitForRefreshDone(t *testing.T, f *prTestFixture, itemID string, after time.Time) {
	t.Helper()
	ref := f.wiSvc.getPRRefresher()
	testutil.Poll(t, "refresh completes for "+itemID, func() bool {
		ref.mu.RLock()
		_, busy := ref.inFlight[itemID]
		entry, ok := ref.entries[itemID]
		ref.mu.RUnlock()
		return !busy && ok && entry.fetchedAt.After(after)
	})
}

func TestTHE09PRRefreshThrottleAndTopicEvent(t *testing.T) {
	t.Parallel()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"APPROVED","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	res, err := f.wiSvc.RefreshWorkItems(t.Context(), string(KindApp), []string{itemID, itemID})
	if err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	if len(res.Scheduled) != 1 || res.Scheduled[0] != itemID || len(res.SkippedFresh) != 0 {
		t.Fatalf("first RefreshWorkItems = %+v", res)
	}
	ev := awaitPREvent(t, f, itemID)
	assertPRTopicEvent(t, ev, itemID)
	assertPRDetailPopulated(t, f, itemID)
	assertPRThrottleWindow(t, f, itemID)
}

func assertPRTopicEvent(t *testing.T, ev Event, itemID string) {
	t.Helper()
	var wire workItemEventWire
	if err := json.Unmarshal(ev.Payload, &wire); err != nil {
		t.Fatalf("unmarshal event: %v", err)
	}
	if wire.Kind != workitems.EventPRUpdated || wire.ItemID != itemID {
		t.Fatalf("unexpected event wire: %+v", wire)
	}
}

func assertPRDetailPopulated(t *testing.T, f *prTestFixture, itemID string) {
	t.Helper()
	detail, err := f.wiSvc.GetWorkItem(t.Context(), string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if detail.PRReaderState != workitems.PRReaderStateOK || len(detail.PullRequests) != 1 {
		t.Fatalf("GetWorkItem PRs = %+v (state=%q)", detail.PullRequests, detail.PRReaderState)
	}
	pr := detail.PullRequests[0]
	if pr.Repo != testPRRepo || pr.Title != testPRTitle || pr.CombinedCI != workitems.CombinedCISuccess {
		t.Fatalf("unexpected PR: %+v", pr)
	}
}

func assertPRThrottleWindow(t *testing.T, f *prTestFixture, itemID string) {
	t.Helper()
	ctx := t.Context()
	f.clk.Advance(30 * time.Second)
	res2, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID})
	if err != nil {
		t.Fatalf("second RefreshWorkItems: %v", err)
	}
	if len(res2.Scheduled) != 0 || len(res2.SkippedFresh) != 1 || res2.SkippedFresh[0] != itemID {
		t.Fatalf("expected skipped_fresh within 60s, got %+v", res2)
	}

	f.clk.Advance(31 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	res3, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID})
	if err != nil {
		t.Fatalf("third RefreshWorkItems: %v", err)
	}
	if len(res3.Scheduled) != 1 || res3.Scheduled[0] != itemID {
		t.Fatalf("expected scheduled after 60s, got %+v", res3)
	}
	waitForRefreshDone(t, f, itemID, prevAt)
}

func TestTHE09PRLinkCreatedAndDismissedNotRelinked(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	awaitPREvent(t, f, itemID)

	wantRef := workitems.PRTargetRef(testPRRepo, testPRNumber)
	assertPRLinkState(t, f, itemID, wantRef, workitems.LinkSourcePR, workitems.LinkStateLinked)

	if _, dErr := f.wiSvc.DismissLink(ctx, string(KindApp), itemID, workitems.TargetPR, wantRef); dErr != nil {
		t.Fatalf("DismissLink: %v", dErr)
	}
	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("RefreshWorkItems after dismiss: %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)
	assertPRLinkState(t, f, itemID, wantRef, workitems.LinkSourceManual, workitems.LinkStateDismissed)
}

func assertPRLinkState(
	t *testing.T,
	f *prTestFixture,
	itemID, wantRef string,
	wantSource workitems.LinkSource,
	wantState workitems.LinkState,
) {
	t.Helper()
	detail, err := f.wiSvc.GetWorkItem(t.Context(), string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	for i := range detail.Links {
		lnk := &detail.Links[i]
		if lnk.TargetKind == workitems.TargetPR && lnk.TargetRef == wantRef {
			if lnk.Source != wantSource || lnk.State != wantState {
				t.Fatalf("PR link = %+v, want source=%q state=%q", *lnk, wantSource, wantState)
			}
			return
		}
	}
	t.Fatalf("PR link %q not found in %+v", wantRef, detail.Links)
}

func TestTHE09PRTitlesOmittedWhenVaultLocked(t *testing.T) {
	t.Parallel()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)
	f.hp.Vault().Lock()

	if _, err := f.wiSvc.RefreshWorkItems(t.Context(), string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	ev := awaitPREvent(t, f, itemID)
	if strings.Contains(string(ev.Payload), testPRTitle) {
		t.Fatalf("vault-locked PR event leaked title: %s", string(ev.Payload))
	}
	assertLockedPRTitlesOmitted(t, f, itemID)
}

func assertLockedPRTitlesOmitted(t *testing.T, f *prTestFixture, itemID string) {
	t.Helper()
	ctx := t.Context()
	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if !detail.VaultLocked || len(detail.PullRequests) != 1 || detail.PullRequests[0].Title != "" {
		t.Fatalf("expected PR title stripped while locked, got %+v", detail.PullRequests)
	}
	listed, err := f.wiSvc.ListWorkItems(ctx, string(KindApp), &workitems.ListFilter{WorkspaceID: f.wsID})
	if err != nil {
		t.Fatalf("ListWorkItems: %v", err)
	}
	if len(listed.Items) != 1 || len(listed.Items[0].PullRequests) != 1 || listed.Items[0].PullRequests[0].Title != "" {
		t.Fatalf("expected ListWorkItems PR title stripped while locked, got %+v", listed.Items)
	}
}

func TestTHE09PRRefreshMissingAndLoggedOutNoError(t *testing.T) {
	t.Parallel()
	t.Run("gh_missing", func(t *testing.T) {
		t.Parallel()
		assertPRRefreshGHMissing(t)
	})
	t.Run("gh_logged_out", func(t *testing.T) {
		t.Parallel()
		assertPRRefreshGHLoggedOut(t)
	})
}

func assertPRRefreshGHMissing(t *testing.T) {
	t.Helper()
	ctx := t.Context()
	f := startPRHostFixture(t, filepath.Join(t.TempDir(), "absent-gh"), 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)
	res, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID})
	if err != nil || res.PRReaderState != workitems.PRReaderStateGHMissing || res.PRReaderHint == "" {
		t.Fatalf("RefreshWorkItems = (%+v, %v), want gh_missing with hint", res, err)
	}
	listed, err := f.wiSvc.ListWorkItems(ctx, string(KindApp), &workitems.ListFilter{WorkspaceID: f.wsID})
	if err != nil || listed.PRReaderState != workitems.PRReaderStateGHMissing || listed.PRReaderHint == "" || len(listed.Items[0].PullRequests) != 0 {
		t.Fatalf("listed = (%+v, %v)", listed, err)
	}
}

func assertPRRefreshGHLoggedOut(t *testing.T) {
	t.Helper()
	ctx := t.Context()
	bin := writePRFakeGH(t, "if [ \"${1:-}\" = \"auth\" ]; then exit 1; fi\nexit 0\n")
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)
	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	awaitPREvent(t, f, itemID)
	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil || detail.PRReaderState != workitems.PRReaderStateGHLoggedOut || detail.PRReaderHint == "" || len(detail.PullRequests) != 0 {
		t.Fatalf("detail = (%+v, %v), want gh_logged_out with empty PRs and hint", detail, err)
	}
}

func TestTHE09PRRefreshTimeoutAndMalformedSkipsRoot(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin := writePRFakeGH(t, `
if [ "${1:-}" = "auth" ]; then
  exit 0
fi
case "$PWD" in
  *repo1*) sleep 5 ;;
  *repo2*)
    case "$*" in
      *"--limit=100"*)
        printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[],"updatedAt":"2026-11-29T10:00:00Z"}]'
        ;;
      *) printf '[]' ;;
    esac
    ;;
  *) printf '{bad-json' ;;
esac
`)
	f := startPRHostFixture(t, bin, 400*time.Millisecond)
	itemID := createJiraPRWorkItem(t, f)
	assignTimeoutMalformedAndGoodRoots(t, f, itemID)

	if _, refErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); refErr != nil {
		t.Fatalf("RefreshWorkItems: %v", refErr)
	}
	awaitPREvent(t, f, itemID)

	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if len(detail.PullRequests) != 1 || detail.PullRequests[0].Number != testPRNumber {
		t.Fatalf("expected PR from r-good despite other root failures, got %+v", detail.PullRequests)
	}
	ref := f.wiSvc.getPRRefresher()
	if ref.timeouts.Load() < 1 || ref.malformedOutputs.Load() < 1 {
		t.Fatalf("expected timeouts>=1 and malformed>=1, got timeouts=%d malformed=%d",
			ref.timeouts.Load(), ref.malformedOutputs.Load())
	}
}

func assignTimeoutMalformedAndGoodRoots(t *testing.T, f *prTestFixture, itemID string) {
	t.Helper()
	ctx := t.Context()
	base := t.TempDir()
	roots := []struct{ name, dir string }{
		{"r-timeout", filepath.Join(base, "repo1")},
		{"r-badjson", filepath.Join(base, "repo3")},
		{"r-good", filepath.Join(base, "repo2")},
	}
	ws, err := f.hp.rt.workspaces.domain.GetWorkspace(ctx, f.wsID)
	if err != nil {
		t.Fatal(err)
	}
	hash := ws.ConfigHash
	rootInputs := make([]WorkItemRootInput, 0, len(roots))
	for _, r := range roots {
		if mkErr := os.MkdirAll(r.dir, 0o750); mkErr != nil {
			t.Fatal(mkErr)
		}
		view, addErr := f.hp.rt.workspaces.AddRoot(ctx, testAppStateOwner, f.wsID, r.name, r.dir, "rw", hash)
		if addErr != nil {
			t.Fatal(addErr)
		}
		hash = view.ConfigHash
		rootInputs = append(rootInputs, WorkItemRootInput{RootName: r.name})
	}
	cur, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatal(err)
	}
	if _, setErr := f.wiSvc.SetWorkItemRoots(ctx, &SetWorkItemRootsCommand{
		Principal: string(KindApp), ItemID: itemID, ExpectedRevision: cur.Revision, Roots: rootInputs,
	}); setErr != nil {
		t.Fatalf("SetWorkItemRoots: %v", setErr)
	}
}
