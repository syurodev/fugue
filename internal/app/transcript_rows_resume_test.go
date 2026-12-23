package app

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// resumeRunItem is the subagent item the SendMessage calls of these tests resume.
const resumeRunItem = "sub-1"

// recordResumeTurns stores a subagent in one turn, a SendMessage that resumed it in the next, and, when
// later is set, one more turn so that the call lies on an older page.
func recordResumeTurns(t *testing.T, f *transcriptFixture, later bool) {
	t.Helper()
	var events []*vendorstore.Event
	turn := ""
	start := func(id string) {
		turn = id
		events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: id, State: vendorstore.StateRunning})
	}
	add := func(id string, meta transcript.Metadata, content transcript.Content, kind transcript.Kind) {
		fitted, err := json.Marshal(content)
		if err != nil {
			t.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: id, TurnID: turn, Kind: string(kind), Metadata: storeMetadata(meta), Content: fitted},
		})
	}
	answer := func(id string) {
		add(id, transcript.AssistantMessageMetadata{ModelID: "m"}, transcript.AssistantMessageContent{Text: "a secret answer"}, transcript.AssistantMessage)
	}
	start("res-1")
	add(resumeRunItem, transcript.SubagentMetadata{Status: rowsSucceeded, TaskID: rowsTask}, transcript.SubagentContent{Name: rowsExplore, Description: "a secret run"}, transcript.Subagent)
	start("res-2")
	add("send", transcript.ToolCallMetadata{ToolName: "SendMessage", Status: rowsSucceeded, Resumes: resumeRunItem},
		transcript.ToolCallContent{Title: "SendMessage", Input: "a secret message"}, transcript.ToolCall)
	answer("m2")
	if later {
		start("res-3")
		answer("m3")
	}
	if _, err := f.store.AppendBatch(t.Context(), testSession, 2, events); err != nil {
		t.Fatal(err)
	}
}

// FUG-592: the run a SendMessage resumed is read after the window. A vault that locks during that read must
// still keep the window's own text in, on the tail and on an older page.
func TestAVaultThatLocksWhileAResumedRunIsReadSendsNoText(t *testing.T) {
	t.Parallel()
	for name, older := range map[string]bool{"tail": false, "older page": true} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := newTranscriptFixture(t, nil)
			recordResumeTurns(t, f, older)
			assertLockDuringRunRead(t, f, resumePage(t, f, older))
		})
	}
}

// resumePage asks for the one-turn page that holds the SendMessage call.
func resumePage(t *testing.T, f *transcriptFixture, older bool) TranscriptRowsParams {
	t.Helper()
	params := TranscriptRowsParams{Session: testSession, Limit: 1}
	if older {
		newest, err := f.service.TranscriptRows(t.Context(), params)
		if err != nil {
			t.Fatal(err)
		}
		params.Before = newest.NextBefore
	}
	return params
}

// assertLockDuringRunRead locks the vault at the last item read of the page, which is the resumed run.
func assertLockDuringRunRead(t *testing.T, f *transcriptFixture, params TranscriptRowsParams) {
	t.Helper()
	reads := 0
	f.service.afterViewGet = func() { reads++ }
	open, err := f.service.TranscriptRows(t.Context(), params)
	if err != nil {
		t.Fatal(err)
	}
	if spec := rowItem(t, &open, "send").Spec; spec.ResumedRunID != resumeRunItem || spec.Object != "a secret run" {
		t.Fatalf("unlocked row = %+v", spec)
	}
	last := reads
	reads = 0
	f.service.afterViewGet = func() {
		if reads++; reads == last {
			f.vault.Lock()
		}
	}
	locked, err := f.service.TranscriptRows(t.Context(), params)
	if err != nil {
		t.Fatal(err)
	}
	assertNoText(t, &locked)
}

func assertNoText(t *testing.T, result *TranscriptRowsResult) {
	t.Helper()
	if len(result.Items) == 0 {
		t.Fatal("the window is empty")
	}
	for i := range result.Items {
		item := &result.Items[i]
		if m := item.Message; m != nil && (m.Text != "" || !m.Locked) {
			t.Fatalf("%s: text left after the lock: %+v", item.ID, m)
		}
		if spec := &item.Spec; strings.Contains(spec.Label+spec.Object+spec.Query+spec.Result+spec.Command, "secret") {
			t.Fatalf("%s: content left after the lock: %+v", item.ID, spec)
		}
	}
}
