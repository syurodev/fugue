package app

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/workitems"
)

func TestTHE09PRUpdatedEmitsOnlyOnChange(t *testing.T) {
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
	awaitPREvent(t, f, itemID)

	changes1, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince 1: %v", err)
	}
	if got := countJournalKind(changes1, workitems.EventPRUpdated); got != 1 {
		t.Fatalf("work_item_pr_updated after first fetch = %d, want 1", got)
	}

	f.clk.Advance(61 * time.Second)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 2: %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)

	changes2, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince 2: %v", err)
	}
	if got := countJournalKind(changes2, workitems.EventPRUpdated); got != 1 {
		t.Fatalf("work_item_pr_updated after unchanged refresh = %d, want 1", got)
	}
}

func TestTHE09PRUpdatedEmitsOnCombinedCIChange(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	phaseFile := filepath.Join(t.TempDir(), "ci-phase")
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *"--limit=100"*)
    if [ ! -f '`+phaseFile+`' ]; then
      printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[{"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":""}],"updatedAt":"2026-11-29T10:00:00Z"}]'
    else
      printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}],"updatedAt":"2026-11-29T10:00:00Z"}]'
    fi
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	awaitPREvent(t, f, itemID)

	if writeErr := os.WriteFile(phaseFile, []byte("done"), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	f.clk.Advance(61 * time.Second)
	res, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID})
	if rErr != nil {
		t.Fatalf("refresh 2: %v", rErr)
	}
	if len(res.Scheduled) != 1 {
		t.Fatalf("refresh 2 not scheduled: %+v", res)
	}
	awaitPREvent(t, f, itemID)

	changes, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince: %v", err)
	}
	if got := countJournalKind(changes, workitems.EventPRUpdated); got != 2 {
		t.Fatalf("work_item_pr_updated count = %d, want 2 after CI transition", got)
	}
}

func TestTHE09PRUpdatedLogoutClearsAndEmitsOnce(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	logoutFlag := filepath.Join(t.TempDir(), "logged-out")
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*)
    if [ -f '`+logoutFlag+`' ]; then
      exit 1
    fi
    exit 0
    ;;
  *"--limit=100"*)
    printf '[{"number":128,"title":"`+testPRTitle+`","url":"`+testPRURL+`","state":"OPEN","isDraft":false,"headRefName":"`+testPRBranch+`","reviewDecision":"","statusCheckRollup":[],"updatedAt":"2026-11-29T10:00:00Z"}]'
    ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	awaitPREvent(t, f, itemID)

	if writeErr := os.WriteFile(logoutFlag, []byte("1"), 0o600); writeErr != nil {
		t.Fatal(writeErr)
	}
	f.clk.Advance(6 * time.Minute)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 2 (logout): %v", rErr)
	}
	awaitPREvent(t, f, itemID)

	detail, err := f.wiSvc.GetWorkItem(ctx, string(KindApp), itemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if detail.PRReaderState != workitems.PRReaderStateGHLoggedOut || len(detail.PullRequests) != 0 {
		t.Fatalf("expected logged out with empty PRs, got state=%q prs=%+v", detail.PRReaderState, detail.PullRequests)
	}

	f.clk.Advance(6 * time.Minute)
	prevAt := currentPRFetchedAt(f, itemID)
	if _, rErr := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); rErr != nil {
		t.Fatalf("refresh 3 (still logged out): %v", rErr)
	}
	waitForRefreshDone(t, f, itemID, prevAt)

	changes, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince: %v", err)
	}
	if got := countJournalKind(changes, workitems.EventPRUpdated); got != 2 {
		t.Fatalf("work_item_pr_updated count = %d, want 2 (initial + logout clear)", got)
	}
}

func TestTHE09PRUpdatedEmptyFirstRefreshEmitsNothing(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	bin := writePRFakeGH(t, `
case "$*" in
  *"auth status"*) exit 0 ;;
  *) printf '[]' ;;
esac
`)
	f := startPRHostFixture(t, bin, 5*time.Second)
	itemID := createJiraPRWorkItem(t, f)

	if _, err := f.wiSvc.RefreshWorkItems(ctx, string(KindApp), []string{itemID}); err != nil {
		t.Fatalf("refresh 1: %v", err)
	}
	waitForRefreshDone(t, f, itemID, time.Time{})

	changes, err := f.hp.rt.workitems.ChangesSince(ctx, 0)
	if err != nil {
		t.Fatalf("ChangesSince: %v", err)
	}
	if got := countJournalKind(changes, workitems.EventPRUpdated); got != 0 {
		t.Fatalf("work_item_pr_updated on empty first refresh = %d, want 0", got)
	}
}
