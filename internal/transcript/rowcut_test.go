package transcript

import "testing"

const (
	idWork1  = "w1"
	idWork2  = "w2"
	idThink  = "th"
	idUsage  = "us"
	idReply  = "as"
	idPrompt = "u1"
	idHeadW  = "w0"
	turnA    = "turn-a"
)

// cutItem is one item of the cut turn, with the metadata the head walk reads.
func cutItem(id string, kind Kind, meta *RowMeta) RowItem {
	return RowItem{ID: id, TurnID: turnA, Kind: kind, Meta: *meta}
}

func TestCutHeadWalksBackThroughTheRunOfOneGroup(t *testing.T) {
	t.Parallel()
	bash := &RowMeta{Tool: toolBash, Status: statusSucceeded}
	window := []RowItem{cutItem("w-in", ToolCall, bash)}
	tests := []struct {
		name  string
		older []RowItem
		want  string
	}{
		{"nothing before the window", nil, ""},
		{"a message ends the walk at once", []RowItem{cutItem(idReply, AssistantMessage, &RowMeta{})}, ""},
		{"work and thoughts back to a message", []RowItem{
			cutItem(idPrompt, UserMessage, &RowMeta{}),
			cutItem(idHeadW, ToolCall, bash),
			cutItem(idThink, Reasoning, &RowMeta{}),
			cutItem(idWork1, ToolCall, bash),
			cutItem(idUsage, Usage, &RowMeta{}),
			cutItem(idWork2, Command, bash),
		}, idHeadW},
		{"a thought before the first work item is not the head", []RowItem{
			cutItem(idPrompt, UserMessage, &RowMeta{}), cutItem(idThink, Reasoning, &RowMeta{}), cutItem(idWork1, ToolCall, bash),
		}, idWork1},
		{"a message between two runs cuts the earlier one off", []RowItem{
			cutItem(idHeadW, ToolCall, bash), cutItem(idReply, AssistantMessage, &RowMeta{}), cutItem(idWork1, ToolCall, bash),
		}, idWork1},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			projection := Project(window, &ProjectOptions{PartialTurn: true, Older: tt.older})
			want := "w-in"
			if tt.want != "" {
				want = tt.want
			}
			if got := projection.Rows[0].Key; got != "work:"+want {
				t.Fatalf("group key = %q, want work:%s", got, want)
			}
		})
	}
}

// N8: the head follows the rows' own rules. A child whose parent is outside the window and a notice that
// carries a task id do not join the group, so they cannot be its head.
func TestCutHeadUsesTheBuildersSkipRules(t *testing.T) {
	t.Parallel()
	bash := &RowMeta{Tool: toolBash, Status: statusSucceeded}
	nested := &RowMeta{Tool: toolBash, Status: statusSucceeded, TaskID: taskOne}
	window := []RowItem{cutItem("w-in", ToolCall, bash)}
	known := map[string]string{taskOne: "sa-out"}
	tests := []struct {
		name  string
		older []RowItem
		known map[string]string
		want  string
	}{
		{"a child of a known parent outside the window is no head", []RowItem{
			cutItem(idWork1, ToolCall, bash), cutItem(idHeadW, ToolCall, nested),
		}, known, idWork1},
		{"a child with no known parent is plain work", []RowItem{
			cutItem(idWork1, ToolCall, bash), cutItem(idHeadW, ToolCall, nested),
		}, nil, idWork1},
		{"a notice with a task id belongs to a subagent and does not end the walk", []RowItem{
			cutItem(idWork1, ToolCall, bash), cutItem("note", Notice, &RowMeta{Code: "x", TaskID: taskOne}), cutItem(idWork2, ToolCall, bash),
		}, known, idWork1},
		{"a plain notice ends the walk", []RowItem{
			cutItem(idWork1, ToolCall, bash), cutItem("note", Notice, &RowMeta{Code: "x"}), cutItem(idWork2, ToolCall, bash),
		}, known, idWork2},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			projection := Project(window, &ProjectOptions{PartialTurn: true, Older: tt.older, KnownParents: tt.known})
			if got := projection.Rows[0].Key; got != "work:"+tt.want {
				t.Fatalf("group key = %q, want work:%s", got, tt.want)
			}
		})
	}
}

func TestOpenTailTurnHasNoFooter(t *testing.T) {
	t.Parallel()
	items := []RowItem{
		{ID: idWork2, TurnID: turnA, Kind: ToolCall, Sequence: 9, Meta: RowMeta{Tool: toolBash, Status: statusSucceeded}},
		{ID: idReply, TurnID: turnA, Kind: AssistantMessage, Sequence: 10, Meta: RowMeta{Model: "m"}},
	}
	if got := Project(items, &ProjectOptions{OpenTailTurn: true}).Rows[1].Footer; got != "" {
		t.Fatalf("a turn that goes on in the next page has no footer, got %q", got)
	}
	if got := Project(items, &ProjectOptions{}).Rows[1].Footer; got == "" {
		t.Fatal("a finished turn keeps its footer")
	}
}

func TestProjectKeysACutGroupByItsTrueHeadAndLeavesTheFooterOut(t *testing.T) {
	t.Parallel()
	items := []RowItem{
		{ID: idWork2, TurnID: turnA, Kind: ToolCall, Sequence: 9, Meta: RowMeta{Tool: toolBash, Status: statusSucceeded}},
		{ID: idReply, TurnID: turnA, Kind: AssistantMessage, Sequence: 10, Meta: RowMeta{Model: "m"}},
	}
	cut := Project(items, &ProjectOptions{PartialTurn: true, Older: []RowItem{cutItem(idHeadW, ToolCall, &RowMeta{Tool: toolBash})}})
	if cut.Rows[0].Key != "work:"+idHeadW {
		t.Fatalf("cut group key = %q, want work:%s", cut.Rows[0].Key, idHeadW)
	}
	if cut.Rows[1].Footer != "" {
		t.Fatalf("a partial turn has no footer, got %q", cut.Rows[1].Footer)
	}
	whole := Project(items, &ProjectOptions{})
	if whole.Rows[0].Key != "work:"+idWork2 || whole.Rows[1].Footer == "" {
		t.Fatalf("a whole turn keeps its own keys and footer: %q %q", whole.Rows[0].Key, whole.Rows[1].Footer)
	}
}

func TestProjectSkipsChildrenOfKnownParentsOutsideTheWindow(t *testing.T) {
	t.Parallel()
	child := RowItem{ID: idWork1, TurnID: turnA, Kind: ToolCall, Meta: RowMeta{Tool: toolBash, TaskID: taskOne}}
	alone := Project([]RowItem{child}, &ProjectOptions{})
	if len(alone.Rows) != 1 {
		t.Fatalf("a child with no known parent is a row of its own, got %d rows", len(alone.Rows))
	}
	known := Project([]RowItem{child}, &ProjectOptions{KnownParents: map[string]string{taskOne: "sa-out"}})
	if len(known.Rows) != 0 {
		t.Fatalf("a child of a known parent outside the window is not a row, got %+v", known.Rows)
	}
}

func TestUnsafeCodeChangeLinkIsBlanked(t *testing.T) {
	t.Parallel()
	item := RowItem{Kind: Notice, Meta: RowMeta{Code: "code_change_published"}, View: RowView{Text: "x", Link: "http://evil.example/x"}}
	if got := summarizeCodeChange(&item); got.Link != "" || got.Text != "x" {
		t.Fatalf("an unsafe link is blanked, the text kept: %+v", got)
	}
}
