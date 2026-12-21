package transcript

import (
	"strings"
	"testing"
	"time"
)

// openDetail builds the detail of an item whose view holds the same text as the source, like the host does.
func openDetail(t *testing.T, item *RowItem, text, input string, full bool) Detail {
	t.Helper()
	item.View.Text = text
	if input != "" && item.View.Input == "" {
		item.View.Input = input
	}
	return openDetailWith(t, item, &DetailSource{Text: text, Input: input, Full: full})
}

// openDetailWith is openDetail with the rest of the source given.
func openDetailWith(t *testing.T, item *RowItem, src *DetailSource) Detail {
	t.Helper()
	item.View.Text = src.Text
	src.Item = item
	detail, ok := BuildDetail(src)
	if !ok {
		t.Fatalf("the item does not open: %+v", item)
	}
	return detail
}

type verbCase struct {
	name  string
	item  RowItem
	text  string
	input string
	want  string
}

func verbCases() []verbCase {
	failed := func(i *RowItem) { c := 1; i.Meta.ExitCode = &c }
	return []verbCase{
		{
			"edit as a diff", detailTool(tEdit, statusSucceeded, nil), diffOut, `{"file_path":"main.go"}`,
			`diff main.go +1 -1 files=1 | title="main.go" reason=""`,
		},
		{
			"file change as a diff",
			RowItem{ID: "f", Kind: FileChange, Meta: RowMeta{ChangeKind: changeModify, LinesAdded: 1, LinesRemoved: 1}, View: RowView{Title: fileMain}},
			diffOut, tNone,
			`diff main.go +1 -1 files=1 | title="main.go" reason=""`,
		},
		{
			"ran as a terminal", detailTool(tBash, statusSucceeded, nil), "\x1b[31mred\x1b[0m done\n", cmdEcho,
			`terminal $echo hi "red done\n" spans=1 | title="shell" reason=""`,
		},
		{
			"failed run keeps the reason line", detailTool(tBash, statusFailed, failed), "\n\x1b[31m  error: no such file\x1b[0m\nmore", cmdEcho,
			`terminal $echo hi "\n  error: no such file\nmore" spans=1 | title="shell" reason="error: no such file"`,
		},
		{
			"search as entries", detailTool(tGrep, statusSucceeded, nil), "a.go:12:func A()\nb/c.go:3: x\nnolines\n", `{"pattern":"A"}`,
			`entries [{a.go 12} {b/c.go 3} {nolines 0}] total=3 | title="" reason=""`,
		},
		{
			"listing as entries without lines", detailTool("list_dir", statusSucceeded, nil), "a.go:12\nb.go\n", `{"path":"."}`,
			`entries [{a.go:12 0} {b.go 0}] total=2 | title="" reason=""`,
		},
		{
			"subagent as a report",
			RowItem{ID: "s", Kind: Subagent, Meta: RowMeta{Status: statusSucceeded}, View: RowView{Title: "Explore"}},
			"found it", tNone,
			`report "found it" | title="result" reason=""`,
		},
		{
			"fetch as url and output", detailTool(tFetch, statusSucceeded, nil), "page text", `{"url":"https://example.com/a"}`,
			`fetched https://example.com/a "page text" | title="" reason=""`,
		},
		{
			"read as text with its input", detailTool(tRead, statusSucceeded, nil), "package main", `{"file_path":"main.go"}`,
			"text \"package main\" input=\"{\\n  \\\"file_path\\\": \\\"main.go\\\"\\n}\" | title=\"\" reason=\"\"",
		},
		{
			"json as a tree", detailTool(tMCP, statusSucceeded, nil), jsonA1, tNone,
			"json \"{\\n  \\\"a\\\": 1\\n}\" | title=\"db.query\" reason=\"\"",
		},
		{
			"table", detailTool(tMCP, statusSucceeded, nil), tableOut, tNone,
			`table cols=id/name rows=2 total=2 csv="id,name\n1,a\n2,b" | title="db.query" reason=""`,
		},
		{
			"jira card", detailTool(tJiraTool, statusSucceeded, nil), jiraIssueOut, `{"issueIdOrKey":"fug-7"}`,
			`jira FUG-7 In Progress in_progress input="{\n  \"issueIdOrKey\": \"fug-7\"\n}" | title="" reason=""`,
		},
		{
			"mcp error", detailTool(tMCP, statusFailed, nil), `{"error":{"code":42,"message":"bad query","details":{"line":3}}}`, tNone,
			"mcp_error code=\"42\" message=\"bad query\" details=\"{\\n  \\\"line\\\": 3\\n}\" | title=\"db.query\" reason=\"{\\\"error\\\":{\\\"code\\\":42,\\\"message\\\":\\\"bad query\\\",\\\"details\\\":{\\\"line\\\":3}}}\"",
		},
	}
}

func TestDetailBodyByVerb(t *testing.T) {
	t.Parallel()
	for _, tc := range verbCases() {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := tc.item
			detail := openDetail(t, &item, tc.text, tc.input, false)
			if got := digest(&detail); got != tc.want {
				t.Fatalf("detail = %s\nwant     %s", got, tc.want)
			}
			if detail.Labels.Copy != labelCopy || detail.Labels.Copied != labelCopiedText || detail.Labels.Wrap != labelWrap {
				t.Fatalf("labels = %+v", detail.Labels)
			}
		})
	}
}

func TestDetailRegistryPriority(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name         string
		tool, status string
		input, text  string
		want         string
	}{
		{"jira beats json and table", tJiraTool, statusSucceeded, tNone, jiraIssueOut, "jira"},
		{"jira of another issue falls to json", tJiraTool, statusSucceeded, `{"issueIdOrKey":"FUG-8"}`, jiraIssueOut, kindJSON},
		{"a failed jira read is an error", tJiraTool, statusFailed, tNone, jiraIssueOut, kindMcpError},
		{"error beats table", tMCP, statusSucceeded, tNone, `{"isError":true,"message":"boom","columns":["a"],"rows":[]}`, kindMcpError},
		{"a failed status beats table", tMCP, statusFailed, tNone, tableOut, kindMcpError},
		{"table beats json", tMCP, statusSucceeded, tNone, tableOut, kindTable},
		{"json beats text", tMCP, statusSucceeded, tNone, jsonA1, kindJSON},
		{"text last", tMCP, statusSucceeded, tNone, "words", kindText},
		{"a verb comes before the registry", tBash, statusSucceeded, cmdEcho, tableOut, "terminal"},
		{"an empty result shows the input", tMCP, statusSucceeded, `{"q":1}`, tNone, kindJSON},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := detailTool(tc.tool, tc.status, nil)
			detail := openDetail(t, &item, tc.text, tc.input, false)
			if got := bodyName(&detail); got != tc.want {
				t.Fatalf("body = %s, want %s: %s", got, tc.want, digest(&detail))
			}
		})
	}
}

func TestDetailPreviewAndFullCaps(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("line of output\n", 1000)
	item := detailTool(tBash, statusSucceeded, nil)
	preview := openDetail(t, &item, long, cmdEcho, false)
	shown := len(preview.Terminal.Output)
	if lines := strings.Count(preview.Terminal.Output, "\n"); lines != PreviewLines || preview.Cut == nil ||
		preview.Cut.ShowFullLabel != labelShowFull || preview.Cut.OmittedBytes != uint64(max(len(long)-shown, 0)) {
		t.Fatalf("preview lines %d cut %+v", lines, preview.Cut)
	}
	if want := "Showing the first part (" + formatCount(len(long)-shown) + " bytes cut)."; preview.Cut.Note != want {
		t.Fatalf("note = %q, want %q", preview.Cut.Note, want)
	}
	full := openDetail(t, &item, long, cmdEcho, true)
	if full.Cut != nil || full.Terminal.Output != long {
		t.Fatalf("full cut %+v, %d bytes of %d", full.Cut, len(full.Terminal.Output), len(long))
	}
}

func TestDetailByteCapsAndTheOneMiBBound(t *testing.T) {
	t.Parallel()
	long := strings.Repeat(strings.Repeat("x", 100)+"\n", 700)
	item := detailTool(tRead, statusSucceeded, nil)
	preview := openDetail(t, &item, long, tNone, false)
	if len(preview.Text.Text) > PreviewBytes || preview.Cut == nil {
		t.Fatalf("preview holds %d bytes, cut %+v", len(preview.Text.Text), preview.Cut)
	}
	huge := strings.Repeat("é", FullBytes) // two bytes each, 2 MiB in all
	full := openDetail(t, &item, huge, tNone, true)
	if len(full.Text.Text) > FullBytes || full.Cut == nil || full.Cut.ShowFullLabel != tNone || full.Cut.OmittedBytes != uint64(max(len(huge)-len(full.Text.Text), 0)) {
		t.Fatalf("full holds %d bytes, cut %+v", len(full.Text.Text), full.Cut)
	}
	if strings.ContainsRune(full.Text.Text, '\uFFFD') {
		t.Fatal("a cut split a character")
	}
}

func TestDetailTableKeepsAHundredRows(t *testing.T) {
	t.Parallel()
	records := make([]string, 0, 250)
	for i := range 250 {
		records = append(records, `{"n":`+itoa(int64(i))+`,"s":"v"}`)
	}
	item := detailTool(tMCP, statusSucceeded, nil)
	table := openDetail(t, &item, "["+strings.Join(records, ",")+"]", tNone, false).Table
	if table == nil || len(table.Rows) != MaxTableRows || table.TotalRows != 250 || table.Note != "Showing first 100 of 250 rows." {
		t.Fatalf("table = %+v", table)
	}
	if strings.Count(table.CSV, "\n") != MaxTableRows {
		t.Fatalf("csv has %d lines", strings.Count(table.CSV, "\n"))
	}
}

func TestDetailEntriesAreCappedAtTwoHundred(t *testing.T) {
	t.Parallel()
	lines := make([]string, 0, 230)
	for i := range 230 {
		lines = append(lines, "f"+itoa(int64(i))+".go:1:x")
	}
	item := detailTool(tGrep, statusSucceeded, nil)
	entries := openDetail(t, &item, strings.Join(lines, "\n"), tNone, false).Entries
	if len(entries.Entries) != MaxEntries || entries.Total != 230 || entries.Note != "Showing the first 200 of 230." {
		t.Fatalf("entries = %d of %d, note %q", len(entries.Entries), entries.Total, entries.Note)
	}
}

func TestDetailInvalidUTF8NeverReachesTheWire(t *testing.T) {
	t.Parallel()
	item := detailTool(tRead, statusSucceeded, nil)
	if got := openDetail(t, &item, "ok \xff\xfe bytes", tNone, false).Text.Text; got != "ok \uFFFD bytes" {
		t.Fatalf("text = %q", got)
	}
}

func TestDetailOfQuietKinds(t *testing.T) {
	t.Parallel()
	exit := 2
	hook := RowView{Hook: &RowHook{Name: "SessionStart:startup", Answered: true}}
	cases := []struct {
		name string
		item RowItem
		text string
		want string
	}{
		{
			"hook output",
			RowItem{ID: "h", Kind: Notice, Meta: RowMeta{Code: codeHook}, View: hook},
			"\x1b[1mhello\x1b[0m",
			`terminal $ "hello" spans=1 | title="SessionStart · startup" reason=""`,
		},
		{
			"compaction summary",
			RowItem{ID: "c", Kind: Notice, Meta: RowMeta{Code: codeCompact}},
			"Context compacted (1200 tokens before)\n\nThe summary body.",
			`text "The summary body." | title="Context compacted (1.2k tokens before)" reason=""`,
		},
		{
			"vendor exit tail",
			RowItem{ID: "v", Kind: Notice, Meta: RowMeta{Code: codeExit}, View: RowView{ExitCode: &exit}},
			"The vendor process exited by itself.\n\nstderr tail",
			`terminal $ "stderr tail" spans=0 | title="The vendor exited (code 2)" reason=""`,
		},
		{
			"thought",
			RowItem{ID: "r", Kind: Reasoning, Meta: RowMeta{ReasoningState: statePlain, DurationMillis: 6000}},
			"weighing options",
			`text "weighing options" | title="Thought for 6s" reason=""`,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := tc.item
			detail := openDetail(t, &item, tc.text, tNone, false)
			if got := digest(&detail); got != tc.want {
				t.Fatalf("detail = %s\nwant     %s", got, tc.want)
			}
		})
	}
}

func TestDetailOfAFinishedToolHasNoReason(t *testing.T) {
	t.Parallel()
	item := detailTool(tBash, statusSucceeded, nil)
	if got := openDetail(t, &item, "fine", cmdEcho, false); got.Reason != tNone {
		t.Fatalf("a finished call has no reason: %q", got.Reason)
	}
}

func TestDetailJiraWordsWhenTheResultArrived(t *testing.T) {
	t.Parallel()
	now := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	cases := map[time.Duration]string{
		10 * time.Second: "Read just now", 3 * time.Minute: "Read 3 min ago", 2 * time.Hour: "Read 2 h ago", 49 * time.Hour: "Read 2 d ago",
	}
	for age, want := range cases {
		item := detailTool(tJiraTool, statusSucceeded, func(i *RowItem) { i.UpdatedAt = now.Add(-age) })
		item.View.Text = jiraIssueOut
		detail, ok := BuildDetail(&DetailSource{Item: &item, Text: jiraIssueOut, Now: now})
		if !ok || detail.Jira.ReadLabel != want {
			t.Fatalf("age %v: label %q, want %q", age, detail.Jira.ReadLabel, want)
		}
	}
	item := detailTool(tJiraTool, statusSucceeded, nil)
	if got := openDetail(t, &item, jiraIssueOut, tNone, false).Jira.ReadLabel; got != tNone {
		t.Fatalf("an unknown time has no label: %q", got)
	}
}

func TestLockedDetailHasNoBody(t *testing.T) {
	t.Parallel()
	locked := LockedDetail()
	if !locked.Locked || locked.LockedNote == tNone || locked.HasBody() {
		t.Fatalf("locked = %+v", locked)
	}
}

func TestRedactedThoughtDoesNotOpen(t *testing.T) {
	t.Parallel()
	item := RowItem{ID: "r", Kind: Reasoning, Meta: RowMeta{ReasoningState: ReasoningRedacted}}
	if _, ok := BuildDetail(&DetailSource{Item: &item, Text: "signature"}); ok {
		t.Fatal("a redacted thought has no detail")
	}
}
