package transcript

import "testing"

func TestForegroundSubagentTallyReadsItsStepCountWithoutNestedItems(t *testing.T) {
	t.Parallel()
	run := subagentItem("sa-fg", 1, func(i *RowItem) {
		i.Meta.Status, i.Meta.StepCount = statusRunning, 5
	})
	spec := Project([]RowItem{run}, &ProjectOptions{Running: true}).Specs["sa-fg"]
	if spec.Tally != 5 {
		t.Fatalf("tally = %d, want the 5 steps the run reports", spec.Tally)
	}
	nested := childOf("sa-kid", ToolCall, 2, runTask, nil)
	run.Meta.TaskID = runTask
	if got := Project([]RowItem{run, nested}, &ProjectOptions{Running: true}).Specs["sa-fg"].Tally; got != 5 {
		t.Fatalf("tally = %d, want the larger of the steps and the children", got)
	}
}

func TestSubagentsHeaderFoldsTheBackgroundFallbackCount(t *testing.T) {
	t.Parallel()
	none := ExtractSubagents(nil, 3)
	if none.Total != 3 || none.ActiveCount != 3 || none.Headline != "3 running" || none.Overflow != 0 {
		t.Fatalf("fallback only: %+v", none)
	}
	if none.Tooltip != "3 running, 3 total" || none.AriaLabel != "3 running subagents, 3 total. Open subagents" {
		t.Fatalf("tooltip %q aria %q", none.Tooltip, none.AriaLabel)
	}
}

func TestSubagentsHeaderKeepsTheLargerOfTheRunsAndTheFallback(t *testing.T) {
	t.Parallel()
	one := subagentItem("sa-one", 1, func(i *RowItem) { i.Meta.Status, i.View.Title = statusSucceeded, "Audit" })
	mixed := ExtractSubagents([]RowItem{one}, 2)
	if mixed.Total != 2 || mixed.ActiveCount != 2 || mixed.Headline != "Audit" || mixed.Overflow != 0 {
		t.Fatalf("a run and a fallback: %+v", mixed)
	}
	if small := ExtractSubagents([]RowItem{one}, 1); small.Total != 1 || small.ActiveCount != 1 {
		t.Fatalf("the larger count wins: %+v", small)
	}
}

func TestSubagentTranscriptOrdersEveryItemItsRowsName(t *testing.T) {
	t.Parallel()
	run := subagentItem("sa-order", 1, func(i *RowItem) { i.Meta.TaskID = runTask })
	view := ExtractSubagents([]RowItem{run, childOf("c-one", ToolCall, 2, runTask, nil), childOf("c-two", ToolCall, 3, runTask, nil)}, 0)
	projection, ok := view.SubagentTranscript("sa-order", nil, SubagentPage{})
	if !ok {
		t.Fatal("the run is in the view")
	}
	ordered := map[string]bool{}
	for _, ref := range projection.Order {
		ordered[ref.ID] = true
		if _, described := projection.Specs[ref.ID]; !described || ref.Sequence == 0 {
			t.Fatalf("the ordered item %+v has no spec or sequence", ref)
		}
	}
	for _, row := range projection.Rows {
		if row.Group == nil {
			continue
		}
		for _, id := range row.Group.ItemIDs {
			if !ordered[id] {
				t.Fatalf("group item %q is not in the order %v", id, projection.Order)
			}
		}
	}
	if len(projection.Order) != 2 {
		t.Fatalf("order = %v", projection.Order)
	}
}

func TestFallbackAvatarsOverflowFromThreeShown(t *testing.T) {
	t.Parallel()
	view := ExtractSubagents(nil, 5)
	if view.Total != 5 || view.Overflow != 2 || view.OverflowLabel != "+2" {
		t.Fatalf("five fallback runs and none seen: %+v", view)
	}
}
