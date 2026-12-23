package transcript

import (
	"slices"
	"testing"
)

const (
	headerWorked    = "Worked"
	headerRunningLS = "Running ls"
)

type runSpec struct {
	prompt, output string
	active         bool
	children       []RowItem
}

// transcriptOf builds the Transcript view of a run named "run" the way the host does: the run's item with
// its prompt and report, followed by its children.
func transcriptOf(t *testing.T, spec runSpec) []Row {
	t.Helper()
	status := statusSucceeded
	if spec.active {
		status = statusRunning
	}
	parent := subagentItem("run", 1, func(i *RowItem) {
		i.Meta.TaskID, i.Meta.Status, i.View.Input, i.View.Text = runTask, status, spec.prompt, spec.output
	})
	view := ExtractSubagents(append([]RowItem{parent}, spec.children...), 0)
	projection, ok := view.SubagentTranscript("run", nil, SubagentPage{})
	if !ok {
		t.Fatal("the run is missing")
	}
	return projection.Rows
}

func sub(id string, kind Kind, seq uint64, edit func(*RowItem)) RowItem {
	return childOf(id, kind, seq+1, runTask, edit)
}

func message(id string, seq uint64, text, model string) RowItem {
	return sub(id, AssistantMessage, seq, func(i *RowItem) { i.View.Text, i.Meta.Model = text, model })
}

func lsTool(id string, seq uint64, status, text string) RowItem {
	return sub(id, ToolCall, seq, func(i *RowItem) {
		i.Meta.Tool, i.Meta.Status, i.View.Input, i.View.Text = toolBash, status, cmdLS, text
	})
}

func TestSubagentTranscriptRows(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name string
		spec runSpec
		want []string
	}{
		{"the prompt first, then messages and one work group between them", runSpec{prompt: "Scan the repo", children: []RowItem{
			message("a", 1, "Looking.", ""), lsTool("t1", 2, statusSucceeded, ""), lsTool("t2", 3, statusSucceeded, ""), message("b", 4, "Done scanning.", ""),
		}}, []string{RowPrompt, RowAssistant, RowWork, RowAssistant}},
		{"children keep their order although they carry the run's task id", runSpec{prompt: "p", children: []RowItem{
			lsTool("t1", 1, statusSucceeded, ""), message("a", 2, "Found it.", ""), lsTool("t2", 3, statusSucceeded, ""),
		}}, []string{RowPrompt, RowWork, RowAssistant, RowWork}},
		{"no prompt row for an empty prompt", runSpec{prompt: "  ", children: []RowItem{lsTool("t1", 1, statusSucceeded, "")}}, []string{RowWork}},
		{"a thought and a message with no text are skipped", runSpec{prompt: "p", children: []RowItem{
			sub("r0", Reasoning, 1, nil), message("m0", 2, "   ", ""), message("m1", 3, "Hi", ""),
		}}, []string{RowPrompt, RowAssistant}},
		{
			"a Model line only when a child names the model",
			runSpec{prompt: "p", children: []RowItem{message("a", 1, "Hi", "claude-sonnet-4-6")}},
			[]string{RowPrompt, RowModel, RowAssistant},
		},
		{
			"the report adds something",
			runSpec{prompt: "p", output: "Found two callers.", children: []RowItem{message("a", 1, "Working.", "")}},
			[]string{RowPrompt, RowAssistant, RowReport},
		},
		{
			"the report equals the last message",
			runSpec{prompt: "p", output: "Found two callers.", children: []RowItem{message("a", 1, "  Found two callers.\n", "")}},
			[]string{RowPrompt, RowAssistant},
		},
		{
			"the report after work",
			runSpec{prompt: "p", output: "Result", children: []RowItem{lsTool("t", 1, statusSucceeded, "")}},
			[]string{RowPrompt, RowWork, RowReport},
		},
		{"a blank report is no report", runSpec{prompt: "p", output: "  ", children: []RowItem{lsTool("t", 1, statusSucceeded, "")}}, []string{RowPrompt, RowWork}},
		{
			"an active run ends with the live dots",
			runSpec{prompt: "p", active: true, children: []RowItem{lsTool("t", 1, statusSucceeded, "")}},
			[]string{RowPrompt, RowWork, RowLive},
		},
		{"nothing but the prompt, active", runSpec{prompt: "p", active: true}, []string{RowPrompt, RowEmpty}},
		{"nothing but the prompt, finished", runSpec{prompt: "p"}, []string{RowPrompt, RowEmpty}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := rowTypes(transcriptOf(t, tt.spec)); !slices.Equal(got, tt.want) {
				t.Fatalf("rows %v, want %v", got, tt.want)
			}
		})
	}
}

func TestSubagentTranscriptEmptyRowSaysWhetherTheRunIsActive(t *testing.T) {
	t.Parallel()
	for _, active := range []bool{true, false} {
		rows := transcriptOf(t, runSpec{prompt: "p", active: active})
		if last := rows[len(rows)-1]; last.Type != RowEmpty || last.Active != active {
			t.Fatalf("active=%v: last row %+v", active, last)
		}
	}
}

const haikuName, opusName = "Haiku 5.5", "Opus 5"

func TestSubagentModelName(t *testing.T) {
	t.Parallel()
	tests := map[string]string{
		"claude-sonnet-4-6": "Sonnet 4.6", "claude-haiku-5-5-20260101": haikuName, "claude-opus-5": opusName, "gpt-5": "gpt-5", "": "",
	}
	for model, want := range tests {
		if got := modelDisplayName(model); got != want {
			t.Errorf("modelDisplayName(%q) = %q, want %q", model, got, want)
		}
	}
	// The first message that names a model wins, then any child.
	children := []RowItem{lsTool("t", 1, statusSucceeded, ""), message("a", 2, "x", "claude-opus-5"), message("b", 3, "y", "claude-sonnet-4-6")}
	pointers := make([]*RowItem, len(children))
	for i := range children {
		pointers[i] = &children[i]
	}
	if got := childModel(pointers); got != opusName {
		t.Fatalf("model %q", got)
	}
	if got := childModel(pointers[:1]); got != "" {
		t.Fatalf("a run whose children name no model has none: %q", got)
	}
}

// A run stored before its item recorded a model: a child's model may be a nested subagent's, so the card names
// the vendor alone, and only the transcript's model line reads the children.
func TestSubagentRunWithoutARecordedModelLeavesTheCardUnnamed(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) { i.Meta.TaskID, i.Meta.Status = runTask, statusRunning })
	nested := message("said", 2, "done", "claude-opus-5")
	view := ExtractSubagents([]RowItem{parent, nested}, 0)
	if got := view.Runs[0].Model; got != "" {
		t.Fatalf("card model %q", got)
	}
	projection, ok := view.SubagentTranscript("run", nil, SubagentPage{})
	if !ok || len(projection.Rows) == 0 || projection.Rows[0].Type != RowModel || projection.Rows[0].Label != opusName {
		t.Fatalf("transcript model line: %+v", projection.Rows)
	}
}

func TestSubagentRunOfToolCallsOnlyTakesTheModelOfItsItem(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) {
		i.Meta.TaskID, i.Meta.Status, i.Meta.Model = runTask, statusRunning, "claude-haiku-5-5"
	})
	view := ExtractSubagents([]RowItem{parent, lsTool("step", 1, statusSucceeded, "ok")}, 0)
	if got := view.Runs[0].Model; got != haikuName {
		t.Fatalf("model %q", got)
	}
	projection, ok := view.SubagentTranscript("run", nil, SubagentPage{})
	if !ok || len(projection.Rows) == 0 || projection.Rows[0].Type != RowModel || projection.Rows[0].Label != haikuName {
		t.Fatalf("the transcript opens with the model line: %+v", projection.Rows)
	}
}

func TestSubagentTranscriptGroupHeaders(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name     string
		children []RowItem
		active   bool
		header   string
		pill     string
		open     bool
	}{
		{"a clean group reads as the main transcript words it", []RowItem{lsTool(outcomeOK, 1, statusSucceeded, "x")}, false, headerWorked, "", false},
		{"a failed call is counted", []RowItem{lsTool(outcomeOK, 1, statusSucceeded, "x"), lsTool("bad", 2, statusFailed, "exit 1")}, false, headerWorked, oneFailed, true},
		{"two failed calls", []RowItem{lsTool("bad", 1, statusFailed, ""), lsTool("bad2", 2, statusFailed, "")}, false, headerWorked, "2 failed", true},
		{"a running group shows its step and never opens by itself", []RowItem{lsTool(outcomeOK, 1, statusSucceeded, "x"), lsTool("go", 2, statusRunning, "")}, true, headerRunningLS, "", false},
		{"a running group counts its failures too", []RowItem{lsTool("bad", 1, statusFailed, ""), lsTool("go", 2, statusRunning, "")}, true, headerRunningLS, oneFailed, false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			rows := transcriptOf(t, runSpec{prompt: "p", active: tt.active, children: tt.children})
			g := group(t, &rows[1])
			if g.Header != tt.header || g.FailedLabel != tt.pill || g.OpenByDefault != tt.open {
				t.Fatalf("header %q pill %q open %v, want %q %q %v", g.Header, g.FailedLabel, g.OpenByDefault, tt.header, tt.pill, tt.open)
			}
		})
	}
}

func TestSubagentTranscriptOfAnUnknownRun(t *testing.T) {
	t.Parallel()
	view := ExtractSubagents(nil, 0)
	if _, ok := view.SubagentTranscript("nope", nil, SubagentPage{}); ok {
		t.Fatal("an unknown run has no transcript")
	}
}

func TestSubagentTranscriptCarriesTheTextOfItsMessages(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) { i.Meta.TaskID, i.Meta.Status, i.View.Input = runTask, statusSucceeded, "p" })
	reply := message("reply", 1, "the child says hi", "m")
	view := ExtractSubagents([]RowItem{parent, reply}, 0)
	projection, ok := view.SubagentTranscript("run", nil, SubagentPage{})
	if !ok {
		t.Fatal("the run is missing")
	}
	if got := projection.Messages[reply.ID]; got.Text != "the child says hi" || got.Placeholder == "" {
		t.Fatalf("a message of a run carries its text: %+v", projection.Messages)
	}
}

func TestSubagentTranscriptCarriesTheTextOfItsThoughts(t *testing.T) {
	t.Parallel()
	parent := subagentItem("run", 1, func(i *RowItem) { i.Meta.TaskID, i.Meta.Status, i.View.Input = runTask, statusSucceeded, "p" })
	thought := RowItem{ID: "thought", Kind: Reasoning, Sequence: 2, Revision: 1, Meta: RowMeta{TaskID: runTask, DurationMillis: 1000}, View: RowView{Text: "the child ponders"}}
	view := ExtractSubagents([]RowItem{parent, thought}, 0)
	projection, ok := view.SubagentTranscript("run", nil, SubagentPage{})
	if !ok {
		t.Fatal("the run is missing")
	}
	if got := projection.Messages[thought.ID]; got.Text != "the child ponders" || got.CopyLabel != "" || got.TimeLabel != "" {
		t.Fatalf("a thought of a run carries its text: %+v", projection.Messages)
	}
}
