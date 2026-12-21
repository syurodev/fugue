package transcript

import (
	"reflect"
	"slices"
	"testing"
)

// FUG-548: the host's wording of the Subagents slot, the paged transcript of a run and the control facts of a
// running row.

func TestSubagentWordingHasNoEmptyText(t *testing.T) {
	t.Parallel()
	wording := reflect.ValueOf(DefaultSubagentWording())
	for i := range wording.NumField() {
		if wording.Field(i).String() == "" {
			t.Errorf("wording %s is empty", wording.Type().Field(i).Name)
		}
	}
}

func TestPhaseLabelNamesEveryPhase(t *testing.T) {
	t.Parallel()
	want := map[string]string{
		PhaseRunning: textRunning, PhaseBackground: textInBackground, PhaseFinished: "Finished",
		PhaseFailed: "Failed", PhaseStopped: "Stopped", PhaseEnded: "Ended", "unknown": "",
	}
	for phase, label := range want {
		if got := PhaseLabel(phase); got != label {
			t.Errorf("PhaseLabel(%q) = %q, want %q", phase, got, label)
		}
	}
}

func TestActiveRunCarriesItsPhaseAndMoreRunningLabels(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) { i.Meta.TaskID, i.Meta.Status = runTask, statusRunning })
	view := ExtractSubagents([]RowItem{
		parent, lsTool("a", 1, statusRunning, ""), lsTool("b", 2, statusRunning, ""), lsTool("c", 3, statusRunning, ""),
	}, 0)
	run := view.Runs[0]
	if run.PhaseLabel != textRunning || run.Now == nil || run.Now.More != 2 || run.Now.MoreLabel != "+2 running" {
		t.Fatalf("run %q now %+v", run.PhaseLabel, run.Now)
	}
	if want := "\n+2 running"; run.Now.Tooltip[len(run.Now.Tooltip)-len(want):] != want {
		t.Fatalf("tooltip %q", run.Now.Tooltip)
	}
	idle := ExtractSubagents([]RowItem{parent}, 0).Runs[0]
	if idle.Now == nil || idle.Now.MoreLabel != "" {
		t.Fatalf("a run with no step has no more label: %+v", idle.Now)
	}
}

func TestSubagentTranscriptPagesCarryTheirEnds(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) {
		i.Meta.TaskID, i.Meta.Status, i.View.Input, i.View.Text = runTask, statusRunning, "prompt", "report"
	})
	view := ExtractSubagents([]RowItem{parent, lsTool("step", 1, statusSucceeded, "ok"), message("m", 2, "hello", "claude-sonnet-4-6")}, 0)
	tests := []struct {
		name string
		page SubagentPage
		want []string
	}{
		{"whole run", SubagentPage{}, []string{"prompt:run", "model:run", "report:run", "live:run"}},
		{"newest page", SubagentPage{More: true}, []string{"report:run", "live:run"}},
		{"oldest page", SubagentPage{Older: true}, []string{"prompt:run", "model:run"}},
		{"middle page", SubagentPage{Older: true, More: true}, nil},
	}
	for _, tt := range tests {
		projection, ok := view.SubagentTranscript("run", nil, tt.page)
		if !ok {
			t.Fatal("the run is missing")
		}
		var keys []string
		for i := range projection.Rows {
			if row := &projection.Rows[i]; row.Type != RowWork && row.Type != RowAssistant {
				keys = append(keys, row.Key)
			}
		}
		if !slices.Equal(keys, tt.want) {
			t.Errorf("%s: rows %v, want %v", tt.name, keys, tt.want)
		}
	}
}

func TestRunningRowsCarryTheirTaskControlFacts(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name                   string
		item                   RowItem
		taskID                 string
		canStop, canBackground bool
	}{
		{"running tool with a task", RowItem{ID: "t", Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: statusRunning, TaskID: runTask}}, runTask, true, true},
		{"running tool without a task", RowItem{ID: "t", Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: statusRunning}}, "", false, true},
		{"foreground subagent", RowItem{ID: "s", Kind: Subagent, Meta: RowMeta{Status: statusRunning, TaskID: runTask}}, runTask, true, true},
		{"background subagent", RowItem{ID: "s", Kind: Subagent, Meta: RowMeta{Status: statusRunning, TaskID: runTask, Background: true}}, runTask, true, false},
		{"finished tool", RowItem{ID: "t", Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: statusSucceeded, TaskID: runTask}}, "", false, false},
		{"waiting tool", RowItem{ID: "t", Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: statusWaiting, TaskID: runTask, RequestKind: string(Approval)}}, "", false, false},
		{"streaming message", RowItem{ID: "m", Kind: AssistantMessage, Streaming: true, Meta: RowMeta{TaskID: runTask}}, "", false, false},
	}
	for _, tt := range tests {
		spec := InspectRow(&tt.item)
		if spec.TaskID != tt.taskID || spec.CanStop != tt.canStop || spec.CanBackground != tt.canBackground {
			t.Errorf("%s: task %q stop %v background %v", tt.name, spec.TaskID, spec.CanStop, spec.CanBackground)
		}
	}
}
