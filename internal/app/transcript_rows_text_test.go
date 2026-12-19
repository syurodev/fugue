package app

// The rows window carries the bounded text of each message (FUG-410): its caps, the response budget, the vault
// lock rule and the accounting of the view cache that holds the text.

import (
	"fmt"
	"strconv"
	"strings"
	"testing"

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
		if m.TextOmitted != wantOmitted || (wantOmitted && (m.Text != "" || m.Placeholder == "")) || (!wantOmitted && m.Text != one) {
			t.Fatalf("m%d: omitted %v, want %v (%d bytes)", i, m.TextOmitted, wantOmitted, len(m.Text))
		}
	}
	if total > 150<<10 {
		t.Fatalf("the response carries %d bytes of text over its budget", total)
	}
}

func TestTheDefaultBudgetKeepsAResponseUnderTheClientCap(t *testing.T) {
	t.Parallel()
	if transcript.MessageTextBudget >= 32<<20 || transcript.MessageTextCap > transcript.MessageTextBudget {
		t.Fatalf("budget %d and cap %d must sit well under the 32 MiB message cap", transcript.MessageTextBudget, transcript.MessageTextCap)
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
		if m := item.Message; m == nil || m.Text != "" || !m.Locked || m.Placeholder == "" || m.Truncated || m.TextOmitted {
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

func TestTheViewCacheCountsTheTextOfTheViewsItHolds(t *testing.T) {
	t.Parallel()
	cache := newViewCache()
	text := strings.Repeat("x", transcript.MessageTextCap)
	per := viewSize(&TranscriptView{Text: text})
	if per < len(text) {
		t.Fatalf("a view is counted at least by its text: %d", per)
	}
	for i := range 2*viewCacheBytes/per + 10 {
		view := TranscriptView{Text: strings.Clone(text)}
		cache.put(viewKey{session: "s", item: strconv.Itoa(i), revision: 1}, 0, 0, &view)
	}
	if cache.bytes > viewCacheBytes || cache.bytes != cache.len()*per {
		t.Fatalf("the cache holds %d views for %d bytes, %d per view, cap %d", cache.len(), cache.bytes, per, viewCacheBytes)
	}
	fresh := TranscriptView{Text: text + "more"}
	key := viewKey{session: "s", item: "put again", revision: 2}
	cache.put(key, 0, 0, &fresh)
	before := cache.bytes
	cache.put(key, 0, 0, &fresh)
	if cache.bytes != before {
		t.Fatalf("a view put twice is counted once: %d then %d", before, cache.bytes)
	}
}
