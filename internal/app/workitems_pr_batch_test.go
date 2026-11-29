package app

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/workitems"
)

func writeCountingFakeGH(t *testing.T, body string) (binPath, logPath string) {
	t.Helper()
	logPath = filepath.Join(t.TempDir(), "gh-calls.log")
	binPath = writePRFakeGH(t, "printf '%s\\n' \"$*\" >> '"+logPath+"'\n"+body)
	return binPath, logPath
}

func readGHCalls(t *testing.T, logPath string) []string {
	t.Helper()
	raw, err := os.ReadFile(logPath) // #nosec G304 -- logPath is inside t.TempDir().
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		t.Fatalf("read gh call log: %v", err)
	}
	trimmed := strings.TrimSpace(string(raw))
	if trimmed == "" {
		return nil
	}
	return strings.Split(trimmed, "\n")
}

func countCallPrefix(calls []string, prefix string) int {
	n := 0
	for _, c := range calls {
		if strings.HasPrefix(c, prefix) {
			n++
		}
	}
	return n
}

func linkItemByKey(t *testing.T, f *prTestFixture, key string) string {
	t.Helper()
	lnk, err := f.wiSvc.LinkWorkItem(t.Context(), &LinkWorkItemCommand{
		Principal:   string(KindApp),
		WorkspaceID: f.wsID,
		Key:         key,
		TargetKind:  workitems.TargetSession,
		TargetRef:   "sess-" + key,
	})
	if err != nil {
		t.Fatalf("LinkWorkItem(%s): %v", key, err)
	}
	return lnk.ItemID
}

func TestTHE09PRBatchRootCallBudgetAnd60sRootCache(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin, logPath := writeCountingFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":10,"title":"ENG-10 first","url":"https://github.com/acme/r/pull/10","state":"OPEN","headRefName":"feat/ENG-10","updatedAt":"2026-11-29T10:00:00Z"},{"number":11,"title":"ENG-11 second","url":"https://github.com/acme/r/pull/11","state":"OPEN","headRefName":"feat/ENG-11","updatedAt":"2026-11-29T10:05:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	id1 := linkItemByKey(t, f, "ENG-10")
	id2 := linkItemByKey(t, f, "ENG-11")
	id3 := linkItemByKey(t, f, "ENG-12")
	id4 := linkItemByKey(t, f, "ENG-13")

	res, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1, id2, id3})
	if err != nil {
		t.Fatalf("RefreshWorkItems batch 1: %v", err)
	}
	if len(res.Scheduled) != 3 {
		t.Fatalf("Scheduled = %v, want 3 items", res.Scheduled)
	}
	awaitPREvent(t, f.sub, id1)
	awaitPREvent(t, f.sub, id2)
	waitForRefreshDone(t, f, id3, time.Time{})

	calls := readGHCalls(t, logPath)
	if authN := countCallPrefix(calls, "auth status"); authN != 1 {
		t.Fatalf("auth calls = %d, want 1 (calls=%v)", authN, calls)
	}
	if listN := countCallPrefix(calls, "pr list"); listN != 2 {
		t.Fatalf("pr list calls = %d, want 2 for 2 roots (calls=%v)", listN, calls)
	}

	// Second batch for a 4th item sharing the same 2 roots within 60s reuses root cache.
	f.clk.Advance(20 * time.Second)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id4}); rErr != nil {
		t.Fatalf("RefreshWorkItems batch 2: %v", rErr)
	}
	waitForRefreshDone(t, f, id4, time.Time{})

	callsAfter := readGHCalls(t, logPath)
	if len(callsAfter) != len(calls) {
		t.Fatalf("expected 0 new gh calls within 60s root cache, got %v -> %v", calls, callsAfter)
	}
}

func TestTHE09PRAuthCache5MinAndFailureThrottle(t *testing.T) {
	t.Parallel()
	t.Run("5m auth cache", func(t *testing.T) {
		t.Parallel()
		assertAuthCachedFor5Minutes(t)
	})
	t.Run("failed auth still throttles items 60s", func(t *testing.T) {
		t.Parallel()
		assertFailedAuthThrottlesBatch(t)
	})
}

func assertAuthCachedFor5Minutes(t *testing.T) {
	t.Helper()
	ctx := t.Context()
	bin, logPath := writeCountingFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*) printf '[]' ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	id1 := linkItemByKey(t, f, "ENG-21")

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	waitForRefreshDone(t, f, id1, time.Time{})

	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, id1)
	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1}); err != nil {
		t.Fatalf("refresh 2: %v", err)
	}
	waitForRefreshDone(t, f, id1, prevAt)
	if authN := countCallPrefix(readGHCalls(t, logPath), "auth status"); authN != 1 {
		t.Fatalf("auth calls after 61s = %d, want 1 (cached for 5m)", authN)
	}

	f.clk.Advance(5 * time.Minute)
	prevAt = currentPRFetchedAt(f, id1)
	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1}); err != nil {
		t.Fatalf("refresh 3: %v", err)
	}
	waitForRefreshDone(t, f, id1, prevAt)
	if authN := countCallPrefix(readGHCalls(t, logPath), "auth status"); authN != 2 {
		t.Fatalf("auth calls after 5m = %d, want 2", authN)
	}
}

func assertFailedAuthThrottlesBatch(t *testing.T) {
	t.Helper()
	ctx := t.Context()
	bin, logPath := writeCountingFakeGH(t, `
if [ "${1:-}" = "auth" ]; then
  sleep 5
fi
printf '[]'
`)
	f := startPRHostFixture(t, bin, 500*time.Millisecond)
	id1 := linkItemByKey(t, f, "ENG-22")

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	ref := f.wiSvc.getPRRefresher()
	testutil.Poll(t, "refresher stamps failed auth item", func() bool {
		ref.mu.RLock()
		_, busy := ref.inFlight[id1]
		_, stamped := ref.entries[id1]
		ref.mu.RUnlock()
		return !busy && stamped
	})

	res2, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{id1})
	if err != nil {
		t.Fatalf("refresh 2: %v", err)
	}
	if len(res2.Scheduled) != 0 || len(res2.SkippedFresh) != 1 || res2.SkippedFresh[0] != id1 {
		t.Fatalf("expected skipped_fresh after failed auth throttle, got %+v", res2)
	}
	if ref.timeouts.Load() != 1 {
		t.Fatalf("timeouts = %d, want 1", ref.timeouts.Load())
	}
	if authN := countCallPrefix(readGHCalls(t, logPath), "auth status"); authN != 1 {
		t.Fatalf("auth calls = %d, want 1", authN)
	}
}

func TestTHE09PRFuzzyTitleNotAttached(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":1,"title":"ENG 42 fuzzy space","url":"https://github.com/acme/r/pull/1","state":"OPEN","headRefName":"main","updatedAt":"2026-11-29T10:00:00Z"},{"number":2,"title":"ENG-420 longer number","url":"https://github.com/acme/r/pull/2","state":"OPEN","headRefName":"main","updatedAt":"2026-11-29T10:01:00Z"},{"number":3,"title":"ENG-42 exact match","url":"https://github.com/acme/r/pull/3","state":"OPEN","headRefName":"chore/exact","updatedAt":"2026-11-29T10:02:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	awaitPREvent(t, f.sub, itemID)

	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if len(detail.PullRequests) != 1 || detail.PullRequests[0].Number != 3 {
		t.Fatalf("expected only exact PR #3 attached, got %+v", detail.PullRequests)
	}
}

func TestTHE09PRLinkedBranchFallback(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin, logPath := writeCountingFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"ENG-42 primary","url":"https://github.com/acme/r/pull/128","state":"OPEN","headRefName":"feat/ENG-42-in-list","updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
  *"--head=feat/ENG-42-old"*)
    printf '[{"number":99,"title":"ENG-42 older branch","url":"https://github.com/acme/r/pull/99","state":"CLOSED","headRefName":"feat/ENG-42-old","updatedAt":"2026-11-28T10:00:00Z"}]'
    ;;
  *) printf '[]' ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)
	linkTestBranch(t, f, itemID, testPRRootOne+":feat/ENG-42-in-list")
	linkTestBranch(t, f, itemID, testPRRootOne+":feat/ENG-42-old")

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems: %v", err)
	}
	awaitPREvent(t, f.sub, itemID)

	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if len(detail.PullRequests) != 2 || detail.PullRequests[0].Number != 128 || detail.PullRequests[1].Number != 99 {
		t.Fatalf("PullRequests = %+v, want #128 and #99", detail.PullRequests)
	}
	calls := readGHCalls(t, logPath)
	headCalls := 0
	for _, c := range calls {
		if strings.Contains(c, "--head=") {
			headCalls++
			if !strings.Contains(c, "--head=feat/ENG-42-old") {
				t.Fatalf("unexpected --head fallback call: %q", c)
			}
		}
	}
	if headCalls != 1 {
		t.Fatalf("headCalls = %d, want 1 (only missing branch)", headCalls)
	}
}

func linkTestBranch(t *testing.T, f *prTestFixture, itemID, ref string) {
	t.Helper()
	if _, err := f.wiSvc.LinkWorkItem(t.Context(), &LinkWorkItemCommand{
		Principal:  string(KindApp),
		ItemID:     itemID,
		TargetKind: workitems.TargetBranch,
		TargetRef:  ref,
	}); err != nil {
		t.Fatalf("LinkWorkItem(%s): %v", ref, err)
	}
}

func TestTHE09GHEnvPassesGHVarsOnly(t *testing.T) {
	t.Parallel()
	hostEnv := []string{
		testPATHEnv,
		"HOME=/Users/test",
		"GH_CONFIG_DIR=/Users/test/.config/gh",
		"XDG_CONFIG_HOME=/Users/test/.config",
		"GH_HOST=github.example.com",
		"GH_TOKEN=gho_test_token",
		"GITHUB_TOKEN=ghp_test_token",
		"GH_ENTERPRISE_TOKEN=ghe_test_token",
		"ANTHROPIC_API_KEY=sk-ant-should-be-stripped",
		"AWS_SECRET_ACCESS_KEY=aws-should-be-stripped",
	}
	got := process.FilterEnv(hostEnv, workitems.GHEnvAllowlist(), nil, nil)
	want := []string{
		"GH_CONFIG_DIR=/Users/test/.config/gh",
		"GH_ENTERPRISE_TOKEN=ghe_test_token",
		"GH_HOST=github.example.com",
		"GH_TOKEN=gho_test_token",
		"GITHUB_TOKEN=ghp_test_token",
		"HOME=/Users/test",
		testPATHEnv,
		"TERM=dumb",
		"XDG_CONFIG_HOME=/Users/test/.config",
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("gh env mismatch (-want +got):\n%s", diff)
	}
}
