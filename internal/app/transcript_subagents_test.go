package app

// FUG-333: a resumed session hands the adapter the subagents it stored, in the
// shape the adapter's own updates continue from.

import (
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/transcript"
)

// subagentTestRunning is the status a started subagent carries.
const subagentTestRunning = "running"

func subagentTestItem(id, task string) transcript.Item {
	return transcript.Item{
		ID: id, SessionID: testSession, TurnID: testTurn, Kind: transcript.Subagent,
		Metadata: transcript.SubagentMetadata{Status: subagentTestRunning, TaskID: task, Background: true},
		Content:  transcript.SubagentContent{Name: "general-purpose", Description: "d"},
	}
}

func TestSubagentItemsRebuildTheAdapterItemsAndContinueTheirRevisions(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	started := subagentTestItem("sub-1", "task-1")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &started, nil); err != nil {
		t.Fatal(err)
	}
	failed := started
	failed.Revision = 1
	failed.Metadata = transcript.SubagentMetadata{Status: "failed", TaskID: "task-1", ToolName: "Bash", Steps: 2, Duration: 7 * time.Second, Background: true}
	failed.Content = transcript.SubagentContent{Name: "general-purpose", Description: "d", Result: "report"}
	if err := f.service.UpdateItem(t.Context(), testSession, 3, &started, &failed, nil); err != nil {
		t.Fatal(err)
	}
	// A subagent the vendor never started has no task id and is left out.
	unstarted := subagentTestItem("sub-2", "")
	if err := f.service.RecordItem(t.Context(), testSession, 4, &unstarted, nil); err != nil {
		t.Fatal(err)
	}

	got, err := f.service.SubagentItems(t.Context(), testSession, 10)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff([]transcript.Item{failed}, got); diff != "" {
		t.Fatalf("seeded items (-want +got):\n%s", diff)
	}

	// The next adapter update of the seeded item is accepted by the store.
	reopened := got[0]
	reopened.Revision++
	reopened.Metadata = transcript.SubagentMetadata{Status: subagentTestRunning, TaskID: "task-1", Steps: 2, Duration: 7 * time.Second, Background: true}
	if err := f.service.UpdateItem(t.Context(), testSession, 5, &got[0], &reopened, nil); err != nil {
		t.Fatalf("the update after the seed was refused: %v", err)
	}
}

func TestSubagentItemsAreWithheldWhileTheVaultIsLocked(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	item := subagentTestItem("sub-1", "task-1")
	if err := f.service.RecordItem(t.Context(), testSession, 2, &item, nil); err != nil {
		t.Fatal(err)
	}
	f.vault.Lock()
	got, err := f.service.SubagentItems(t.Context(), testSession, 10)
	if err != nil || len(got) != 0 {
		t.Fatalf("locked read = %+v, %v, want nothing", got, err)
	}
}
