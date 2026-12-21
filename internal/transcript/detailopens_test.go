package transcript

import "testing"

// openCase is one stored item at a state, with the text and input the host would read for its detail.
type openCase struct {
	name        string
	item        RowItem
	text, input string
}

func allKinds() []Kind {
	return []Kind{
		UserMessage, AssistantMessage, Reasoning, ToolCall, FileChange, Approval, Plan, Subagent, Command,
		TeamProposal, TaskLink, Usage, Quota, Notice, TurnDiff,
	}
}

func openCases() []openCase {
	failed := RowMeta{Tool: tBash, Status: statusFailed}
	return []openCase{
		{name: "user message", item: RowItem{Kind: UserMessage}, text: textHello},
		{name: "empty message", item: RowItem{Kind: AssistantMessage}},
		{name: "assistant message", item: RowItem{Kind: AssistantMessage}, text: "finished"},
		{name: "a thought", item: RowItem{Kind: Reasoning, Meta: RowMeta{ReasoningState: statePlain}}, text: "hmm"},
		{name: "empty thought", item: RowItem{Kind: Reasoning, Meta: RowMeta{ReasoningState: statePlain}}},
		{name: "redacted thought", item: RowItem{Kind: Reasoning, Meta: RowMeta{ReasoningState: ReasoningRedacted}}, text: "sig"},
		{name: "bash with output", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tBash, Status: statusSucceeded}}, text: textOut, input: cmdEcho},
		{name: "bash with a command only", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tBash, Status: statusSucceeded}}, input: cmdEcho},
		{name: "bash that failed", item: RowItem{Kind: ToolCall, Meta: failed}, text: textBoom, input: cmdEcho},
		{name: "running bash", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tBash, Status: statusRunning}}, input: cmdEcho},
		{name: "tool with nothing", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tRead, Status: statusSucceeded}}},
		{name: "read with output", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tRead, Status: statusSucceeded}}, text: "x", input: `{"file_path":"a"}`},
		{name: "edit with output", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tEdit, Status: statusSucceeded}}, text: diffOut},
		{name: "edit with input only", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tEdit, Status: statusSucceeded}}, input: `{"file_path":"a"}`},
		{name: "search with input only", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tGrep, Status: statusSucceeded}}, input: `{"pattern":"a"}`},
		{name: "fetch with input only", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tFetch, Status: statusSucceeded}}, input: `{"url":"https://example.com"}`},
		{name: "mcp failed without output", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tMCP, Status: statusFailed}}},
		{name: "mcp json", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tMCP, Status: statusSucceeded}}, text: jsonA1},
		{name: "waiting tool", item: RowItem{Kind: ToolCall, Meta: RowMeta{Tool: tBash, Status: statusWaiting}}, text: "x", input: cmdEcho},
		{name: "file change", item: RowItem{Kind: FileChange, Meta: RowMeta{ChangeKind: changeModify}, View: RowView{Title: fileA}}, text: diffOut},
		{name: "huge file change", item: RowItem{Kind: FileChange, Meta: RowMeta{ChangeKind: changeModify}, View: RowView{Title: fileA, Truncated: true}}, text: diffOut},
		{name: "renamed file", item: RowItem{Kind: FileChange, Meta: RowMeta{ChangeKind: "rename"}, View: RowView{Title: "b.go", Input: fileA}}},
		{name: "deleted file", item: RowItem{Kind: FileChange, Meta: RowMeta{ChangeKind: "delete"}, View: RowView{Title: fileA}}, text: "gone"},
		{name: "approval waiting", item: RowItem{Kind: Approval}, text: "run it?"},
		{name: "approval decided", item: RowItem{Kind: Approval, Meta: RowMeta{Decision: "approved"}}, text: "run it?"},
		{name: "plan", item: RowItem{Kind: Plan}, text: "one\ntwo"},
		{name: "subagent with a report", item: RowItem{Kind: Subagent, Meta: RowMeta{Status: statusSucceeded}}, text: "report"},
		{name: "subagent without a report", item: RowItem{Kind: Subagent, Meta: RowMeta{Status: statusRunning}}},
		{name: "command", item: RowItem{Kind: Command, Meta: RowMeta{Status: statusSucceeded}, View: RowView{Title: "/review"}}, text: "/review now"},
		{name: "team proposal", item: RowItem{Kind: TeamProposal}, text: "plan"},
		{name: "task link", item: RowItem{Kind: TaskLink}, text: "summary"},
		{name: "usage", item: RowItem{Kind: Usage}},
		{name: "quota", item: RowItem{Kind: Quota}},
		{name: "turn diff", item: RowItem{Kind: TurnDiff, Meta: RowMeta{FilesModified: 2}}},
		{name: "plain notice", item: RowItem{Kind: Notice, Meta: RowMeta{Code: "info"}}, text: "note"},
		{name: "hook with output", item: RowItem{Kind: Notice, Meta: RowMeta{Code: codeHook}, View: RowView{Hook: &RowHook{Name: "h", Answered: true}}}, text: textOut},
		{name: "hook without output", item: RowItem{Kind: Notice, Meta: RowMeta{Code: codeHook}, View: RowView{Hook: &RowHook{Name: "h", Answered: true}}}},
		{name: "compaction", item: RowItem{Kind: Notice, Meta: RowMeta{Code: codeCompact}}, text: "Context compacted\n\nbody"},
		{name: compactingText, item: RowItem{Kind: Notice, Meta: RowMeta{Code: "status"}}, text: compactingText},
		{name: "vendor exit", item: RowItem{Kind: Notice, Meta: RowMeta{Code: codeExit}}, text: "exited\n\ntail"},
		{name: "vendor exit without a tail", item: RowItem{Kind: Notice, Meta: RowMeta{Code: codeExit}}, text: "exited"},
		{name: "streaming message", item: RowItem{Kind: AssistantMessage, Streaming: true}, text: "typing"},
		{name: "streaming tool", item: RowItem{Kind: ToolCall, Streaming: true, Meta: RowMeta{Tool: tBash, Status: statusRunning}}, text: textOut, input: cmdEcho},
		{name: "code change", item: RowItem{Kind: Notice, Meta: RowMeta{Code: "code_change_published"}}, text: "Opened a PR"},
	}
}

// The detail and the row agree: a row that opens has a body, a row that does not open is not openable. The
// row's side is read the way a window reads it, through the projection, from the same view the text came from.
func TestDetailOpensAgreeWithTheRowSpec(t *testing.T) {
	t.Parallel()
	seen := map[Kind]bool{}
	for _, tc := range openCases() {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := tc.item
			item.ID, item.TurnID, item.Sequence, item.Revision = "x", "t", 1, 1
			item.View.Text, item.View.Input = tc.text, first(item.View.Input, tc.input)
			if item.View.Truncated {
				item.View.Text = ""
			}
			projection := Project([]RowItem{item}, &ProjectOptions{NoFooters: true})
			opens := projection.Specs["x"].Opens
			detail, ok := BuildDetail(&DetailSource{Item: &item, Text: tc.text, Input: tc.input})
			if opens != ok {
				t.Fatalf("the row opens = %v, the detail is = %v (%+v)", opens, ok, detail)
			}
			if opens && !detail.HasBody() {
				t.Fatalf("a row that opens has no body: %+v", detail)
			}
		})
		seen[tc.item.Kind] = true
	}
	for _, kind := range allKinds() {
		if !seen[kind] {
			t.Errorf("no case covers the kind %s", kind)
		}
	}
}
