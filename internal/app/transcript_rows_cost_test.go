package app

// FUG-397: the cost of a rows refresh and the edges the indexed reads and the cache must keep right: the
// (item, revision) view cache, the footer of a page that ends in an open turn, the parents of nested items of
// any age, the head of a cut group, and the bounded completed pins.

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	costTurnOld   = "turn-old"
	costTurnNew   = "turn-new"
	costTaskOld   = "task-old"
	costSecret    = "sk-live-abcdef1234567890"
	costToolBody  = "the output"
	costTaskParty = "task-parent"
)

func assistantItem(id, text string) transcript.Item {
	return transcript.Item{
		ID: id, Kind: transcript.AssistantMessage, Metadata: transcript.AssistantMessageMetadata{ModelID: "m"},
		Content: transcript.AssistantMessageContent{Text: text},
	}
}

func nestedTool(id, task string) transcript.Item {
	item := toolItem(id)
	item.Metadata = transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsSucceeded, TaskID: task}
	return item
}

func subagentRunItem(id, task string) transcript.Item {
	return transcript.Item{
		ID: id, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsSucceeded, TaskID: task},
		Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind},
	}
}

// storedViewText reads the item through rowItems, the path the rows projection takes.
func storedViewText(t *testing.T, f *transcriptFixture) string {
	t.Helper()
	stored, err := f.store.StoredItemMeta(t.Context(), testSession, testItem)
	if err != nil {
		t.Fatal(err)
	}
	items, err := f.service.rowItems(t.Context(), testSession, []vendorstore.StoredItem{stored})
	if err != nil {
		t.Fatal(err)
	}
	return items[0].View.Text
}

func TestViewCacheServesAnUnchangedRevisionAndNeverAStaleOne(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	pending := pendingToolCall(testItem, "first")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &pending, nil); err != nil {
		t.Fatal(err)
	}
	if got := storedViewText(t, f); got != "first" {
		t.Fatalf("view text = %q", got)
	}
	if f.service.views.len() != 1 {
		t.Fatalf("the view of the read item is cached, have %d", f.service.views.len())
	}
	done := completeToolCall(&pending, "second")
	if err := f.service.UpdateItem(t.Context(), testSession, 3, &pending, done, nil); err != nil {
		t.Fatal(err)
	}
	if got := storedViewText(t, f); got != "second" {
		t.Fatalf("a new revision must not be served from the old view, got %q", got)
	}
}

func TestViewCacheIsBoundedByEntriesAndBytes(t *testing.T) {
	t.Parallel()
	cache := newViewCache()
	for i := range viewCacheEntries + 100 {
		cache.put(viewKey{session: "s", item: strconv.Itoa(i), revision: 1}, 0, 0, &TranscriptView{Text: "x"})
	}
	if cache.len() != viewCacheEntries {
		t.Fatalf("entries %d, want the cap %d", cache.len(), viewCacheEntries)
	}
	if _, _, hit := cache.get(viewKey{session: "s", item: "0", revision: 1}, 0); hit {
		t.Fatal("the least recently used view was kept")
	}
	big := newViewCache()
	for i := range 10 {
		big.put(viewKey{session: "s", item: strconv.Itoa(i), revision: 1}, 0, 0, &TranscriptView{Text: strings.Repeat("x", viewCacheBytes/4)})
	}
	if big.bytes > viewCacheBytes || big.len() > 4 {
		t.Fatalf("bytes %d entries %d exceed the byte cap", big.bytes, big.len())
	}
}

func TestViewCacheDropsViewsWhenTheRedactorChangesOrTheVaultLocks(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	item := pendingToolCall(testItem, "token "+costSecret+" end")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(storedViewText(t, f), "abcdef1234567890") {
		t.Fatal("the pattern detector masks this token before it is registered; the generation case needs an unmasked value")
	}
	f.service.AddEphemeralSecret(t.Context(), []byte(costSecret))
	if got := storedViewText(t, f); strings.Contains(got, "abcdef1234567890") {
		t.Fatalf("a secret added after the view was cached is still shown: %q", got)
	}
	f.vault.Lock()
	testutilSpinCacheEmpty(t, f)
}

func testutilSpinCacheEmpty(t *testing.T, f *transcriptFixture) {
	t.Helper()
	if f.service.views.len() != 0 {
		t.Fatalf("a locked vault leaves %d decrypted views in memory", f.service.views.len())
	}
}

func TestViewCacheRefusesAViewDecodedBeforeTheCacheWasCleared(t *testing.T) {
	t.Parallel()
	cache := newViewCache()
	key := viewKey{session: "s", item: "i", revision: 1}
	_, epoch, _ := cache.get(key, 0)
	cache.clear()
	cache.put(key, 0, epoch, &TranscriptView{Text: "decoded before the lock"})
	if cache.len() != 0 {
		t.Fatal("a view decoded before a clear was stored after it")
	}
}

// N5: a page that ends in a turn the next page goes on with has no footer for that turn.
func TestPageEndingInAnOpenTurnHasNoFooter(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, costTurnOld, true, []transcript.Item{
		userItem("u"), assistantItem("mid", "first part"), toolItem("t1"), assistantItem("end", "last part"),
	})
	appendTurnItems(t, f, costTurnNew, true, []transcript.Item{userItem("u2")})
	full := readTail(t, f, 0)
	read := func(cursor string) TranscriptRowsResult {
		result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{
			Session: testSession, Before: cursorBefore(t, sequenceOf(full.Items, cursor)), Limit: 10,
		})
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	footerOf := func(result *TranscriptRowsResult, id string) string {
		for i := range result.Rows {
			if result.Rows[i].ItemID == id {
				return result.Rows[i].Footer
			}
		}
		t.Fatalf("no row for %q in %v", id, rowKeys(result.Rows))
		return ""
	}
	mid := read("t1") // the cursor sits inside the turn
	if got := footerOf(&mid, "mid"); got != "" {
		t.Fatalf("the half turn before the cursor has no footer, got %q", got)
	}
	whole := read("u2") // the cursor sits at the next turn
	if got := footerOf(&whole, "end"); got == "" {
		t.Fatal("a finished turn keeps its footer")
	}
}

// N7: the parent of a nested item is found whatever its age and kind.
func TestKnownParentsFindRunsOlderThanTheNewestThousandAndTaskToolCalls(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	old := make([]transcript.Item, 0, 1102)
	old = append(old, subagentRunItem("old-run", costTaskOld), toolItem(costTaskParty))
	for i := range 1100 {
		old = append(old, subagentRunItem(fmt.Sprintf("filler-%d", i), fmt.Sprintf("task-filler-%d", i)))
	}
	appendTurnItems(t, f, costTurnOld, true, old)
	appendTurnItems(t, f, costTurnNew, true, []transcript.Item{
		userItem("u2"), nestedTool("child-a", costTaskOld), nestedTool("child-b", costTaskParty),
	})
	full := readTail(t, f, 0)
	tail := readTail(t, f, sequenceOf(full.Items, "u2"))
	if want := []string{"u2"}; !slices.Equal(rowKeys(tail.Rows), want) {
		t.Fatalf("children of parents outside the window are not rows: %v, want %v", rowKeys(tail.Rows), want)
	}
}

// N8: the head of a cut group follows the builder's rules, so a child whose parent lies elsewhere is no head.
func TestACutGroupIsKeyedByItsTrueHeadWhenChildrenOpenTheTurn(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, costTurnOld, true, []transcript.Item{userItem("u0"), subagentRunItem("old-run", costTaskOld)})
	tools := make([]transcript.Item, 0, rowsWindowCap+7)
	tools = append(tools, userItem("u"), nestedTool("child-first", costTaskOld))
	for i := range rowsWindowCap + 5 {
		tools = append(tools, toolItem(fmt.Sprintf("big-tool-%d", i)))
	}
	appendTurnItems(t, f, costTurnNew, true, tools)
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Limit: 10})
	if err != nil {
		t.Fatal(err)
	}
	if !result.PartialTurn {
		t.Fatal("the turn is longer than the cap and is cut")
	}
	if got := result.Rows[0].Key; got != "work:big-tool-0" {
		t.Fatalf("the group is keyed by its first drawn item, not by a child of another run: %q", got)
	}
}

// N9: the pins of completed items are bounded, and the newest ones keep refusing stale views.
func TestCompletedPinsAreBoundedAndKeepTheNewest(t *testing.T) {
	t.Parallel()
	st := newSessionTopics()
	total := 3*completedPinCap + 7
	for i := range total {
		st.pin(fmt.Sprintf("item-%d", i), uint64(i+1))
	}
	st.pin("item-"+strconv.Itoa(total-1), uint64(total+10)) // a repeated pin moves the revision, not the count
	if len(st.completed) > 2*completedPinCap || len(st.pinned) != len(st.completed) {
		t.Fatalf("pins %d list %d, want at most %d and equal", len(st.completed), len(st.pinned), 2*completedPinCap)
	}
	if st.completed["item-"+strconv.Itoa(total-1)] != uint64(total+10) {
		t.Fatal("the newest pin was lost or kept its old revision")
	}
	if _, kept := st.completed["item-0"]; kept {
		t.Fatal("the oldest pin was never pruned")
	}
}

func TestCompleteDeltaPrunesThroughTheService(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	for i := range 2*completedPinCap + 3 {
		f.service.completeDelta(testSession, fmt.Sprintf("i-%d", i), 1)
	}
	st := f.service.sessions[testSession]
	st.mu.Lock()
	defer st.mu.Unlock()
	if len(st.completed) > 2*completedPinCap {
		t.Fatalf("pins %d exceed the bound", len(st.completed))
	}
}

func TestSubagentRunReadsOnlyItsOwnItemsAndFindsOlderRuns(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, costTurnOld, true, []transcript.Item{
		subagentRunItem("run-a", "task-a"), nestedTool("a-step", "task-a"),
		subagentRunItem("run-b", "task-b"), nestedTool("b-step", "task-b"),
	})
	run, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: "run-a"})
	if err != nil {
		t.Fatal(err)
	}
	ids := make([]string, len(run.Items))
	for i := range run.Items {
		ids[i] = run.Items[i].ID
	}
	if !slices.Contains(ids, "a-step") || slices.Contains(ids, "b-step") {
		t.Fatalf("the run's transcript holds its own steps only: %v", ids)
	}
	if _, err = f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: "a-step"}); err == nil {
		t.Fatal("an item that is not a run is not found")
	}
	view, err := f.service.TranscriptSubagentsFor(t.Context(), string(KindApp), testSession, 0)
	if err != nil {
		t.Fatal(err)
	}
	if len(view.Runs) != 2 {
		t.Fatalf("both runs are listed, got %d", len(view.Runs))
	}
}

// L1: a window the cap cuts exactly at the start of a turn is not a partial turn.
func TestACapCutAtATurnBoundaryIsNotPartial(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 2}, {"b", rowsWindowCap - 2}}) // turn b holds exactly rowsWindowCap items
	stored, err := f.store.StoredItemMeta(t.Context(), testSession, "a-tool-0")
	if err != nil {
		t.Fatal(err)
	}
	from := seqOf(stored.Sequence)
	result := readTail(t, f, from)
	if result.PartialTurn || !result.HasMore || result.StartSequence != sequenceOf(result.Items, "b-user") {
		t.Fatalf("partial %v more %v start %d", result.PartialTurn, result.HasMore, result.StartSequence)
	}
}

// L2: pinning an id again makes it the newest pin.
func TestARepeatedPinMovesToTheEndOfThePruningOrder(t *testing.T) {
	t.Parallel()
	st := newSessionTopics()
	st.pin("first", 1)
	for i := range 2*completedPinCap - 1 {
		st.pin(strconv.Itoa(i), 1)
	}
	st.pin("first", 2) // without the move it would be the oldest of the pruned half
	for i := range 100 {
		st.pin("later-"+strconv.Itoa(i), 1)
	}
	if st.completed["first"] != 2 {
		t.Fatal("a repeated pin was pruned as if it were the oldest")
	}
	if len(st.pinned) != len(st.completed) {
		t.Fatalf("list %d pins %d", len(st.pinned), len(st.completed))
	}
}

// M2: a run with more children than the cap reads the newest ones and says older ones were left out.
func TestSubagentRunWithMoreChildrenThanTheCapIsBounded(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	items := make([]transcript.Item, 0, rowsWindowCap+6)
	items = append(items, subagentRunItem("big-run", "task-big"))
	for i := range rowsWindowCap + 5 {
		items = append(items, nestedTool("step-"+strconv.Itoa(i), "task-big"))
	}
	appendTurnItems(t, f, costTurnOld, true, items)
	run, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: "big-run"})
	if err != nil {
		t.Fatal(err)
	}
	if !run.HasMore || len(run.Items) > rowsWindowCap+1 {
		t.Fatalf("more %v items %d", run.HasMore, len(run.Items))
	}
	if sequenceOf(run.Items, "step-0") != 0 || sequenceOf(run.Items, "step-"+strconv.Itoa(rowsWindowCap+4)) == 0 {
		t.Fatal("the newest children are kept, the oldest left out")
	}
}
