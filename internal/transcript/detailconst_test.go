package transcript

import (
	"fmt"
	"strings"
)

// Values the detail tests share; each names a thing a case is about, so a case reads like a transcript.
const (
	tNone        = ""
	tBash        = "Bash"
	tEdit        = "edit_file"
	tGrep        = "Grep"
	tRead        = "Read"
	tFetch       = "WebFetch"
	tMCP         = "mcp__db__query"
	tJiraTool    = "mcp__atlassian__getJiraIssue"
	cmdEcho      = `{"command":"echo hi"}`
	fileMain     = "main.go"
	fileA        = "a.go"
	keyFUG7      = "FUG-7"
	catProgress  = "in_progress"
	catDone      = "done"
	kindJSON     = "json"
	kindMcpError = "mcp_error"
	kindTable    = "table"
	kindText     = "text"
	textOut      = "out"
	jsonA1       = `{"a":1}`
	textHello    = "hello"
	textBoom     = "boom"
	changeModify = "modify"
	codeCompact  = "compacted"
	codeExit     = "vendor_exit"
	jiraIssueOut = `{"key":"FUG-7","fields":{"summary":"Open the row","status":{"name":"In Progress","statusCategory":{"key":"indeterminate"}}}}`
	tableOut     = `[{"id":1,"name":"a"},{"id":2,"name":"b"}]`
	diffOut      = "--- a/main.go\n+++ b/main.go\n@@ -1,2 +1,2 @@\n package main\n-var a = 1\n+var a = 2\n"
)

func detailTool(tool, status string, edit func(*RowItem)) RowItem {
	item := RowItem{
		ID: "i1", TurnID: "t1", Kind: ToolCall, Sequence: 1, Revision: 1,
		Meta: RowMeta{Tool: tool, Status: status},
	}
	if edit != nil {
		edit(&item)
	}
	return item
}

// digest is a detail in one comparable line: its body and the facts a client draws from it.
func digest(d *Detail) string {
	var body string
	switch {
	case d.Diff != nil:
		file := d.Diff.Files[0]
		body = fmt.Sprintf("diff %s +%d -%d files=%d", file.Path, file.Added, file.Removed, len(d.Diff.Files))
	case d.Terminal != nil:
		body = fmt.Sprintf("terminal $%s %q spans=%d", d.Terminal.Command, d.Terminal.Output, len(d.Terminal.Spans))
	case d.Entries != nil:
		body = fmt.Sprintf("entries %v total=%d", d.Entries.Entries, d.Entries.Total)
	default:
		body = digestRest(d)
	}
	if d.Input != nil {
		body += fmt.Sprintf(" input=%q", d.Input.Text)
	}
	return fmt.Sprintf("%s | title=%q reason=%q", body, d.Title, d.Reason)
}

func digestRest(d *Detail) string {
	var body string
	switch {
	case d.Report != nil:
		body = fmt.Sprintf("report %q", d.Report.Text)
	case d.Fetched != nil:
		body = fmt.Sprintf("fetched %s %q", d.Fetched.URL, d.Fetched.Output)
	case d.JSON != nil:
		body = fmt.Sprintf("json %q", d.JSON.Text)
	case d.Table != nil:
		body = fmt.Sprintf("table cols=%s rows=%d total=%d csv=%q", strings.Join(d.Table.Columns, "/"), len(d.Table.Rows), d.Table.TotalRows, d.Table.CSV)
	case d.Jira != nil:
		body = fmt.Sprintf("jira %s %s %s", d.Jira.Key, d.Jira.StatusName, d.Jira.StatusCategory)
	case d.McpError != nil:
		body = fmt.Sprintf("mcp_error code=%q message=%q details=%q", d.McpError.Code, d.McpError.Message, d.McpError.Details)
	case d.Text != nil:
		body = fmt.Sprintf("text %q", d.Text.Text)
	default:
		body = "none"
	}
	return body
}

// bodyName is the first word of a digest: which body the detail has.
func bodyName(d *Detail) string {
	name, _, _ := strings.Cut(digest(d), " ")
	return name
}
