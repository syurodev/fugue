package transcript

// The hand-written parity cases: the branches the seeded generators rarely reach.

import (
	"strconv"
	"strings"
	"time"
)

const (
	rustJiraIssue   = `{"key":"AB-12","fields":{"summary":" S SECRET ","status":{"name":"N","statusCategory":{"key":"new"}}}}`
	rustSendMessage = "SendMessage"
	rustRunningTask = "task9"
	rustEndedTask   = "task8"
)

func rustResultTexts() []string {
	return []string{
		`{"error":"boom SECRET"}`, `{"error":"  ","code":7,"details":{"b":1,"a":[1,2,{}]}}`, `{"error":{"message":" m ","code":"E1","data":"d"}}`,
		`{"error":{"z":1,"a":"<&>"},"code":1.5e3,"details":[]}`, `{"error":true,"message":"","content":[{"text":" a "},{"text":""},{"x":1},{"text":"b"}]}`,
		`{"error":0,"message":"zero"}`, `{"error":null,"isError":true,"content":"no"}`, `{"error":false,"isError":false}`,
		`{"isError": true}`, `{"isError":true,"message":"SECRET","code":"SECRET","details":"SECRET"}`, `{"isError":"true"}`,
		`{"message":"m","data":{"k":null}}`, `{"code":{},"details":null,"data":false}`, `{"error":"a"} trailing`, `{"error":"a"}]`,
		rustJiraIssue, `[` + rustJiraIssue + `]`, `{"content":[{"type":"text","text":"not json"},{"type":"text","text":" ` +
			`{\"key\":\"AB-12\",\"fields\":{\"summary\":\"S\",\"status\":{\"name\":\"N\",\"statusCategory\":{\"key\":\"done\"}}}} "}]}`,
		`[[[[` + rustJiraIssue + `]]]]`, `[[[` + rustJiraIssue + `]]]`, `{"fields":{},"content":` + rustJiraIssue + `}`,
		`{"key":"ab-12","fields":{"summary":"S","status":{"name":"N","statusCategory":{"key":"new"}}}}`,
		`[{"a":"SECRET","b":null},{"a":"x\nSECRET","b":true}]`, `[{"SECRET":1}]`, `{"columns":["a","a"],"rows":[{"a":"SECRET"}]}`,
		`{"columns":[],"rows":[]}`, `{"columns":["a"],"rows":[]}`, `{"columns":["a"],"rows":[[1],{"a":1}]}`, `{"columns":["a"],"rows":[1]}`,
		`{"columns":["a",1],"rows":[]}`, `{"columns":["a"],"rows":{}}`, `[{}]`, `[{"a":1},{"b":1}]`, `[{"a":1},2]`, `[]`,
		`{"a":1}`, `"SECRET"`, `12`, "plain SECRET text", "\x1b[31mred SECRET\x1b[0m\nmore",
	}
}

// rustEdgeItems are the detail sources written by hand.
func rustEdgeSources() []*DetailSource {
	var sources []*DetailSource
	add := func(tool, status, input, text string, kind Kind) *DetailSource {
		item := &RowItem{
			ID: "e", TurnID: "t1", Kind: kind, Meta: RowMeta{Tool: tool, Status: status, DurationMillis: 1200},
			View: RowView{Input: input, Text: text}, UpdatedAt: rustEpoch(),
		}
		source := &DetailSource{Item: item, Vendor: "claude", Text: text, Input: input, Redactor: rustMask{}}
		sources = append(sources, source)
		return source
	}
	for _, text := range rustResultTexts() {
		add("mcp__x__list", "succeeded", `{"q":"SECRET"}`, text, ToolCall)
		add("mcp__atlassian__getJiraIssue", "succeeded", `{"issueIdOrKey":" ab-12 "}`, text, ToolCall)
		add("mcp__srv__", "failed", "", text, ToolCall)
	}
	add("mcp__atlassian__getJiraIssue", "succeeded", `{"issueIdOrKey":"AB-99"}`, rustJiraIssue, ToolCall)
	add("mcp__atlassian__getJiraIssue", "succeeded", `{"issueIdOrKey":"not a key"}`, rustJiraIssue, ToolCall)
	for _, age := range []time.Duration{-time.Second, 59 * time.Second, time.Minute, time.Hour, 24 * time.Hour} {
		source := add("mcp__atlassian__getJiraIssue", "succeeded", "", rustJiraIssue, ToolCall)
		source.Now = rustEpoch().Add(age)
	}
	rustVerbSources(add)
	return sources
}

func rustVerbSources(add func(tool, status, input, text string, kind Kind) *DetailSource) {
	// A column named many times makes copies far longer than the source.
	repeated := func(cell, rows int) string {
		row := `{"a":"` + strings.Repeat("w", cell) + `"}`
		return `{"columns":[` + strings.Repeat(`"a",`, 199) + `"a"],"rows":[` + strings.Repeat(row+",", rows-1) + row + "]}"
	}
	add("x", "succeeded", "", repeated(6000, 2), ToolCall)
	add("x", "succeeded", "", repeated(500, 100), ToolCall)
	add("x", "succeeded", "", `{"columns":[`+strings.Repeat(`"n",`, 250)+`"n"],"rows":[[1]]}`, ToolCall)
	add("x", "succeeded", "", "["+strings.Repeat(`{"a":1},`, 120)+`{"a":1}]`, ToolCall)
	add("x", "failed", "", "\n  "+strings.Repeat("é", 600)+"\nsecond", ToolCall)
	add("x", "succeeded", "", strings.Repeat("[", 70)+strings.Repeat("]", 70), ToolCall)
	for _, tool := range rustWords("Read|Grep|LS|Bash|Task|WebFetch|WebSearch|Edit|Write") {
		input := `{"file_path":"SECRET.go","command":"echo SECRET","url":"https://example.com/SECRET","pattern":"p"}`
		add(tool, "succeeded", input, "a.go:12:SECRET\nb.go:99999999999999999999:x\nc.go:3\n\n  d:4:\r\ne::5", ToolCall)
		add(tool, "failed", input, "", ToolCall)
		add(tool, "succeeded", "", "", ToolCall)
		add(tool, "succeeded", "raw input", strings.Repeat("f.go:1\n", 300), ToolCall)
	}
	add("Edit", "succeeded", "", strings.Repeat("+x\n", 100_001), ToolCall).Full = true
	add("Edit", "succeeded", "", "@@ -1 +1 @@\n-a\n+b\n--- a/o\n+++ b/n\n@@ -1 +1 @@\n c\n", ToolCall)
	add("", "succeeded", "old.go", "", FileChange)
	add("", "succeeded", "", "", Command).Item.View.Title = "make test"
	locked := add("", "succeeded", "", "tail", Notice)
	locked.Item.Meta.Code, locked.Item.Locked = codeExit, true
}

// rustEdgeProse are the message texts written by hand.
func rustEdgeProse() []string {
	return []string{
		"![a\tb\u200b  c](/very/long/path/./to/some/deep/dir/a-file-with-a-rather-long-name-that-goes-on-and-on.png)",
		"![" + strings.Repeat("é", 300) + "](x.png) ![](/a.png) ![ ](./b.png) ![alt](https://img.example.com/i.png)",
		"see https://example.com/a(b)). and https://example.com/[x]]!? *https://example.com/_y_*",
		"```\nhttps://in.fence\n`````\n```\nafter https://out.example.com ~~~\n@a/b.go\n~~~",
		"`a.go:5` `a.go:5-9` `a.go:9-5` `a.go:5:7` `a.go:99999999999999999999` `a.go:1-99999999999999999999` `x://y.go`",
		"@a/b.go:3-4. @dir/ @alice @x.go:0 mail@ex.com @./ @/ @a.b, (@src/x.rs)",
		"[t](<https://a.example.com/x y> \"title\") [u](https://b.example.com 'z') [v](  ) [w](<unterminated",
		strings.Repeat("https://e.example.com/", 1) + strings.Repeat("a", 5000),
		strings.Repeat("`f", 3000) + " " + strings.Repeat("[a](", 3000),
	}
}

// rustEdgeCodes are code spans that name, or do not name, a file.
func rustEdgeCodes() []string {
	return []string{
		"a.go:5", "a.go:5-9", "a.go:9-5", "a.go:5:7", "a.go:99999999999999999999", "a.go:1-99999999999999999999", "  src/a.rs  ",
		"Makefile", "v1.2", "x://y.go", "a b.go", strings.Repeat("a", 600) + ".go", "e.g.", "3.14", ".env", "a/b", "foo()",
	}
}

// rustRow makes the next row written by hand.
type rustRow func(kind Kind, edit func(*RowItem)) RowItem

func rustRows() rustRow {
	var n uint64
	return func(kind Kind, edit func(*RowItem)) RowItem {
		n++
		item := RowItem{
			ID: "w" + strconv.FormatUint(n, 10), TurnID: "t1", Kind: kind, Sequence: n, Revision: 1,
			Meta: RowMeta{Status: statusSucceeded},
		}
		if edit != nil {
			edit(&item)
		}
		return item
	}
}

// rustEdgeWindows are the windows written by hand.
func rustEdgeWindows() [][]RowItem {
	row := rustRows()
	folds := rustFoldWindow(row)
	calls := rustCallWindow(row)
	quiet := rustQuietWindow(row)
	long := rustLongWindow(row)
	return [][]RowItem{folds, calls, quiet, long, rustTurnWindow(row)}
}

// rustFoldWindow holds runs of one tool long enough to fold.
func rustFoldWindow(row rustRow) []RowItem {
	tools := rustWords("Read|Edit|Write|delete_file|Grep|LS|Bash|WebFetch|web_search|TodoWrite|Task|other")
	folds := make([]RowItem, 0, 4*len(tools)+4)
	for _, tool := range tools {
		for range 4 {
			folds = append(folds, row(ToolCall, func(i *RowItem) { i.Meta.Tool = tool }))
		}
	}
	for range 4 {
		folds = append(folds, row(Notice, func(i *RowItem) { i.Meta.Code = codeHook }))
	}
	return folds
}

// rustCallWindow holds subagents, their resumes and their steps.
func rustCallWindow(row rustRow) []RowItem {
	run := row(Subagent, func(i *RowItem) {
		i.View.Title, i.Meta.StepCount, i.Meta.Background = strings.Repeat("Explore é ", 12), 3, true
		i.Meta.Status, i.Meta.TaskID, i.Meta.Model = statusRunning, rustRunningTask, "claude-sonnet-4-6-20250929"
	})
	ended := row(Subagent, func(i *RowItem) { i.View.Input, i.Meta.TaskID, i.View.Text = "desc", rustEndedTask, "the report" })
	calls := []RowItem{run, ended}
	for _, id := range []string{run.ID, ended.ID, "gone"} {
		calls = append(calls, row(ToolCall, func(i *RowItem) { i.Meta.Tool, i.Meta.Resumes = rustSendMessage, id }))
	}
	for _, child := range []struct{ task, status, tool string }{
		{rustRunningTask, statusRunning, tBash},
		{rustRunningTask, statusWaiting, "x"},
		{rustRunningTask, statusRunning, tRead},
		{rustEndedTask, statusFailed, tRead},
	} {
		calls = append(calls, row(ToolCall, func(i *RowItem) {
			i.Meta.TaskID, i.Meta.Status, i.Meta.Tool = child.task, child.status, child.tool
			i.View.Input = `{"command":"  ls\n-la ","file_path":"f"}`
		}))
	}
	return append(calls, row(AssistantMessage, func(i *RowItem) { i.Meta.TaskID, i.View.Text = rustEndedTask, "the report " }))
}

// rustQuietWindow holds every notice with every headline.
func rustQuietWindow(row rustRow) []RowItem {
	texts := []string{
		"Context compacted (1234567 tokens before)\n\nbody", "Context compacted (123x tokens before)", "",
		"no paren tokens before)", "(12 tokens before)",
	}
	codes := rustWords("compacted|compact_failed|vendor_exit|unsupported_event|answer_unacknowledged|code_change_published")
	quiet := make([]RowItem, 0, len(texts)*len(codes))
	for _, text := range texts {
		for _, code := range codes {
			quiet = append(quiet, row(Notice, func(i *RowItem) {
				i.Meta.Code, i.View.Text, i.View.Link = code, text, "https://github.com/o/r/pull/2"
				i.CreatedAt, i.UpdatedAt = rustEpoch(), rustEpoch().Add(time.Second)
			}))
		}
	}
	return quiet
}

// rustLongWindow holds texts past the cuts of a row.
func rustLongWindow(row rustRow) []RowItem {
	return []RowItem{
		row(Notice, func(i *RowItem) { i.View.Text = strings.Repeat("é", 3000) }),
		row(Plan, func(i *RowItem) {
			i.View.Text, i.Meta.CurrentStep = strings.Repeat("step é\n", 130)+strings.Repeat("x", 2000), 3
		}),
		row(Plan, func(i *RowItem) { i.View.Steps, i.Locked = []string{"a"}, true }),
		row(AssistantMessage, func(i *RowItem) { i.View.Text = strings.Repeat("word é http://example.com/x ", 3000) }),
		row(Reasoning, func(i *RowItem) { i.View.Text = "thinking"; i.Streaming = true }),
		row(UserMessage, func(i *RowItem) { i.View.Text, i.Meta.Origin = "/review please", originLead }),
	}
}

// rustTurnWindow holds turns with their token counts.
func rustTurnWindow(row rustRow) []RowItem {
	counts := []int64{1, 999, 1000, 9949, 10_000, 999_999, 1_000_000, 12_345_678}
	turns := make([]RowItem, 0, 2*len(counts))
	for i, tokens := range counts {
		turn := "u" + strconv.Itoa(i)
		turns = append(turns,
			row(AssistantMessage, func(i *RowItem) { i.TurnID, i.Meta.Model = turn, "m" }),
			row(Usage, func(i *RowItem) { i.TurnID, i.Meta.InputTokens = turn, tokens }))
	}
	return turns
}
