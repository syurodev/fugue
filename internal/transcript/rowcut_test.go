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

func TestGroupHeadWalksBackThroughTheRunOfOneGroup(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name  string
		older []RowItem
		want  string
	}{
		{"nothing before the window", nil, ""},
		{"a message ends the walk at once", []RowItem{{ID: idReply, Kind: AssistantMessage}}, ""},
		{"work and thoughts back to a message", []RowItem{
			{ID: idPrompt, Kind: UserMessage},
			{ID: idHeadW, Kind: ToolCall},
			{ID: idThink, Kind: Reasoning},
			{ID: idWork1, Kind: ToolCall},
			{ID: idUsage, Kind: Usage},
			{ID: idWork2, Kind: Command},
		}, idHeadW},
		{"a thought before the first work item is not the head", []RowItem{
			{ID: idPrompt, Kind: UserMessage}, {ID: idThink, Kind: Reasoning}, {ID: idWork1, Kind: ToolCall},
		}, idWork1},
		{"a message between two runs cuts the earlier one off", []RowItem{
			{ID: idHeadW, Kind: ToolCall}, {ID: idReply, Kind: AssistantMessage}, {ID: idWork1, Kind: ToolCall},
		}, idWork1},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := GroupHead(tt.older); got != tt.want {
				t.Fatalf("head = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestProjectKeysACutGroupByItsTrueHeadAndLeavesTheFooterOut(t *testing.T) {
	t.Parallel()
	items := []RowItem{
		{ID: idWork2, TurnID: turnA, Kind: ToolCall, Sequence: 9, Meta: RowMeta{Tool: toolBash, Status: statusSucceeded}},
		{ID: idReply, TurnID: turnA, Kind: AssistantMessage, Sequence: 10, Meta: RowMeta{Model: "m"}},
	}
	cut := Project(items, ProjectOptions{PartialTurn: true, HeadID: idHeadW})
	if cut.Rows[0].Key != "work:"+idHeadW {
		t.Fatalf("cut group key = %q, want work:%s", cut.Rows[0].Key, idHeadW)
	}
	if cut.Rows[1].Footer != "" {
		t.Fatalf("a partial turn has no footer, got %q", cut.Rows[1].Footer)
	}
	whole := Project(items, ProjectOptions{})
	if whole.Rows[0].Key != "work:"+idWork2 || whole.Rows[1].Footer == "" {
		t.Fatalf("a whole turn keeps its own keys and footer: %q %q", whole.Rows[0].Key, whole.Rows[1].Footer)
	}
}

func TestProjectSkipsChildrenOfKnownParentsOutsideTheWindow(t *testing.T) {
	t.Parallel()
	child := RowItem{ID: idWork1, TurnID: turnA, Kind: ToolCall, Meta: RowMeta{Tool: toolBash, TaskID: taskOne}}
	alone := Project([]RowItem{child}, ProjectOptions{})
	if len(alone.Rows) != 1 {
		t.Fatalf("a child with no known parent is a row of its own, got %d rows", len(alone.Rows))
	}
	known := Project([]RowItem{child}, ProjectOptions{KnownParents: map[string]string{taskOne: "sa-out"}})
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
