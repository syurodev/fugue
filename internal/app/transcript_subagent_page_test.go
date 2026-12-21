package app

// FUG-548: the paging of a run's transcript, its bounds, and the locked vault on both subagent reads.

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
)

const (
	pageRun    = "page-run"
	pageTask   = "task-page"
	pageReport = "the final report of the page run"
	pagePrompt = "the prompt of the page run"
)

// pagedRun records a succeeded run with a prompt, a report and n nested steps, oldest first.
func pagedRun(t *testing.T, f *transcriptFixture, n int) {
	t.Helper()
	run := subagentRunItem(pageRun, pageTask)
	run.Content = transcript.SubagentContent{Name: rowsExplore, Description: pagePrompt, Result: pageReport}
	items := make([]transcript.Item, 0, n+1)
	items = append(items, run)
	for i := range n {
		items = append(items, nestedTool("page-step-"+strconv.Itoa(i), pageTask))
	}
	appendTurnItems(t, f, costTurnOld, true, items)
}

func subagentPage(t *testing.T, f *transcriptFixture, before int64, limit int) TranscriptRowsResult {
	t.Helper()
	result, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{
		Session: testSession, Run: pageRun, Before: before, Limit: limit,
	})
	if err != nil {
		t.Fatal(err)
	}
	return result
}

func hasRowKey(rows []transcript.Row, prefix string) bool {
	return slices.ContainsFunc(rows, func(r transcript.Row) bool { return strings.HasPrefix(r.Key, prefix) })
}

func TestSubagentRowsPageFromTheNewestChildrenToThePrompt(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	pagedRun(t, f, 5)
	if whole := subagentPage(t, f, 0, 0); whole.HasMore || whole.NextBefore != 0 || !hasRowKey(whole.Rows, "prompt:") || !hasRowKey(whole.Rows, "report:") {
		t.Fatalf("the default read is the whole run: %+v", whole.Rows)
	}
	newest := checkNewestPage(t, f)
	middle := checkMiddlePage(t, f, newest.NextBefore)
	checkOldestPage(t, f, middle.NextBefore)
}

func checkNewestPage(t *testing.T, f *transcriptFixture) TranscriptRowsResult {
	t.Helper()
	newest := subagentPage(t, f, 0, 2)
	if !newest.HasMore || newest.NextBefore == 0 || hasRowKey(newest.Rows, "prompt:") || !hasRowKey(newest.Rows, "report:") {
		t.Fatalf("the newest page has the report, not the prompt: more %v rows %v", newest.HasMore, rowKeys(newest.Rows))
	}
	if sequenceOf(newest.Items, "page-step-4") == 0 || sequenceOf(newest.Items, "page-step-3") == 0 || sequenceOf(newest.Items, "page-step-2") != 0 {
		t.Fatalf("the newest two children: %v", itemIDs(newest.Items))
	}
	if want := sequenceOf(newest.Items, "page-step-3"); seqOf(newest.NextBefore) != want {
		t.Fatalf("cursor %d is not the oldest child of the page (%d)", newest.NextBefore, want)
	}
	return newest
}

func checkMiddlePage(t *testing.T, f *transcriptFixture, before int64) TranscriptRowsResult {
	t.Helper()
	middle := subagentPage(t, f, before, 2)
	if !middle.HasMore || hasRowKey(middle.Rows, "prompt:") || hasRowKey(middle.Rows, "report:") || hasRowKey(middle.Rows, "live:") {
		t.Fatalf("a middle page has neither end: %v", rowKeys(middle.Rows))
	}
	if sequenceOf(middle.Items, "page-step-2") == 0 || sequenceOf(middle.Items, "page-step-1") == 0 || sequenceOf(middle.Items, "page-step-3") != 0 {
		t.Fatalf("the two children below the cursor: %v", itemIDs(middle.Items))
	}
	return middle
}

func checkOldestPage(t *testing.T, f *transcriptFixture, before int64) {
	t.Helper()
	oldest := subagentPage(t, f, before, 2)
	if oldest.HasMore || oldest.NextBefore != 0 || !hasRowKey(oldest.Rows, "prompt:") || hasRowKey(oldest.Rows, "report:") {
		t.Fatalf("the oldest page has the prompt and says nothing is left: more %v rows %v", oldest.HasMore, rowKeys(oldest.Rows))
	}
	if sequenceOf(oldest.Items, "page-step-0") == 0 {
		t.Fatalf("the oldest child: %v", itemIDs(oldest.Items))
	}
}

func itemIDs(items []TranscriptRowItem) []string {
	ids := make([]string, len(items))
	for i := range items {
		ids[i] = items[i].ID
	}
	return ids
}

func TestSubagentRowsPageRefusesNegativeCursorsAndCutsALargeLimit(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	pagedRun(t, f, 3)
	for _, p := range []TranscriptSubagentRowsParams{{Session: testSession, Run: pageRun, Before: -1}, {Session: testSession, Run: pageRun, Limit: -1}} {
		if _, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &p); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("%+v: %v", p, err)
		}
	}
	// A limit above the cap reads the cap, which holds the whole small run.
	if got := subagentPage(t, f, 0, 10*rowsWindowCap); got.HasMore {
		t.Fatal("a limit above the cap is cut to it")
	}
}

// A locked or unknown vault shows no protected text on either subagent read: prompt, report and step text are
// withheld, with the vault warm before it locks so the view cache is part of the proof.
func TestLockedVaultWithholdsSubagentContentOnBothReads(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	pagedRun(t, f, 2)
	step := nestedTool("page-secret-step", pageTask)
	step.Content = transcript.ToolCallContent{Title: "step title secret", Input: `{"command":"step command secret"}`, Output: "step output secret"}
	appendTurnItems(t, f, costTurnNew, true, []transcript.Item{step})
	subagentPage(t, f, 0, 0) // warm the cache: a lock must still hide it
	if _, err := f.service.TranscriptSubagentsFor(t.Context(), string(KindApp), testSession, 0); err != nil {
		t.Fatal(err)
	}
	f.vault.Lock()

	secrets := []string{pagePrompt, pageReport, "step title secret", "step command secret", "step output secret"}
	rows, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: pageRun})
	if err == nil {
		assertNoLeak(t, "rows", fmt.Sprintf("%+v", rows), secrets)
	}
	view, err := f.service.TranscriptSubagentsFor(t.Context(), string(KindApp), testSession, 0)
	if err == nil {
		assertNoLeak(t, "runs", fmt.Sprintf("%+v", view), secrets)
	}
}

func assertNoLeak(t *testing.T, name, dump string, secrets []string) {
	t.Helper()
	for _, text := range secrets {
		if strings.Contains(dump, text) {
			t.Errorf("%s shows protected text %d while the vault is locked", name, len(text))
		}
	}
}
