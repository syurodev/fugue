package app

import (
	"slices"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

// referencedIDs lists every item id the rows name: the row's item, the ids of a group, and the ids, nested
// items and folded items of its entries.
func referencedIDs(rows []transcript.Row) []string {
	var ids []string
	for i := range rows {
		ids = append(ids, rowItemIDs(&rows[i])...)
		if rows[i].Group == nil {
			continue
		}
		for j := range rows[i].Group.Entries {
			entry := &rows[i].Group.Entries[j]
			ids = append(ids, entry.ItemID)
			ids = append(ids, entry.Children...)
			ids = append(ids, entry.ItemIDs...)
		}
	}
	return slices.DeleteFunc(ids, func(id string) bool { return id == "" })
}

func assertEveryReferencedItemHasAnItem(t *testing.T, name string, rows []transcript.Row, items []TranscriptRowItem) {
	t.Helper()
	if len(rows) == 0 {
		t.Fatalf("%s: no rows to check", name)
	}
	have := map[string]bool{}
	for i := range items {
		have[items[i].ID] = true
	}
	for _, id := range referencedIDs(rows) {
		if !have[id] {
			t.Errorf("%s: a row names %q but the response has no item for it", name, id)
		}
	}
}

func TestEveryRowAndEntryHasItsItemInTheLeadAndTheSubagentTranscript(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	step := toolItem("sub-step")
	step.Metadata = transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsRunning, TaskID: rowsTask}
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		{
			ID: rowsRun, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsRunning, TaskID: rowsTask},
			Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind},
		},
		step,
		toolItem(tailToolA),
	})
	lead := readTail(t, f, 0)
	assertEveryReferencedItemHasAnItem(t, "lead rows", lead.Rows, lead.Items)
	run, err := f.service.TranscriptSubagentRowsFor(t.Context(), string(KindApp), &TranscriptSubagentRowsParams{Session: testSession, Run: rowsRun})
	if err != nil {
		t.Fatal(err)
	}
	assertEveryReferencedItemHasAnItem(t, "subagent rows", run.Rows, run.Items)
	if !slices.ContainsFunc(run.Items, func(i TranscriptRowItem) bool { return i.ID == "sub-step" && i.Revision > 0 }) {
		t.Fatalf("the run's step has its item: %+v", run.Items)
	}
}
