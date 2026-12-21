package transcript

import (
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"
)

const runTask = "task-run"

func subagentItem(id string, seq uint64, edit func(*RowItem)) RowItem {
	item := RowItem{ID: id, TurnID: "t1", Kind: Subagent, Sequence: seq, Revision: 1, Meta: RowMeta{Status: statusSucceeded}}
	if edit != nil {
		edit(&item)
	}
	return item
}

func childOf(id string, kind Kind, seq uint64, parent string, edit func(*RowItem)) RowItem {
	item := RowItem{ID: id, TurnID: "t1", Kind: kind, Sequence: seq, Revision: 1, Meta: RowMeta{Status: statusSucceeded, TaskID: parent}}
	if edit != nil {
		edit(&item)
	}
	return item
}

func TestSubagentPhaseAndStatusLine(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name   string
		meta   RowMeta
		phase  string
		line   string
		danger bool
	}{
		{statusRunning, RowMeta{Status: statusRunning}, PhaseRunning, "", false},
		{statusPending, RowMeta{Status: statusPending}, PhaseRunning, "", false},
		{"background with tally, time and tool", RowMeta{Status: statusRunning, Background: true, StepCount: 12, DurationMillis: 182000, Tool: toolBash}, PhaseBackground, "In background · 12 steps · 3m 2s · Bash", false},
		{"one step in the singular", RowMeta{Status: statusRunning, Background: true, StepCount: 1}, PhaseBackground, "In background · 1 step", false},
		{"background with nothing known yet", RowMeta{Status: statusPending, Background: true}, PhaseBackground, "In background", false},
		{"finished without the last tool", RowMeta{Status: statusSucceeded, Background: true, StepCount: 7, DurationMillis: 93000, Tool: toolBash}, PhaseFinished, "Finished · 7 steps · 1m 33s", false},
		{statusFailed, RowMeta{Status: statusFailed, StepCount: 2}, PhaseFailed, "Failed · 2 steps", true},
		{"stopped", RowMeta{Status: "cancelled", Background: true}, PhaseStopped, "Stopped", false},
		{"ended", RowMeta{Status: outcomeUnknown, Background: true}, PhaseEnded, "Ended", false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			item := RowItem{Kind: Subagent, Meta: tt.meta}
			if got := SubagentPhase(&item); got != tt.phase {
				t.Fatalf("phase %q, want %q", got, tt.phase)
			}
			line, danger, ok := subagentStatusLine(&item)
			if line != tt.line || danger != tt.danger || ok != (tt.line != "") {
				t.Fatalf("line %q danger %v ok %v", line, danger, ok)
			}
		})
	}
	task := RowItem{Kind: ToolCall, Meta: RowMeta{Tool: toolTask, Status: statusRunning}}
	if SubagentPhase(&task) != "" {
		t.Fatal("a Task tool call of an older vendor is not a subagent item")
	}
}

func TestExtractSubagentsGroupsChildrenAndSortsActiveFirst(t *testing.T) {
	t.Parallel()
	items := []RowItem{
		subagentItem("sa-done", 1, func(i *RowItem) {
			i.Meta.TaskID, i.Meta.StepCount, i.Meta.DurationMillis = taskOne, 2, 1500
			i.View = RowView{Title: "Explore auth", Input: "Find auth handlers", Text: "Done report"}
		}),
		childOf("child-1", ToolCall, 2, taskOne, func(i *RowItem) { i.Meta.Tool, i.View.Title = toolRead, "Read auth.ts" }),
		subagentItem("sa-bg", 3, func(i *RowItem) {
			i.Meta = RowMeta{Status: statusRunning, Background: true, TaskID: "task-2", StepCount: 4, Tool: toolBash}
			i.View = RowView{Title: "Run test suite", Input: "Run go test ./..."}
		}),
		childOf("child-2", ToolCall, 4, "task-2", func(i *RowItem) { i.Meta.Tool, i.Meta.Status, i.View.Title = toolBash, statusRunning, cmdGoTest }),
	}
	view := ExtractSubagents(items, 0)
	if len(view.Runs) != 2 || view.Runs[0].ID != "sa-bg" || view.Runs[1].ID != "sa-done" {
		t.Fatalf("runs %+v", view.Runs)
	}
	assertBackgroundRun(t, &view.Runs[0])
	assertFinishedRun(t, &view.Runs[1])
}

func assertBackgroundRun(t *testing.T, bg *SubagentRun) {
	t.Helper()
	if bg.Phase != PhaseBackground || !slices.Equal(bg.ChildIDs, []string{"child-2"}) || !slices.Equal(bg.RunningSteps, []string{"child-2"}) {
		t.Fatalf("background run %+v", bg)
	}
	if bg.StatusLine != "Running go test ./..." {
		t.Fatalf("the status line names the step in progress: %q", bg.StatusLine)
	}
	if bg.Now == nil || bg.Now.Mode != modeStep {
		t.Fatalf("the Now bar belongs to an active run: %+v", bg.Now)
	}
}

func assertFinishedRun(t *testing.T, done *SubagentRun) {
	t.Helper()
	if done.Phase != PhaseFinished || done.Output != "Done report" || !slices.Equal(done.ChildIDs, []string{"child-1"}) || done.StatusLine != "Finished · 2 steps · 2s" {
		t.Fatalf("finished run %+v", done)
	}
	if done.Now != nil {
		t.Fatalf("a finished run has no Now bar: %+v", done.Now)
	}
}

func TestExtractSubagentsMatchesByParentIDAndCountsWorkSteps(t *testing.T) {
	t.Parallel()
	const parent = "toolu-parent-1"
	items := []RowItem{
		subagentItem(parent, 1, func(i *RowItem) { i.Meta.Status, i.View.Title = statusRunning, "Foreground worker" }),
		childOf("empty-thought", Reasoning, 2, parent, nil),
		childOf("child-thought", Reasoning, 3, parent, func(i *RowItem) { i.Meta.ReasoningState, i.View.Text = statePlain, "Checking adapter files" }),
		childOf("child-tool", ToolCall, 4, parent, func(i *RowItem) { i.Meta.Tool, i.View.Title = toolGrep, toolGrep }),
		childOf("child-msg", AssistantMessage, 5, parent, func(i *RowItem) { i.View.Text = "Found two matches." }),
	}
	view := ExtractSubagents(items, 0)
	if len(view.Runs) != 1 || !slices.Equal(view.Runs[0].ChildIDs, []string{"child-thought", "child-tool", "child-msg"}) || view.Runs[0].StepCount != 1 {
		t.Fatalf("runs %+v", view.Runs)
	}
	if view.Runs[0].StatusLine != "Running · 1 step" {
		t.Fatalf("status line %q", view.Runs[0].StatusLine)
	}
}

func TestSubagentsHeaderSummary(t *testing.T) {
	t.Parallel()
	mk := func(id, status, title string) RowItem {
		return subagentItem(id, 1, func(i *RowItem) { i.Meta.Status, i.View.Title = status, title })
	}
	view := ExtractSubagents([]RowItem{mk("sa-1", statusSucceeded, "Audit OAuth"), mk("sa-2", statusFailed, "Check guard")}, 0)
	if view.Total != 2 || view.ActiveCount != 0 || view.Failed != 1 || view.Headline != "Check guard" {
		t.Fatalf("summary %+v", view)
	}
	if view.Tooltip != "Check guard · 2 total, 1 failed" || view.AriaLabel != "2 subagents, 1 failed. Open subagents" {
		t.Fatalf("tooltip %q aria %q", view.Tooltip, view.AriaLabel)
	}
	if empty := ExtractSubagents(nil, 0); empty.Total != 0 || empty.Headline != "" || empty.Tooltip != "" {
		t.Fatalf("empty %+v", empty)
	}
	active := ExtractSubagents([]RowItem{mk("a", statusRunning, "Explore the repo")}, 0)
	if active.Tooltip != "Explore the repo · 1 running, 1 total" || active.AriaLabel != "1 running subagent, 1 total. Open subagents" {
		t.Fatalf("active tooltip %q aria %q", active.Tooltip, active.AriaLabel)
	}
}

func TestSubagentAvatars(t *testing.T) {
	t.Parallel()
	items := make([]RowItem, 0, 5)
	for n := range 5 {
		id := string(rune('a' + n))
		items = append(items, subagentItem(id, uint64(n+1), func(i *RowItem) { i.Meta.Status, i.View.Title = statusSucceeded, "x"+id }))
	}
	items[1].Meta.Status = statusFailed
	items[4].Meta.Status = statusRunning
	view := ExtractSubagents(items, 0)
	if view.Overflow != 2 || view.OverflowLabel != "+2" {
		t.Fatalf("overflow %d %q", view.Overflow, view.OverflowLabel)
	}
	got := make([]string, len(view.Runs))
	for i, run := range view.Runs {
		got[i] = run.Avatar.Status
	}
	if want := []string{"active", avatarNone, avatarNone, "danger", avatarNone}; !slices.Equal(got, want) {
		t.Fatalf("avatar statuses %v, want %v", got, want)
	}
	if again := ExtractSubagents(items, 0); again.Runs[0].Avatar != view.Runs[0].Avatar {
		t.Fatal("a run keeps its tint")
	}
	for title, want := range map[string]string{"explore": "E", "  9 lives": "9", "!!!": "", "ß": "ß"} {
		if got := initialOf(title); got != want {
			t.Errorf("initialOf(%q) = %q, want %q", title, got, want)
		}
	}
}

func TestNowBar(t *testing.T) {
	t.Parallel()
	bash := func(id, command, status string) RowItem {
		return RowItem{ID: id, Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: status}, View: RowView{Input: `{"command":"` + command + `"}`}}
	}
	waiting := RowItem{ID: "w", Kind: ToolCall, Meta: RowMeta{Tool: toolBash, Status: statusWaiting, RequestKind: "approval"}, View: RowView{Title: "rm -rf x"}}
	specsOf := func(items ...*RowItem) map[string]RowSpec {
		out := map[string]RowSpec{}
		for _, item := range items {
			out[item.ID] = InspectRow(item)
		}
		return out
	}
	one, two := bash("1", cmdGoTest, statusRunning), bash("2", "ls", statusRunning)
	tests := []struct {
		name  string
		phase string
		steps []*RowItem
		want  *NowBar
	}{
		{"not active", PhaseFinished, []*RowItem{&one}, nil},
		{"idle foreground", PhaseRunning, nil, &NowBar{Mode: "idle", Label: labelThinking, Tooltip: labelThinking}},
		{"idle background", PhaseBackground, nil, &NowBar{Mode: "idle", Label: "Waiting for the next step", Tooltip: "Waiting for the next step"}},
		{"one step", PhaseRunning, []*RowItem{&one}, &NowBar{Mode: modeStep, Label: labelRunning, Object: cmdGoTest, Tooltip: "Running go test ./..."}},
		{"the newest of two", PhaseRunning, []*RowItem{&one, &two}, &NowBar{Mode: modeStep, Label: labelRunning, Object: "ls", More: 1, MoreLabel: "+1 running", Tooltip: "Running ls\n+1 running"}},
		{"a step that waits outranks the others", PhaseBackground, []*RowItem{&waiting, &two}, &NowBar{Mode: modeStep, Warning: true, Label: "Waiting for approval", Object: "rm -rf x", More: 1, MoreLabel: "+1 running", Tooltip: "Waiting for approval rm -rf x\n+1 running"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if diff := cmp.Diff(tt.want, nowBar(tt.phase, tt.steps, specsOf(&one, &two, &waiting))); diff != "" {
				t.Fatalf("bar mismatch (-want +got):\n%s", diff)
			}
		})
	}
}
