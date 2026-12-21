package app

// The row projection reads turn-aligned windows of the store (FUG-394): a page never cuts a turn, so a group, a
// fold and a footer are whole, and a tail refresh returns whole rows to replace by key.

import (
	"encoding/json"
	"fmt"
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Values only these tests use; the names are distinct so the package's other tests keep their own counts.
const (
	rowsUser      = "user"
	rowsTool      = "Bash"
	rowsSucceeded = "succeeded"
	rowsCommand   = `{"command":"ls"}`
	rowsAnswer    = "done"
	rowsSubTurn   = "sub"
	rowsMissing   = "missing"
	rowsRun       = "run"
	rowsRunning   = "running"
	rowsTask      = "task-1"
	rowsLead      = "lead"
	rowsExplore   = "Explore"
	rowsFind      = "Find auth handlers"
	rowsBAnswer   = "b-answer"
)

type rowsTurn struct {
	id    string
	tools int
}

// recordTurns stores, per turn, a user message, the tool calls and an assistant message, in one batch.
func recordTurns(t *testing.T, f *transcriptFixture, turns []rowsTurn) {
	t.Helper()
	var events []*vendorstore.Event
	add := func(id, turn string, kind transcript.Kind, meta transcript.Metadata, content transcript.Content) {
		fitted, err := json.Marshal(content)
		if err != nil {
			t.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: id, TurnID: turn, Kind: string(kind), Metadata: storeMetadata(meta), Content: fitted},
		})
	}
	for _, turn := range turns {
		events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: turn.id, State: vendorstore.StateRunning})
		add(turn.id+"-user", turn.id, transcript.UserMessage, transcript.UserMessageMetadata{Origin: rowsUser}, transcript.UserMessageContent{Text: "go"})
		for n := range turn.tools {
			add(fmt.Sprintf("%s-tool-%d", turn.id, n), turn.id, transcript.ToolCall,
				transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsSucceeded}, transcript.ToolCallContent{Title: "ls", Input: rowsCommand, Output: "ok"})
		}
		add(turn.id+"-answer", turn.id, transcript.AssistantMessage, transcript.AssistantMessageMetadata{ModelID: "m"}, transcript.AssistantMessageContent{Text: rowsAnswer})
	}
	if _, err := f.store.AppendBatch(t.Context(), testSession, 2, events); err != nil {
		t.Fatal(err)
	}
}

// recordItems stores prepared items of turn rowsSubTurn in one batch.
func recordItems(t *testing.T, f *transcriptFixture, items []transcript.Item) {
	t.Helper()
	events := make([]*vendorstore.Event, 0, len(items)+1)
	events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: rowsSubTurn, State: vendorstore.StateRunning})
	for i := range items {
		item := &items[i]
		fitted, err := json.Marshal(item.Content)
		if err != nil {
			t.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: item.ID, TurnID: rowsSubTurn, Kind: string(item.Kind), Metadata: storeMetadata(item.Metadata), Content: fitted},
		})
	}
	if _, err := f.store.AppendBatch(t.Context(), testSession, 2, events); err != nil {
		t.Fatal(err)
	}
}

func rowKeys(rows []transcript.Row) []string {
	keys := make([]string, len(rows))
	for i := range rows {
		keys[i] = rows[i].Key
	}
	return keys
}

func TestTranscriptRowsWindowsNeverCutATurn(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 3}, {"b", 2}, {"c", 1}})

	// A limit of 3 still returns the whole newest turn, and each next window is the turn before it.
	cursor := int64(0)
	for _, step := range []struct {
		turn string
		more bool
	}{{"c", true}, {"b", true}, {"a", false}} {
		result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Before: cursor, Limit: 3})
		if err != nil {
			t.Fatal(err)
		}
		want := []string{step.turn + "-user", "work:" + step.turn + "-tool-0", step.turn + "-answer"}
		if !slices.Equal(rowKeys(result.Rows), want) || result.HasMore != step.more || (result.NextBefore != 0) != step.more {
			t.Fatalf("window %s: rows %v more %v next %d, want %v %v", step.turn, rowKeys(result.Rows), result.HasMore, result.NextBefore, want, step.more)
		}
		if step.turn == "a" && len(result.Rows[1].Group.ItemIDs) != 3 {
			t.Fatalf("the oldest group is whole: %v", result.Rows[1].Group.ItemIDs)
		}
		cursor = result.NextBefore
	}
}

func TestTranscriptRowsTailRefreshReturnsWholeRowsFromTheTurnOfTheCursor(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 2}, {"b", 4}})

	full, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	// Ask from the middle of turn b: the whole turn b comes back, never half a group.
	var from uint64
	for _, item := range full.Items {
		if item.ID == "b-tool-2" {
			from = item.Sequence
		}
	}
	if from == 0 {
		t.Fatal("b-tool-2 is missing")
	}
	tail, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, From: from})
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"b-user", "work:b-tool-0", rowsBAnswer}; !slices.Equal(rowKeys(tail.Rows), want) {
		t.Fatalf("tail rows %v, want %v", rowKeys(tail.Rows), want)
	}
	group := tail.Rows[1].Group
	if len(group.ItemIDs) != 4 || len(group.Entries) != 1 || group.Entries[0].Label != "Ran 4 commands" {
		t.Fatalf("the four neighbours fold: %+v", group)
	}
}

func TestTranscriptRowsDescribeEachItemAndRejectNegativeCursors(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordTurns(t, f, []rowsTurn{{"a", 1}})
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession})
	if err != nil {
		t.Fatal(err)
	}
	var tool *TranscriptRowItem
	for i := range result.Items {
		if result.Items[i].ID == "a-tool-0" {
			tool = &result.Items[i]
		}
	}
	if tool == nil || tool.Spec.Verb != transcript.VerbRan || tool.Spec.Query != "ls" || tool.Revision == 0 || !tool.Spec.Opens {
		t.Fatalf("tool item %+v", tool)
	}
	if _, err = f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: testSession, Before: -1}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("negative cursor: %v", err)
	}
	if _, err = f.service.TranscriptRowsFor(t.Context(), adapterSession, TranscriptRowsParams{Session: testSession}); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("a non-local principal: %v", err)
	}
	if _, err = f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: rowsMissing}); errcode.CodeOf(err) != errcode.TranscriptSessionNotFound {
		t.Fatalf("an unknown session: %v", err)
	}
}

func TestTranscriptSubagentsReadTheRunsAndTheirTranscript(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{
		{
			ID: rowsRun, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsRunning, TaskID: rowsTask, Background: true, Steps: 1},
			Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind, Result: ""},
		},
		{
			ID: "step", Kind: transcript.ToolCall, Metadata: transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsRunning, TaskID: rowsTask},
			Content: transcript.ToolCallContent{Title: "ls", Input: rowsCommand},
		},
		{ID: rowsLead, Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: rowsUser}, Content: transcript.UserMessageContent{Text: "not a subagent item"}},
	})
	view, err := f.service.TranscriptSubagentsFor(t.Context(), string(KindApp), testSession, 0)
	if err != nil {
		t.Fatal(err)
	}
	if view.Total != 1 || view.ActiveCount != 1 || view.Runs[0].Title != "Find auth handlers" || view.Runs[0].StatusLine != "Running ls" {
		t.Fatalf("subagents %+v", view)
	}
	rows, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: rowsRun})
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"prompt:run", "work:step", "live:run"}; !slices.Equal(rowKeys(rows.Rows), want) {
		t.Fatalf("run transcript rows %v, want %v", rowKeys(rows.Rows), want)
	}
	if _, err = f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: rowsLead}); errcode.CodeOf(err) != errcode.TranscriptItemNotFound {
		t.Fatalf("a run that is not a subagent: %v", err)
	}
	if _, err = f.service.TranscriptSubagentsFor(t.Context(), adapterSession, testSession, 0); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("a non-local principal: %v", err)
	}
}
