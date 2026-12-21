package app

// The rows window carries the bounded text of each message (FUG-410): its caps, the response budget, the vault
// lock rule and the accounting of the view cache that holds the text.

import (
	"fmt"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/transcript"
)

func messageItems(t *testing.T, f *transcriptFixture, texts ...string) {
	t.Helper()
	items := make([]transcript.Item, len(texts))
	for i, text := range texts {
		id := fmt.Sprintf("m%d", i)
		if i%2 == 0 {
			items[i] = transcript.Item{ID: id, Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: rowsUser}, Content: transcript.UserMessageContent{Text: text}}
		} else {
			items[i] = transcript.Item{ID: id, Kind: transcript.AssistantMessage, Metadata: transcript.AssistantMessageMetadata{ModelID: "m"}, Content: transcript.AssistantMessageContent{Text: text}}
		}
	}
	recordItems(t, f, items)
}

func rowItem(t *testing.T, result *TranscriptRowsResult, id string) *TranscriptRowItem {
	t.Helper()
	for i := range result.Items {
		if result.Items[i].ID == id {
			return &result.Items[i]
		}
	}
	t.Fatalf("item %s is not in the window", id)
	return nil
}

func assertShort(t *testing.T, m *transcript.MessageText) {
	t.Helper()
	if m == nil || m.Text != "short text" || m.Truncated || m.OmittedBytes != 0 || m.ShowMoreLabel != "" {
		t.Fatalf("a short message: %+v", m)
	}
}

func assertCut(t *testing.T, m *transcript.MessageText, omitted uint64) {
	t.Helper()
	if m == nil || len(m.Text) != transcript.MessageTextCap || !m.Truncated || m.OmittedBytes != omitted || m.Note == "" || m.ShowMoreLabel == "" {
		t.Fatalf("a long message is cut at the cap and says what it left out: %+v", m)
	}
}

func TestTheWindowCarriesTheTextOfEachMessageUnderTheCap(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	big := strings.Repeat("a", 100<<10)
	recordItems(t, f, []transcript.Item{
		{ID: "m0", Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: rowsUser}, Content: transcript.UserMessageContent{Text: "short text"}},
		{ID: "m1", Kind: transcript.AssistantMessage, Metadata: transcript.AssistantMessageMetadata{ModelID: "m"}, Content: transcript.AssistantMessageContent{Text: big}},
		{
			ID: "a-tool-0", Kind: transcript.ToolCall, Metadata: transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsSucceeded},
			Content: transcript.ToolCallContent{Title: "ls", Input: rowsCommand, Output: "ok"},
		},
	})
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	assertShort(t, rowItem(t, &result, "m0").Message)
	assertCut(t, rowItem(t, &result, "m1").Message, uint64(max(len(big)-transcript.MessageTextCap, 0)))
	if tool := rowItem(t, &result, "a-tool-0"); tool.Message != nil {
		t.Fatalf("a tool call carries no message text: %+v", tool.Message)
	}
}

func TestTheResponseBudgetLeavesTheOldestTextOutAndFlagsIt(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	f.service.textBudget = 150 << 10
	one := strings.Repeat("b", 60<<10)
	messageItems(t, f, one, one, one, one)
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	total := 0
	for i := range 4 {
		m := rowItem(t, &result, fmt.Sprintf("m%d", i)).Message
		total += len(m.Text)
		wantOmitted := i < 2
		if m.TextDeferred != wantOmitted || (wantOmitted && (m.Text != "" || m.Placeholder == "")) || (!wantOmitted && m.Text != one) {
			t.Fatalf("m%d: omitted %v, want %v (%d bytes)", i, m.TextDeferred, wantOmitted, len(m.Text))
		}
	}
	if total > 150<<10 {
		t.Fatalf("the response carries %d bytes of text over its budget", total)
	}
}

// clientWindowTextCap is the most message text the GPUI client accepts in one rows window.
const clientWindowTextCap = 16 << 20

func TestTheDefaultBudgetKeepsAResponseUnderTheClientCap(t *testing.T) {
	t.Parallel()
	if transcript.MessageTextBudget > clientWindowTextCap/2 || transcript.MessageTextCap > transcript.MessageTextBudget {
		t.Fatalf("budget %d and cap %d must leave room under the client's %d window cap", transcript.MessageTextBudget, transcript.MessageTextCap, clientWindowTextCap)
	}
}

func TestALockedVaultCarriesNoMessageText(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "a secret question", "a secret answer")
	warm, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if rowItem(t, &warm, "m0").Message.Text != "a secret question" {
		t.Fatal("the unlocked window carries the text and warms the cache")
	}
	f.vault.Lock()
	locked, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"m0", "m1"} {
		item := rowItem(t, &locked, id)
		if m := item.Message; m == nil || m.Text != "" || !m.Locked || m.Placeholder == "" || m.Truncated || m.TextDeferred {
			t.Fatalf("%s: a locked vault serves text from the cache: %+v", id, m)
		}
		if item.Spec.Annotations != nil {
			t.Fatalf("%s: annotations of a locked message: %+v", id, item.Spec.Annotations)
		}
	}
}

func TestAVaultThatLocksAfterTheCacheAnsweredCarriesNoMessageText(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "a secret question")
	if _, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession}); err != nil {
		t.Fatal(err)
	}
	f.service.afterViewGet = f.vault.Lock // the vault locks between the cache lookup and its use
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &result, "m0").Message; m == nil || m.Text != "" || !m.Locked {
		t.Fatalf("a hit outlived the lock: %+v", m)
	}
}

func TestTheViewCacheEvictsOldTextWhenItsBytesPassTheCap(t *testing.T) {
	t.Parallel()
	cache := newViewCache()
	text := strings.Repeat("x", transcript.MessageTextCap)
	per := viewSize(&TranscriptView{Text: text})
	n := 2*viewCacheBytes/per + 10
	for i := range n {
		view := TranscriptView{Text: strings.Clone(text)}
		cache.put(viewKey{session: "s", item: strconv.Itoa(i), revision: 1}, 0, 0, &view)
	}
	if cache.bytes > viewCacheBytes || cache.len() >= n || cache.bytes != cache.len()*per {
		t.Fatalf("%d of %d views held for %d bytes, cap %d", cache.len(), n, cache.bytes, viewCacheBytes)
	}
	if _, _, hit := cache.get(viewKey{session: "s", item: "0", revision: 1}, 0); hit {
		t.Fatal("the oldest view went first")
	}
	if _, _, hit := cache.get(viewKey{session: "s", item: strconv.Itoa(n - 1), revision: 1}, 0); !hit {
		t.Fatal("the newest view stays")
	}
}

func TestAVaultThatLocksWhileTheLiveViewsAreReadSendsNoText(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "a durable question")
	st := f.service.sessionEntry(testSession)
	st.mu.Lock()
	st.views["live-1"] = transcript.View{Text: "a live secret answer"}
	st.revisions["live-1"], st.kinds["live-1"] = 1, transcript.AssistantMessage
	st.mu.Unlock()
	f.service.afterLiveItems = f.vault.Lock // the vault locks after the live views were copied
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	for i := range result.Items {
		item := &result.Items[i]
		if m := item.Message; m != nil && (m.Text != "" || !m.Locked) {
			t.Fatalf("%s: text left after the lock: %+v", item.ID, m)
		}
		if item.Spec.Annotations != nil || strings.Contains(item.Spec.Label+item.Spec.Object+item.Spec.Result, "secret") {
			t.Fatalf("%s: content left after the lock: %+v", item.ID, item.Spec)
		}
	}
}

func TestTheWindowCarriesTheTimeAndCopyWordingOfEachMessage(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "short text", "short text")
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"m0", "m1"} {
		m := rowItem(t, &result, id).Message
		if _, perr := time.Parse("15:04", m.TimeLabel); perr != nil || m.TimeFull == "" || m.CopyLabel != "Copy markdown" || m.CopiedLabel != "Copied" {
			t.Fatalf("%s: %+v", id, m)
		}
	}
}

// inZone gives the service a clock whose zone is zone, as the host's clock is in its local zone.
func inZone(f *transcriptFixture, zone *time.Location) {
	f.service.deps.Clock = clock.NewFake(time.Date(2026, 11, 8, 12, 0, 0, 0, zone))
}

func TestTheLabelsUseTheZoneOfTheClock(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "short text", "short text")
	inZone(f, time.FixedZone("UTC+7", 7*3600))
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	// The store's fake clock stamps 2026-11-08T00:00:00Z.
	if m := rowItem(t, &result, "m0").Message; m.TimeLabel != "07:00" || m.TimeFull != "Nov 8, 2026, 07:00" {
		t.Fatalf("the label is in the clock's zone: %+v", m)
	}
}

func TestALockedMessageKeepsItsTimeAndHasNothingToCopy(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "short text")
	f.vault.Lock()
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &result, "m0").Message; !m.Locked || m.TimeLabel == "" || m.CopyLabel != "" || m.CopiedLabel != "" {
		t.Fatalf("a locked message: %+v", m)
	}
}

func TestAMessageWithoutAStoredTimeHasNoTimeLabel(t *testing.T) {
	t.Parallel()
	item := rowItemOf(&TranscriptEntry{ID: "x", Kind: transcript.UserMessage, View: TranscriptView{Text: "hi"}})
	projection := transcript.Project([]transcript.RowItem{item}, &transcript.ProjectOptions{})
	if m := projection.Messages["x"]; m.TimeLabel != "" || m.TimeFull != "" || m.CopyLabel == "" {
		t.Fatalf("an unknown time: %+v", m)
	}
}

func TestALiveOnlyMessageIsStampedWhenItsFirstViewArrives(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}})
	arrived := time.Date(2026, 11, 8, 9, 5, 0, 0, time.UTC)
	f.service.deps.Clock = clock.NewFake(arrived)
	sink := f.service.deltaSink(testSession)
	sink.Publish(t.Context(), &transcript.Delta{ItemID: "live-msg", Kind: transcript.AssistantMessage, View: transcript.View{Text: "so far"}})
	f.service.deps.Clock = clock.NewFake(arrived.Add(time.Hour))
	sink.Publish(t.Context(), &transcript.Delta{ItemID: "live-msg", Kind: transcript.AssistantMessage, View: transcript.View{Text: "so far, more"}})
	tail := readTail(t, f, 0)
	m := rowItem(t, &tail, "live-msg").Message
	if m == nil || m.TimeLabel != "09:05" || m.CopyLabel != "" {
		t.Fatalf("the live message shows its first-arrival time and cannot be copied yet: %+v", m)
	}
}

func TestSubagentRowsUseTheZoneOfTheClock(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		{
			ID: rowsRun, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsRunning, TaskID: rowsTask},
			Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind},
		},
		{ID: "sub-msg", Kind: transcript.AssistantMessage, Metadata: transcript.AssistantMessageMetadata{ModelID: "m", TaskID: rowsTask}, Content: transcript.AssistantMessageContent{Text: "inside"}},
	})
	inZone(f, time.FixedZone("UTC+7", 7*3600))
	run, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: rowsRun})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &run, "sub-msg").Message; m == nil || m.TimeLabel != "07:00" {
		t.Fatalf("a subagent message is worded in the clock's zone: %+v", m)
	}
}
