package transcript

import (
	"slices"
	"testing"
)

func project(items ...RowItem) Projection { return Project(items, &ProjectOptions{}) }

func entryKinds(p *Projection, g *Group) []string {
	out := make([]string, len(g.Entries))
	for i := range g.Entries {
		entry := &g.Entries[i]
		out[i] = "summary"
		if !entry.Summary {
			out[i] = string(findKind(p, entry.ItemID))
		}
	}
	return out
}

func findKind(p *Projection, id string) Kind {
	if p.Specs[id].Detail.Reasoning != nil {
		return Reasoning
	}
	return ToolCall
}

func TestReasoningInsideTheRowsOfATurn(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name  string
		build func(b *rowBuilderT) []RowItem
		want  []string
		size  int
	}{
		{"leading thought stands before the group", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.thought("Check git.go first.", nil), b.bash("t1"), b.bash("t1")}
		}, []string{RowReasoning, RowWork}, 2},
		{"a turn that only thinks and answers is unchanged", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.thought("Easy one.", nil), b.message()}
		}, []string{RowReasoning, RowAssistant}, 0},
		{"a thought with no work after it leaves the group behind it", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), b.bash("t1"), b.thought("Now I can answer.", nil), b.message()}
		}, []string{RowWork, RowReasoning, RowAssistant}, 2},
		{"a thought with text folds into the group", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), b.bash("t1"), b.thought("Why the second run failed.", nil), b.bash("t1"), b.bash("t1")}
		}, []string{RowWork}, 5},
		{"a redacted thought stays inside the group", func(b *rowBuilderT) []RowItem {
			redacted := b.thought("", func(i *RowItem) { i.Meta.ReasoningState, i.Meta.DurationMillis = stateRedacted, 0 })
			return []RowItem{b.bash("t1"), redacted, b.bash("t1")}
		}, []string{RowWork}, 3},
		{"a turn boundary inside a run closes the group", func(b *rowBuilderT) []RowItem {
			second := b.thought("Second turn.", func(i *RowItem) { i.TurnID = "t2" })
			return []RowItem{b.bash("t1"), second, b.bash("t2"), b.bash("t2")}
		}, []string{RowWork, RowReasoning, RowWork}, 1},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			p := project(tt.build(&rowBuilderT{})...)
			if got := rowTypes(p.Rows); !slices.Equal(got, tt.want) {
				t.Fatalf("rows %v, want %v", got, tt.want)
			}
			if tt.size > 0 {
				if got := len(group(t, &p.Rows[len(p.Rows)-len(tt.want)+slices.Index(tt.want, RowWork)]).ItemIDs); got != tt.size && tt.size != 1 {
					t.Fatalf("group size %d, want %d", got, tt.size)
				}
			}
		})
	}
}

func TestTheLadderTurnFromTheHostLog(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	turn := make([]RowItem, 0, 18)
	for range 5 {
		turn = append(turn, b.empty(), b.bash("t1"))
	}
	turn = append(turn, b.message(), b.bash("t1"), b.bash("t1"), b.empty(), b.bash("t1"), b.bash("t1"), b.empty(), b.message())
	p := project(turn...)
	if got := rowTypes(p.Rows); !slices.Equal(got, []string{RowWork, RowAssistant, RowWork, RowAssistant}) {
		t.Fatalf("rows %v", got)
	}
	if got := len(group(t, &p.Rows[0]).ItemIDs); got != 5 {
		t.Fatalf("first group has %d items", got)
	}
	// The empty thought between the Bash calls neither shows nor splits the run of four.
	second := group(t, &p.Rows[2])
	if len(second.Entries) != 1 || !second.Entries[0].Summary || second.Entries[0].Label != labelRan4 {
		t.Fatalf("second group entries %+v", second.Entries)
	}
}

func TestAThoughtWithTextEndsASummaryRun(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	p := project(b.bash("t1"), b.bash("t1"), b.thought("Why.", nil), b.bash("t1"), b.bash("t1"))
	g := group(t, &p.Rows[0])
	if got := entryKinds(&p, g); !slices.Equal(got, []string{string(ToolCall), string(ToolCall), string(Reasoning), string(ToolCall), string(ToolCall)}) {
		t.Fatalf("entries %v", got)
	}
}

func TestEmptyThoughtRules(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	streaming := b.empty()
	streaming.Streaming = true
	tests := []struct {
		name string
		item RowItem
		want bool
	}{
		{"finished and silent", b.empty(), true},
		{stateRedacted, b.thought("", func(i *RowItem) { i.Meta.ReasoningState, i.Meta.DurationMillis = stateRedacted, 0 }), false},
		{"has a duration", b.thought("", func(i *RowItem) { i.Meta.DurationMillis = 3000 }), false},
		{nameStreaming, streaming, false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := IsEmptyReasoning(&tt.item); got != tt.want {
				t.Fatalf("IsEmptyReasoning = %v, want %v", got, tt.want)
			}
		})
	}
	bash := b.bash("t1")
	specs := map[string]RowSpec{bash.ID: InspectRow(&bash), streaming.ID: InspectRow(&streaming)}
	if got := currentStep([]*RowItem{&bash, &streaming}, specs); got != labelThinking {
		t.Fatalf("a streaming thought names the step: %q", got)
	}
}

func TestItemsThatDrawNothingDoNotSplitAGroup(t *testing.T) {
	t.Parallel()
	invisible := func(b *rowBuilderT, kind Kind, modified int64) RowItem {
		return b.make("i", kind, func(i *RowItem) { i.Meta.FilesModified = modified })
	}
	tests := []struct {
		name  string
		build func(b *rowBuilderT) []RowItem
		want  []string
	}{
		{"tool, quota, quota, tool", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), invisible(b, Quota, 0), invisible(b, Quota, 0), b.bash("t1"), b.message()}
		}, []string{RowWork, RowAssistant}},
		{"tool, usage, tool", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), invisible(b, Usage, 0), b.bash("t1")}
		}, []string{RowWork}},
		{"tool, empty turn_diff, tool", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), invisible(b, TurnDiff, 0), b.bash("t1")}
		}, []string{RowWork}},
		{"a turn_diff with edits splits", func(b *rowBuilderT) []RowItem {
			return []RowItem{b.bash("t1"), invisible(b, TurnDiff, 2), b.bash("t1")}
		}, []string{RowWork, RowOther, RowWork}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			p := project(tt.build(&rowBuilderT{})...)
			if got := rowTypes(p.Rows); !slices.Equal(got, tt.want) {
				t.Fatalf("rows %v, want %v", got, tt.want)
			}
		})
	}
}

func TestSubagentChildrenNeverLeakIntoTheLeadRows(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	parent := b.make(idSubagent, Subagent, func(i *RowItem) {
		i.ID, i.Meta.Status, i.Meta.Background, i.Meta.TaskID = idSubagent, statusRunning, true, "agent-1"
	})
	child := func(id string, kind Kind, edit func(*RowItem)) RowItem {
		return b.make(id, kind, func(i *RowItem) {
			i.ID, i.Meta.TaskID = id, idSubagent
			edit(i)
		})
	}
	thought := child("sa-thought-1", Reasoning, func(i *RowItem) { i.Meta.ReasoningState, i.View.Text = statePlain, "Planning search" })
	msg := child("sa-msg-1", AssistantMessage, func(i *RowItem) { i.View.Text = "Scanning src/" })
	sameTurn := child("sa-tool-1", ToolCall, func(i *RowItem) { i.Meta.Tool = toolGrep })
	lateTool := child("sa-tool-2", ToolCall, func(i *RowItem) { i.Meta.Tool = toolBash })
	p := project(parent, thought, msg, sameTurn, b.message(), lateTool)
	if got := rowTypes(p.Rows); !slices.Equal(got, []string{RowWork, RowAssistant}) {
		t.Fatalf("rows %v", got)
	}
	entries := group(t, &p.Rows[0]).Entries
	if len(entries) != 1 || entries[0].Key != idSubagent || !slices.Equal(entries[0].Children, []string{"sa-tool-1"}) {
		t.Fatalf("entries %+v", entries)
	}
	if spec := p.Specs[idSubagent]; spec.Tally != 0 || spec.StatusLine != "In background" {
		t.Fatalf("a background run reads its status line and has no step badge: %+v", spec)
	}
	foreground := parent
	foreground.Meta.Background = false
	if spec := Project([]RowItem{foreground, sameTurn}, &ProjectOptions{}).Specs[idSubagent]; spec.Tally != 1 {
		t.Fatalf("the nested step of a foreground run shows as the step badge: %+v", spec)
	}
}

func TestOrphanChildMessagesStayOutOfTheLeadRows(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	msg := b.make("orphan-msg", AssistantMessage, func(i *RowItem) { i.Meta.TaskID = "toolu-missing" })
	thought := b.make("orphan-thought", Reasoning, func(i *RowItem) {
		i.Meta.TaskID, i.Meta.ReasoningState, i.View.Text = "toolu-missing", statePlain, "child thought"
	})
	if got := rowTypes(project(msg, thought, b.message()).Rows); !slices.Equal(got, []string{RowAssistant}) {
		t.Fatalf("rows %v", got)
	}
}

func TestParentSubagentRowsWithChildrenAreNotFolded(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	items := make([]RowItem, 0, 5)
	for n := range 4 {
		task := "task-" + string(rune('1'+n))
		items = append(items, b.make("p", ToolCall, func(i *RowItem) { i.Meta.Tool, i.Meta.TaskID = toolTask, task }))
	}
	child := b.make("c", ToolCall, func(i *RowItem) { i.Meta.Tool, i.Meta.TaskID = toolRead, taskOne })
	p := project(append(items, child)...)
	g := group(t, &p.Rows[0])
	if len(g.Entries) != 4 || g.Entries[0].Summary || !slices.Equal(g.Entries[0].Children, []string{child.ID}) {
		t.Fatalf("entries %+v", g.Entries)
	}
}

func TestCompactionTurns(t *testing.T) {
	t.Parallel()
	notice := func(b *rowBuilderT, code, turn, text string) RowItem {
		return b.make("n", Notice, func(i *RowItem) { i.Meta.Code, i.Meta.Level, i.TurnID, i.View.Text = code, levelInfo, turn, text })
	}
	hook := func(b *rowBuilderT, turn string) RowItem {
		return b.make("h", Notice, func(i *RowItem) {
			i.Meta.Code, i.TurnID, i.View.Text = codeHook, turn, hookOutput
			i.View.Hook = &RowHook{Name: "SessionStart:compact", Event: eventSession, Outcome: "success", Answered: true}
		})
	}
	user := func(b *rowBuilderT, turn string) RowItem {
		return b.make("u", UserMessage, func(i *RowItem) { i.TurnID = turn })
	}
	tests := []struct {
		name  string
		build func(b *rowBuilderT) []RowItem
		want  []string
	}{
		{"a turn that only compacts keeps its hooks as rows", func(b *rowBuilderT) []RowItem {
			return []RowItem{user(b, "t2"), notice(b, "compacted", "t2", "Context compacted (27459 tokens before)"), hook(b, "t2"), hook(b, "t2"), hook(b, "t2")}
		}, []string{RowUser, RowOther, RowOther, RowOther, RowOther}},
		{"a running compaction is a compaction turn too", func(b *rowBuilderT) []RowItem {
			return []RowItem{user(b, "t2"), notice(b, "status", "t2", "compacting"), hook(b, "t2")}
		}, []string{RowUser, RowOther, RowOther}},
		{"a compaction turn that also runs a tool keeps its group", func(b *rowBuilderT) []RowItem {
			return []RowItem{user(b, "t2"), notice(b, "compacted", "t2", ""), hook(b, "t2"), hook(b, "t2"), b.bash("t2"), b.message()}
		}, []string{RowUser, RowOther, RowWork, RowAssistant}},
		{"the startup hooks of a turn that does not compact group", func(b *rowBuilderT) []RowItem {
			return []RowItem{user(b, "t1"), hook(b, "t1"), hook(b, "t1"), b.message()}
		}, []string{RowUser, RowWork, RowAssistant}},
		{"one turn's compaction does not ungroup another's hooks", func(b *rowBuilderT) []RowItem {
			return []RowItem{user(b, "t1"), notice(b, "compacted", "t1", ""), user(b, "t2"), hook(b, "t2"), b.message()}
		}, []string{RowUser, RowOther, RowUser, RowWork, RowAssistant}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := rowTypes(project(tt.build(&rowBuilderT{})...).Rows); !slices.Equal(got, tt.want) {
				t.Fatalf("rows %v, want %v", got, tt.want)
			}
		})
	}
}

func TestGroupHeaderAndDuration(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	first := b.make("b", ToolCall, func(i *RowItem) {
		i.Meta.Tool, i.View.Input = toolBash, cmdLS
		i.CreatedAt, i.UpdatedAt = mustTime(t, "2026-12-06T10:00:00Z"), mustTime(t, "2026-12-06T10:00:05Z")
	})
	last := b.make("b", ToolCall, func(i *RowItem) {
		i.Meta.Tool, i.Meta.Status, i.View.Input = toolBash, statusFailed, cmdLS
		i.CreatedAt, i.UpdatedAt = mustTime(t, "2026-12-06T10:00:10Z"), mustTime(t, "2026-12-06T10:00:19Z")
	})
	g := group(t, &project(first, last).Rows[0])
	if g.Header != "Worked for 19s" || g.DurationMillis != 19000 || g.Failed != 1 || g.Running {
		t.Fatalf("group %+v", g)
	}
	bare := project(b.bash("t1"), b.bash("t1")).Rows[0].Group
	if bare.Header != "Worked" {
		t.Fatalf("a group with no times and no durations reads %q", bare.Header)
	}
}

func TestFoldsGrowWhenAFourthNeighbourArrives(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	items := []RowItem{b.bash("t1"), b.bash("t1"), b.bash("t1")}
	three := project(items...).Rows[0].Group
	if len(three.Entries) != 3 || three.Entries[0].Summary {
		t.Fatalf("three neighbours stay single lines: %+v", three.Entries)
	}
	four := project(append(items, b.bash("t1"))...).Rows[0].Group
	if len(four.Entries) != 1 || four.Entries[0].Label != labelRan4 || four.Entries[0].Key != "sum:"+items[0].ID {
		t.Fatalf("the fold appears with the key of its first item: %+v", four.Entries)
	}
	if project(items...).Rows[0].Key != project(append(items, b.bash("t1"))...).Rows[0].Key {
		t.Fatal("the group key must not change as items arrive")
	}
}

func TestWaitingRowsAreNeverFolded(t *testing.T) {
	t.Parallel()
	b := &rowBuilderT{}
	items := make([]RowItem, 0, 4)
	for range 4 {
		items = append(items, b.make("w", ToolCall, func(i *RowItem) { i.Meta.Tool, i.Meta.RequestKind, i.Meta.Status = toolBash, "approval", statusWaiting }))
	}
	g := group(t, &project(items...).Rows[0])
	if len(g.Entries) != 4 || !g.Running {
		t.Fatalf("entries %+v running %v", g.Entries, g.Running)
	}
}
