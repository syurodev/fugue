package app

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/workitems"
)

func TestTHE09PRUnchangedFetchEmitsNoLinkEvents(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	waitForRefreshDone(t, f, itemID, time.Time{})

	changesAfterFirst, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince 1: %v", err)
	}
	linkedFirst := countJournalKind(changesAfterFirst, workitems.EventLinked)

	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 2: %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)

	changesAfterSecond, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince 2: %v", err)
	}
	if linkedSecond := countJournalKind(changesAfterSecond, workitems.EventLinked); linkedSecond != linkedFirst {
		t.Fatalf("work_item_linked count grew from %d to %d on unchanged PR fetch", linkedFirst, linkedSecond)
	}
}

func countJournalKind(changes []workitems.Change, kind string) int {
	n := 0
	for i := range changes {
		if changes[i].Kind == kind {
			n++
		}
	}
	return n
}

func TestTHE09PRTitleChangeObservedAndLinked(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	stateFile := filepath.Join(t.TempDir(), "phase")
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    if [ ! -f '`+stateFile+`' ]; then
      printf '[{"number":50,"title":"chore: unrelated","url":"https://github.com/acme/backend/pull/50","state":"OPEN","headRefName":"chore/misc","updatedAt":"2026-11-29T10:00:00Z"}]'
    else
      printf '[{"number":50,"title":"ENG-42: now linked","url":"https://github.com/acme/backend/pull/50","state":"OPEN","headRefName":"chore/misc","updatedAt":"2026-11-29T10:05:00Z"}]'
    fi
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	waitForRefreshDone(t, f, itemID, time.Time{})
	d1, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem 1: %v", err)
	}
	if len(d1.PullRequests) != 0 {
		t.Fatalf("expected 0 PRs before title gained key, got %+v", d1.PullRequests)
	}

	if writeErr := os.WriteFile(stateFile, []byte("2"), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 2: %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)

	assertPRLinkState(t, f, itemID, "acme/backend#50", workitems.LinkSourcePR, workitems.LinkStateLinked)
}

func TestTHE09PRHeadFallbackCached10Min(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin, logPath := writeCountingFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *) printf '[]' ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)
	linkTestBranch(t, f, itemID, testPRRootOne+":feat/ENG-42-missing")

	for _, advance := range []time.Duration{0, 61 * time.Second, 4 * time.Minute, 4 * time.Minute} {
		if advance > 0 {
			f.clk.Advance(advance)
		}
		prevAt := currentPRFetchedAt(f, itemID)
		if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
			t.Fatalf("RefreshWorkItems(+%v): %v", advance, err)
		}
		waitForRefreshDone(t, f, itemID, prevAt)
	}
	if headN := countHeadCalls(readGHCalls(t, logPath)); headN != 1 {
		t.Fatalf("--head fallback calls within 10m = %d, want 1", headN)
	}

	f.clk.Advance(2 * time.Minute)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("RefreshWorkItems after 10m: %v", err)
	}
	waitForRefreshDone(t, f, itemID, prevAt)
	if headN := countHeadCalls(readGHCalls(t, logPath)); headN != 2 {
		t.Fatalf("--head fallback calls after 10m = %d, want 2", headN)
	}
}

func countHeadCalls(calls []string) int {
	n := 0
	for _, c := range calls {
		if strings.Contains(c, "--head=") {
			n++
		}
	}
	return n
}

func TestTHE09PRRootTimeoutKeepsPreviousPRs(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	timeoutFlag := filepath.Join(t.TempDir(), "do-timeout")
	bin := writePRFakeGH(t, `
if [ "${1:-}" = "auth" ]; then
  exit 0
fi
if [ -f '`+timeoutFlag+`' ]; then
  sleep 5
fi
printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]'
`)
	f := startPRHostFixture(t, bin, 800*time.Millisecond)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	waitForRefreshDone(t, f, itemID, time.Time{})
	assertPRDetailPopulated(t, f, itemID)

	if writeErr := os.WriteFile(timeoutFlag, []byte("1"), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 2: %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)

	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem after timeout: %v", err)
	}
	if len(detail.PullRequests) != 1 || detail.PullRequests[0].Number != testPRNumber {
		t.Fatalf("expected previous PR #128 preserved on transient root timeout, got %+v", detail.PullRequests)
	}
}
