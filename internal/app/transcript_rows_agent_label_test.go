package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

const haikuModel = "claude-haiku-5-5"

func TestSubagentRunsAreLabelledWithVendorAndModel(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	named := subagentRunItem("run-a", "task-a")
	named.Metadata = transcript.SubagentMetadata{Status: rowsSucceeded, TaskID: "task-a", ModelID: haikuModel}
	appendTurnItems(t, f, costTurnOld, true, []transcript.Item{named, nestedTool("a-step", "task-a"), subagentRunItem("run-b", "task-b")})
	view, err := f.service.TranscriptSubagentsFor(t.Context(), string(KindApp), testSession, 0)
	if err != nil {
		t.Fatal(err)
	}
	session, err := f.store.Snapshot(t.Context(), testSession)
	if err != nil {
		t.Fatal(err)
	}
	vendor := vendorLabel(session.Vendor)
	want := map[string]string{"run-a": vendor + " Haiku 5.5", "run-b": vendor}
	got := map[string]string{}
	for i := range view.Runs {
		got[view.Runs[i].ID] = view.Runs[i].AgentLabel
	}
	if got["run-a"] != want["run-a"] || got["run-b"] != want["run-b"] {
		t.Fatalf("labels %v, want %v", got, want)
	}

	runs := []transcript.SubagentRun{{Model: "Haiku 5.5"}, {}}
	labelSubagents(runs, VendorClaude)
	if runs[0].AgentLabel != "Claude Haiku 5.5" || runs[1].AgentLabel != "Claude" {
		t.Fatalf("claude labels %q and %q", runs[0].AgentLabel, runs[1].AgentLabel)
	}
}

// A resume rebuilds the item from the store: the model must survive its next revision.
func TestAResumedSubagentKeepsItsStoredModel(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	named := subagentRunItem("run-a", "task-a")
	named.Metadata = transcript.SubagentMetadata{Status: rowsSucceeded, TaskID: "task-a", ModelID: haikuModel}
	appendTurnItems(t, f, costTurnOld, true, []transcript.Item{named})
	stored, err := f.store.StoredItemMeta(t.Context(), testSession, "run-a")
	if err != nil {
		t.Fatal(err)
	}
	item, ok, err := f.service.subagentItem(t.Context(), testSession, &stored)
	if err != nil || !ok {
		t.Fatalf("rebuild: ok %v err %v", ok, err)
	}
	if meta, isSubagent := item.Metadata.(transcript.SubagentMetadata); !isSubagent || meta.ModelID != haikuModel {
		t.Fatalf("rebuilt metadata %+v", item.Metadata)
	}
}
