package app

// A thought carries its text in the rows window like a message and follows the same vault lock rule; a thought
// the vendor redacted carries none on any read (FUG-546).

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

func thoughtItems(t *testing.T, f *transcriptFixture, status, text string) {
	t.Helper()
	recordItems(t, f, []transcript.Item{{
		ID: "th", Kind: transcript.Reasoning,
		Metadata: transcript.ReasoningMetadata{Status: status}, Content: transcript.ReasoningContent{Text: text},
	}})
}

func TestALockedVaultCarriesNoThoughtText(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	thoughtItems(t, f, "", "a secret thought")
	warm, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &warm, "th").Message; m == nil || m.Text != "a secret thought" || m.CopyLabel != "" || m.TimeLabel != "" {
		t.Fatalf("the unlocked window carries the thought and warms the cache: %+v", m)
	}
	f.vault.Lock()
	locked, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	// A locked thought has no view, so it is hidden like an empty one: no entry, and in any case no text.
	for i := range locked.Items {
		if item := &locked.Items[i]; item.ID == "th" && item.Message != nil && (item.Message.Text != "" || !item.Message.Locked) {
			t.Fatalf("a locked vault serves a thought from the cache: %+v", item.Message)
		}
	}
}

func TestALiveOnlyThoughtCarriesItsTextUnlockedAndNoneAfterALock(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	messageItems(t, f, "a durable question")
	st := f.service.sessionEntry(testSession)
	st.mu.Lock()
	st.views["live-1"] = transcript.View{Text: "a live secret thought"}
	st.revisions["live-1"], st.kinds["live-1"] = 1, transcript.Reasoning
	st.mu.Unlock()
	open, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &open, "live-1").Message; m == nil || m.Text != "a live secret thought" || !m.Streaming {
		t.Fatalf("a live thought carries its text: %+v", m)
	}
	f.service.afterLiveItems = f.vault.Lock
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	for i := range result.Items {
		if item := &result.Items[i]; item.ID == "live-1" && item.Message != nil && (item.Message.Text != "" || !item.Message.Locked) {
			t.Fatalf("text left after the lock: %+v", item.Message)
		}
	}
}

func TestARedactedThoughtHasNoTextOnAnyRead(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	thoughtItems(t, f, transcript.ReasoningRedacted, "c2lnbmF0dXJl")
	detail, err := f.service.TranscriptItem(t.Context(), testSession, "th")
	if err != nil {
		t.Fatal(err)
	}
	if detail.View.Text != "" || len(detail.Content) != 0 {
		t.Fatalf("the item read leaks a redacted thought: %+v %s", detail.View, detail.Content)
	}
	entries, _, err := f.service.TranscriptPage(t.Context(), TranscriptPageParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	for i := range entries {
		if entries[i].ID == "th" && entries[i].View.Text != "" {
			t.Fatalf("the page leaks a redacted thought: %+v", entries[i].View)
		}
	}
	rows, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	if m := rowItem(t, &rows, "th").Message; m != nil && m.Text != "" {
		t.Fatalf("the window leaks a redacted thought: %+v", m)
	}
}
