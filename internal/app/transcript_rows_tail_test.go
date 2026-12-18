package app

// The tail contract of the rows projection (FUG-394): a client holds rows, asks for the tail again and
// replaces everything from the window's start_sequence, so no stale or duplicate row can stay.

import (
	"encoding/json"
	"slices"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	tailTurn1   = "turn-one"
	tailTurn2   = "turn-two"
	tailThought = "thought"
	tailHookA   = "hook-a"
	tailHookB   = "hook-b"
	tailLive    = "live-answer"
	tailToolA   = "tool-a"
	tailToolB   = "tool-b"
)

// appendTurnItems stores items in one batch after the session's last sequence; a new turn starts first.
func appendTurnItems(t *testing.T, f *transcriptFixture, turn string, newTurn bool, items []transcript.Item) {
	t.Helper()
	snap, err := f.store.Snapshot(t.Context(), testSession)
	if err != nil {
		t.Fatal(err)
	}
	var events []*vendorstore.Event
	if newTurn {
		events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: turn, State: vendorstore.StateRunning})
	}
	for i := range items {
		item := &items[i]
		fitted, marshalErr := json.Marshal(item.Content)
		if marshalErr != nil {
			t.Fatal(marshalErr)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: item.ID, TurnID: turn, Kind: string(item.Kind), Metadata: storeMetadata(item.Metadata), Content: fitted},
		})
	}
	if _, err = f.store.AppendBatch(t.Context(), testSession, snap.LastSequence, events); err != nil {
		t.Fatal(err)
	}
}

func userItem(id string) transcript.Item {
	return transcript.Item{ID: id, Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: rowsUser}, Content: transcript.UserMessageContent{Text: "go"}}
}

func toolItem(id string) transcript.Item {
	return transcript.Item{
		ID: id, Kind: transcript.ToolCall, Metadata: transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsSucceeded},
		Content: transcript.ToolCallContent{Title: "ls", Input: rowsCommand, Output: "ok"},
	}
}

func thoughtItem(id, text string) transcript.Item {
	return transcript.Item{ID: id, Kind: transcript.Reasoning, Metadata: transcript.ReasoningMetadata{Status: plainText}, Content: transcript.ReasoningContent{Text: text}}
}

func noticeItem(id, code string) transcript.Item {
	return transcript.Item{ID: id, Kind: transcript.Notice, Metadata: transcript.NoticeMetadata{Level: "info", Code: code}, Content: transcript.NoticeContent{Text: code}}
}

// heldRows is what a client keeps between reads: its rows and the sequence of every item it has seen.
type heldRows struct {
	rows []transcript.Row
	seq  map[string]uint64
}

func rowItemIDs(row *transcript.Row) []string {
	ids := []string{}
	if row.ItemID != "" {
		ids = append(ids, row.ItemID)
	}
	if row.Group != nil {
		ids = append(ids, row.Group.ItemIDs...)
	}
	return ids
}

// apply is the documented tail replace: drop every row that names an item at or after the response's
// start_sequence (an item without a sequence streams, so it is at the tail), then insert the response's rows.
func (h *heldRows) apply(result *TranscriptRowsResult) {
	kept := h.rows[:0:0]
	for i := range h.rows {
		stale := false
		for _, id := range rowItemIDs(&h.rows[i]) {
			if sequence := h.seq[id]; sequence == 0 || sequence >= result.StartSequence {
				stale = true
			}
		}
		if !stale {
			kept = append(kept, h.rows[i])
		}
	}
	kept = append(kept, result.Rows...)
	h.rows = kept
	for i := range result.Items {
		h.seq[result.Items[i].ID] = result.Items[i].Sequence
	}
}

// applyTurn is the documented turn-read rule: drop the held rows whose non-zero item sequences all lie in
// [start, end], insert the response's rows there, and never touch a row of streaming items.
func (h *heldRows) applyTurn(result *TranscriptRowsResult) {
	var out []transcript.Row
	inserted := false
	for i := range h.rows {
		inside, any := true, false
		for _, id := range rowItemIDs(&h.rows[i]) {
			if sequence := h.seq[id]; sequence != 0 {
				any = true
				inside = inside && sequence >= result.StartSequence && sequence <= result.EndSequence
			}
		}
		if any && inside {
			if !inserted {
				out, inserted = append(out, result.Rows...), true
			}
			continue
		}
		out = append(out, h.rows[i])
	}
	h.rows = out
	for i := range result.Items {
		h.seq[result.Items[i].ID] = result.Items[i].Sequence
	}
}

func readTail(t *testing.T, f *transcriptFixture, from uint64) TranscriptRowsResult {
	t.Helper()
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, From: from})
	if err != nil {
		t.Fatal(err)
	}
	return result
}

func holdTail(t *testing.T, f *transcriptFixture) (*heldRows, TranscriptRowsResult) {
	t.Helper()
	first := readTail(t, f, 0)
	held := &heldRows{seq: map[string]uint64{}}
	held.apply(&first)
	return held, first
}

// assertTailReplaceMatchesAFreshRead refreshes held the way a client does and compares it with a full read.
func assertTailReplaceMatchesAFreshRead(t *testing.T, f *transcriptFixture, held *heldRows, first *TranscriptRowsResult, gone []string) {
	t.Helper()
	refresh := readTail(t, f, first.StartSequence)
	held.apply(&refresh)
	fresh := readTail(t, f, 0)
	if !slices.Equal(rowKeys(held.rows), rowKeys(fresh.Rows)) {
		t.Fatalf("after the tail replace the client holds %v, a fresh read is %v", rowKeys(held.rows), rowKeys(fresh.Rows))
	}
	for _, key := range gone {
		if slices.Contains(rowKeys(held.rows), key) {
			t.Fatalf("row %q should have vanished, rows %v", key, rowKeys(held.rows))
		}
	}
}

func TestTailReplaceDropsATrailingThoughtThatFoldsIntoItsGroup(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, tailTurn1, true, []transcript.Item{userItem("u"), toolItem(tailToolA), thoughtItem(tailThought, "thinking")})
	held, first := holdTail(t, f)
	if want := []string{"u", "work:" + tailToolA, tailThought}; !slices.Equal(rowKeys(held.rows), want) {
		t.Fatalf("rows before %v, want %v", rowKeys(held.rows), want)
	}
	appendTurnItems(t, f, tailTurn1, false, []transcript.Item{toolItem(tailToolB)})
	assertTailReplaceMatchesAFreshRead(t, f, held, &first, []string{tailThought})
}

func TestTailReplaceTurnsCompactionHooksIntoAGroupKey(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, tailTurn1, true, []transcript.Item{
		noticeItem("compacted", "compacted"), noticeItem(tailHookA, transcript.NoticeHook), noticeItem(tailHookB, transcript.NoticeHook),
	})
	held, first := holdTail(t, f)
	if !slices.Contains(rowKeys(held.rows), tailHookA) {
		t.Fatalf("the hooks stand as quiet rows beside the compaction: %v", rowKeys(held.rows))
	}
	appendTurnItems(t, f, tailTurn1, false, []transcript.Item{toolItem(tailToolA)})
	assertTailReplaceMatchesAFreshRead(t, f, held, &first, []string{tailHookA, tailHookB})
}

// streamThought publishes one delta for a streaming thought and waits until the host holds its text,
// moving the coalescer's clock on as it waits.
func streamThought(t *testing.T, f *transcriptFixture, id, text string) {
	t.Helper()
	f.service.StreamItem(testSession, id, 0, transcript.ViewText, transcript.Reasoning, text)
	testutil.Spin(t, "the host to hold the streamed text", func() bool {
		f.clock.Advance(time.Second/30 + 1)
		view, held := f.service.liveViews(testSession, false)[id]
		return held && view.view.Text == text
	})
}

func TestTailReplaceDropsAStreamingThoughtThatBecomesHidden(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, tailTurn1, true, []transcript.Item{userItem("u")})
	streamThought(t, f, tailThought, "thinking")
	held, first := holdTail(t, f)
	if want := []string{"u", tailThought}; !slices.Equal(rowKeys(held.rows), want) {
		t.Fatalf("the streaming thought is a row at the tail: %v, want %v", rowKeys(held.rows), want)
	}
	item := thoughtItem(tailThought, "")
	item.SessionID, item.TurnID = testSession, tailTurn1
	snap, err := f.store.Snapshot(t.Context(), testSession)
	if err != nil {
		t.Fatal(err)
	}
	if err = f.service.RecordItem(t.Context(), testSession, snap.LastSequence, &item, nil); err != nil {
		t.Fatal(err)
	}
	assertTailReplaceMatchesAFreshRead(t, f, held, &first, []string{tailThought})
}

func TestStreamingItemsJoinTheTailWindowOnly(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}, {"b", 1}})
	streamThought(t, f, tailLive, "so far")
	tail := readTail(t, f, 0)
	last := tail.Rows[len(tail.Rows)-1]
	if last.Key != tailLive || !slices.ContainsFunc(tail.Items, func(i TranscriptRowItem) bool { return i.ID == tailLive && i.Sequence == 0 }) {
		t.Fatalf("the streaming item is the tail's last row with sequence 0: %v items %+v", rowKeys(tail.Rows), tail.Items)
	}
	older, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Before: cursorBefore(t, sequenceOf(tail.Items, "b-user"))})
	if err != nil {
		t.Fatal(err)
	}
	if slices.Contains(rowKeys(older.Rows), tailLive) {
		t.Fatalf("an older page has no streaming item: %v", rowKeys(older.Rows))
	}
}

func TestADurableItemIgnoresAnOlderLiveView(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}, {"b", 1}})
	// The race: a view the coalescer took before the item completed lands in memory after the commit.
	st := f.service.sessionEntry(testSession)
	st.mu.Lock()
	st.views["a-answer"], st.revisions["a-answer"], st.kinds["a-answer"] = transcript.View{Text: "stale"}, 0, transcript.AssistantMessage
	st.mu.Unlock()
	tail := readTail(t, f, 0)
	answer := tail.Rows[slices.Index(rowKeys(tail.Rows), "a-answer")]
	if answer.Footer == "" {
		t.Fatalf("the durable answer is not streaming (it keeps its footer): %+v", answer)
	}
	if slices.ContainsFunc(tail.Items, func(i TranscriptRowItem) bool { return i.Sequence == 0 }) {
		t.Fatalf("a durable item is not appended again as a live one: %+v", tail.Items)
	}
}

func TestADeltaPublishedAfterTheItemCompletedIsDropped(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	item := pendingToolCall(testItem, "")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
	// The coalescer had taken a view before the completion and publishes it after the view was cleared.
	f.service.deltaSink(testSession).Publish(t.Context(), &transcript.Delta{
		ItemID: testItem, BaseRevision: 0, Kind: transcript.AssistantMessage, View: transcript.View{Text: "late"},
	})
	assertDeltaMemoryEmpty(t, f, "after a view published after the completion")
	if len(f.service.liveViews(testSession, false)) != 0 {
		t.Fatal("the late view reached the live views")
	}
}

func TestTurnOfSequenceReadsOneTurnWithItsBounds(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 2}, {"b", 1}, {"c", 1}})
	full := readTail(t, f, 0)
	sequences := map[string]uint64{}
	for _, item := range full.Items {
		sequences[item.ID] = item.Sequence
	}
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, TurnOfSequence: sequences["b-tool-0"]})
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"b-user", "work:b-tool-0", rowsBAnswer}; !slices.Equal(rowKeys(result.Rows), want) {
		t.Fatalf("turn b rows %v, want %v", rowKeys(result.Rows), want)
	}
	if result.StartSequence != sequences["b-user"] || result.EndSequence != sequences["b-answer"] || !result.HasMore || result.PartialTurn {
		t.Fatalf("bounds %d..%d more %v partial %v", result.StartSequence, result.EndSequence, result.HasMore, result.PartialTurn)
	}
	if _, err = f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, TurnOfSequence: 9999}); errcode.CodeOf(err) != errcode.TranscriptItemNotFound {
		t.Fatalf("a sequence no item has: %v", err)
	}
}

func TestOlderPagesKeepTheFooterOfTheirNewestTurnWhileTheSessionRuns(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}, {"b", 1}})
	tail := readTail(t, f, 0)
	if snap, err := f.store.Snapshot(t.Context(), testSession); err != nil || !sessionWorking(snap.State) {
		t.Fatalf("the session should be working: %+v %v", snap, err)
	}
	if got := tail.Rows[len(tail.Rows)-1]; got.ItemID != "b-answer" || got.Footer != "" {
		t.Fatalf("the newest turn of a working session has no footer yet: %+v", got)
	}
	older, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Before: cursorBefore(t, sequenceOf(tail.Items, "b-user")), Limit: 1})
	if err != nil {
		t.Fatal(err)
	}
	if got := older.Rows[len(older.Rows)-1]; got.ItemID != "a-answer" || got.Footer == "" {
		t.Fatalf("an older page never holds the running turn, so its answer has its footer: %+v", got)
	}
}

// cursorBefore is a sequence as a before_sequence cursor.
func cursorBefore(t *testing.T, sequence uint64) int64 {
	t.Helper()
	cursor, err := expectedRevision(sequence)
	if err != nil {
		t.Fatal(err)
	}
	return cursor
}

func sequenceOf(items []TranscriptRowItem, id string) uint64 {
	for i := range items {
		if items[i].ID == id {
			return items[i].Sequence
		}
	}
	return 0
}

func TestChildrenOfASubagentOutsideTheWindowAreNotRows(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, tailTurn1, true, []transcript.Item{{
		ID: rowsRun, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsRunning, TaskID: rowsTask, Background: true},
		Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind},
	}})
	step := toolItem("step")
	step.Metadata = transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsRunning, TaskID: rowsTask}
	appendTurnItems(t, f, tailTurn2, true, []transcript.Item{userItem("u2"), step})
	full := readTail(t, f, 0)
	tail := readTail(t, f, sequenceOf(full.Items, "u2"))
	if want := []string{"u2"}; !slices.Equal(rowKeys(tail.Rows), want) {
		t.Fatalf("the child of a run in an older turn is not a row of its own: %v, want %v", rowKeys(tail.Rows), want)
	}
}

func TestATurnLongerThanTheCapIsCutAndKeysItsGroupByTheTrueHead(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	total := rowsWindowCap + 5
	recordTurns(t, f, []rowsTurn{{"a", 2}, {"big", total}})
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Limit: 10})
	if err != nil {
		t.Fatal(err)
	}
	if !result.PartialTurn || !result.HasMore || len(result.Items) != rowsWindowCap {
		t.Fatalf("partial %v more %v items %d", result.PartialTurn, result.HasMore, len(result.Items))
	}
	if result.NextBefore != cursorBefore(t, result.StartSequence) {
		t.Fatalf("the next page continues at the cut: next %d start %d", result.NextBefore, result.StartSequence)
	}
	if got := result.Rows[0].Key; got != "work:big-tool-0" {
		t.Fatalf("the cut group is keyed by the item that truly starts it, got %q", got)
	}
	if last := result.Rows[len(result.Rows)-1]; last.ItemID != "big-answer" || last.Footer != "" {
		t.Fatalf("a partial turn has no footer: %+v", last)
	}
}

func TestTurnReadReplacesOnlyItsOwnTurn(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}, {"b", 1}})
	streamThought(t, f, tailLive, "so far")
	held, first := holdTail(t, f)
	before := rowKeys(held.rows)
	turn, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, TurnOfSequence: sequenceOf(first.Items, "a-tool-0")})
	if err != nil {
		t.Fatal(err)
	}
	held.applyTurn(&turn)
	if !slices.Equal(rowKeys(held.rows), before) {
		t.Fatalf("a turn read keeps the newer turn and the streaming row: %v, want %v", rowKeys(held.rows), before)
	}
}

func TestAFailedAppendDropsTheStreamingView(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	f.streamAndAwait(testItem, 0, transcript.ViewText, "partial")
	item := pendingToolCall(testItem, "")
	if err := f.service.RecordItem(t.Context(), testSession, 99, &item, nil); err == nil {
		t.Fatal("the append at a wrong sequence should fail")
	}
	if len(f.service.liveViews(testSession, false)) != 0 {
		t.Fatal("a view of an item that did not commit stays live")
	}
	assertDeltaMemoryEmpty(t, f, "after a failed append")
}

func TestLiveItemsKeepTheOrderTheirStreamsStarted(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	appendTurnItems(t, f, tailTurn1, true, []transcript.Item{userItem("u")})
	streamThought(t, f, "z-first", "one")
	streamThought(t, f, "a-second", "two")
	streamThought(t, f, "m-third", "three")
	streamThought(t, f, "z-first", "one more")
	tail := readTail(t, f, 0)
	if want := []string{"u", "z-first", "a-second", "m-third"}; !slices.Equal(rowKeys(tail.Rows), want) {
		t.Fatalf("rows %v, want %v", rowKeys(tail.Rows), want)
	}
}
