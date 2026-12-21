package app

// TranscriptItemDetail (FUG-547): the typed body of an opened row, from a real store, with the lock, redaction
// and openability rules of the rows it belongs to.

import (
	"context"
	"reflect"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/transcript"
)

const (
	detailBash   = "detail-bash"
	detailLong   = "detail-long"
	detailEdit   = "detail-edit"
	detailTable  = "detail-table"
	detailRun    = "detail-run"
	detailFile   = "src/main.go"
	detailModify = "modify"
)

func detailTool(id, tool, status, input, output string) transcript.Item {
	return transcript.Item{
		ID: id, Kind: transcript.ToolCall, Metadata: transcript.ToolCallMetadata{ToolName: tool, Status: status},
		Content: transcript.ToolCallContent{Title: tool, Input: input, Output: output},
	}
}

func readDetail(t *testing.T, f *transcriptFixture, id string, full bool) TranscriptItemDetailResult {
	t.Helper()
	result, err := f.service.TranscriptItemDetailFor(t.Context(), string(KindApp), testSession, id, full)
	if err != nil {
		t.Fatalf("detail of %s: %v", id, err)
	}
	return result
}

func detailFixture(t *testing.T) *transcriptFixture {
	t.Helper()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		detailTool(detailBash, rowsTool, rowsSucceeded, rowsCommand, "\x1b[32mok\x1b[0m\tdone"),
		{
			ID: detailEdit, Kind: transcript.FileChange, Metadata: transcript.FileChangeMetadata{Change: detailModify, Added: 1, Removed: 1},
			Content: transcript.FileChangeContent{Path: detailFile, Diff: "@@ -1 +1 @@\n-a\n+b\n"},
		},
		detailTool(detailTable, "mcp__db__query", rowsSucceeded, "", `[{"n":1},{"n":2}]`),
		{
			ID: detailRun, Kind: transcript.Subagent, Metadata: transcript.SubagentMetadata{Status: rowsSucceeded, TaskID: rowsTask},
			Content: transcript.SubagentContent{Name: rowsExplore, Description: rowsFind, Result: "the report"},
		},
	})
	return f
}

func TestTranscriptItemDetailTerminalFromAStoredCommand(t *testing.T) {
	t.Parallel()
	bash := readDetail(t, detailFixture(t), detailBash, false)
	terminal := bash.Detail.Terminal
	if bash.ID != detailBash || bash.Revision == 0 || terminal == nil || terminal.Command != "ls" || terminal.Output != "ok    done" || len(terminal.Spans) != 1 {
		t.Fatalf("bash = %+v", bash)
	}
}

func TestTranscriptItemDetailDiffFromAStoredFileChange(t *testing.T) {
	t.Parallel()
	edit := readDetail(t, detailFixture(t), detailEdit, false)
	if edit.Detail.Diff == nil || edit.Detail.Diff.Files[0].Path != detailFile || edit.Detail.Diff.Files[0].Added != 1 {
		t.Fatalf("edit = %+v", edit.Detail)
	}
}

func TestTranscriptItemDetailTableAndReportFromStoredItems(t *testing.T) {
	t.Parallel()
	f := detailFixture(t)
	if table := readDetail(t, f, detailTable, false); table.Detail.Table == nil || len(table.Detail.Table.Rows) != 2 {
		t.Fatalf("table = %+v", table.Detail)
	}
	if run := readDetail(t, f, detailRun, false); run.Detail.Report == nil || run.Detail.Report.Text != "the report" {
		t.Fatalf("run = %+v", run.Detail)
	}
}

func TestTranscriptItemDetailPreviewThenFull(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	output := strings.Repeat("0123456789abcdef\n", 4000) // 68,000 bytes, 4,000 lines
	recordItems(t, f, []transcript.Item{userItem(rowsLead), detailTool(detailLong, rowsTool, rowsSucceeded, rowsCommand, output)})
	preview := readDetail(t, f, detailLong, false).Detail
	if preview.Cut == nil || preview.Cut.ShowFullLabel == "" || len(preview.Terminal.Output) > transcript.PreviewBytes {
		t.Fatalf("preview cut %+v, %d bytes", preview.Cut, len(preview.Terminal.Output))
	}
	full := readDetail(t, f, detailLong, true).Detail
	if full.Cut != nil || full.Terminal.Output != output {
		t.Fatalf("full cut %+v, %d of %d bytes", full.Cut, len(full.Terminal.Output), len(output))
	}
}

// The detail answers "Show full output" of a row the rows read cut: the display view stops at 64 KiB and the
// detail reads the stored content.
func TestTranscriptItemDetailFullReadsPastTheDisplayViewCut(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	output := strings.Repeat("x", 300*1024)
	recordItems(t, f, []transcript.Item{userItem(rowsLead), detailTool(detailLong, rowsTool, rowsSucceeded, rowsCommand, output)})
	row := readTail(t, f, 0)
	if viewed := rowOutput(&row, detailLong); !viewed {
		t.Fatalf("the row does not open: %+v", row.Items)
	}
	full := readDetail(t, f, detailLong, true).Detail
	if len(full.Terminal.Output) != len(output) {
		t.Fatalf("full output is %d bytes, stored %d", len(full.Terminal.Output), len(output))
	}
}

func rowOutput(result *TranscriptRowsResult, id string) bool {
	for i := range result.Items {
		if result.Items[i].ID == id {
			return result.Items[i].Spec.Opens
		}
	}
	return false
}

func TestTranscriptItemDetailAgreesWithTheRowsOpens(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	redacted := transcript.Item{ID: "detail-redacted", Kind: transcript.Reasoning, Metadata: transcript.ReasoningMetadata{Status: "redacted"}, Content: transcript.ReasoningContent{Text: "signature"}}
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		detailTool(detailBash, rowsTool, rowsSucceeded, rowsCommand, "out"),
		detailTool("detail-bare", "Read", rowsSucceeded, "", ""),
		thoughtItem("detail-thought", "thinking"),
		redacted,
		noticeItem("detail-notice", "info"),
		{ID: "detail-usage", Kind: transcript.Usage, Metadata: transcript.UsageMetadata{InputTokens: 1}, Content: transcript.UsageContent{}},
	})
	rows := readTail(t, f, 0)
	for i := range rows.Items {
		item := &rows.Items[i]
		result, err := f.service.TranscriptItemDetail(t.Context(), testSession, item.ID, false)
		switch {
		case item.Spec.Opens && err != nil:
			t.Errorf("%s opens in its row but its detail fails: %v", item.ID, err)
		case item.Spec.Opens && !result.Detail.HasBody():
			t.Errorf("%s opens in its row and has no body", item.ID)
		case !item.Spec.Opens && errcode.CodeOf(err) != errcode.TranscriptItemNotOpenable:
			t.Errorf("%s does not open in its row: err = %v", item.ID, err)
		}
	}
	if len(rows.Items) < 7 {
		t.Fatalf("rows = %d items", len(rows.Items))
	}
}

func TestTranscriptItemDetailTypedErrors(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{userItem(rowsLead)})
	if _, err := f.service.TranscriptItemDetail(t.Context(), testSession, rowsMissing, false); errcode.CodeOf(err) != errcode.TranscriptItemNotFound {
		t.Fatalf("missing item: %v", err)
	}
	if _, err := f.service.TranscriptItemDetail(t.Context(), "no-session", rowsLead, false); errcode.CodeOf(err) != errcode.TranscriptSessionNotFound {
		t.Fatalf("missing session: %v", err)
	}
	if _, err := f.service.TranscriptItemDetailFor(t.Context(), "stranger", testSession, rowsLead, false); errcode.CodeOf(err) != errcode.PermissionDenied {
		t.Fatalf("principal: %v", err)
	}
}

func TestTranscriptItemDetailLockedVaultHasNoBody(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{userItem(rowsLead), detailTool(detailBash, rowsTool, rowsSucceeded, rowsCommand, "secret output")})
	f.vault.Lock()
	result := readDetail(t, f, detailBash, true)
	if !result.Detail.Locked || result.Detail.LockedNote == "" || result.Detail.HasBody() || result.Detail.Input != nil {
		t.Fatalf("locked detail = %+v", result.Detail)
	}
}

// detailTexts is every text of a detail, exported fields only.
func detailTexts(d *transcript.Detail) []string {
	var found []string
	walkTexts(reflect.ValueOf(d), func(text string) { found = append(found, text) })
	return found
}

func walkTexts(v reflect.Value, fn func(string)) {
	kind := v.Kind()
	switch {
	case kind == reflect.String:
		fn(v.String())
	case (kind == reflect.Pointer || kind == reflect.Interface) && !v.IsNil():
		walkTexts(v.Elem(), fn)
	case kind == reflect.Slice || kind == reflect.Array:
		for i := range v.Len() {
			walkTexts(v.Index(i), fn)
		}
	case kind == reflect.Struct:
		for i := range v.NumField() {
			if v.Type().Field(i).IsExported() {
				walkTexts(v.Field(i), fn)
			}
		}
	}
}

func TestTranscriptItemDetailMasksSecretsInEveryBody(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, func(context.Context) ([]secrets.KnownValue, error) {
		return []secrets.KnownValue{{Value: redact.NewSecret(knownAPIToken), Kind: secrets.KindCredential}}, nil
	})
	f.awaitKnownValues()
	token := githubToken()
	known := knownAPIToken
	quoted := strings.ReplaceAll(known, "-", `\u002d`) // the same value as a JSON text may write it
	// A secret on each side of the cuts: it starts just before the 32 KiB byte cut, and just before the line cut.
	byteCut := strings.Repeat("x", transcript.PreviewBytes-6) + " " + token + "\n"
	lineCut := strings.Repeat("row\n", transcript.PreviewLines-1) + token + "\n"
	jira := `{"key":"FUG-7","fields":{"summary":"` + known + `","status":{"name":"` + token + `","statusCategory":{"key":"done"}}}}`
	items := map[string]transcript.Item{
		"detail-sec-bash":  detailTool("detail-sec-bash", rowsTool, "failed", `{"command":"curl -H '`+known+`'"}`, "denied for "+known+" and "+token),
		"detail-sec-table": detailTool("detail-sec-table", "mcp__db__query", rowsSucceeded, `{"auth":"`+token+`"}`, `[{"key":"`+known+`","`+token+`":"`+quoted+`"}]`),
		"detail-sec-json":  detailTool("detail-sec-json", "mcp__db__call", rowsSucceeded, `{"k":"`+known+`"}`, `{"k":"`+known+`","v":["`+token+`"]}`),
		"detail-sec-error": detailTool("detail-sec-error", "mcp__db__call", "failed", "", `{"error":{"message":"`+known+`","code":"`+token+`","details":{"k":"`+known+`"}}}`),
		"detail-sec-jira":  detailTool("detail-sec-jira", "mcp__atlassian__getJiraIssue", rowsSucceeded, `{"issueIdOrKey":"FUG-7"}`, jira),
		"detail-sec-fetch": detailTool("detail-sec-fetch", "WebFetch", rowsSucceeded, `{"url":"https://example.com/?k=`+known+`"}`, "body "+known),
		"detail-sec-grep":  detailTool("detail-sec-grep", "Grep", rowsSucceeded, `{"pattern":"`+known+`"}`, token+"/a.go:3:x\n"),
		"detail-sec-read":  detailTool("detail-sec-read", "Read", rowsSucceeded, `{"file_path":"`+known+`"}`, "text "+known),
		"detail-sec-bytes": detailTool("detail-sec-bytes", "Read", rowsSucceeded, "", byteCut),
		"detail-sec-lines": detailTool("detail-sec-lines", "Read", rowsSucceeded, "", lineCut),
		"detail-sec-edit": {
			ID: "detail-sec-edit", Kind: transcript.FileChange, Metadata: transcript.FileChangeMetadata{Change: detailModify, Added: 1},
			Content: transcript.FileChangeContent{Path: known + ".go", Diff: "@@ -1 +1 @@\n-a\n+" + token + "\n"},
		},
	}
	batch := make([]transcript.Item, 1, 1+len(items))
	batch[0] = userItem(rowsLead)
	for _, item := range items {
		batch = append(batch, item)
	}
	recordItems(t, f, batch)
	for id := range items {
		for _, full := range []bool{false, true} {
			result := readDetail(t, f, id, full)
			for _, text := range detailTexts(&result.Detail) {
				if strings.Contains(text, known) || strings.Contains(text, token) || strings.Contains(text, token[:len(token)-4]) {
					t.Fatalf("%s (full=%v) leaks a secret: %q", id, full, text)
				}
			}
		}
	}
}

func TestTranscriptItemDetailRedactedThoughtHasNoDetail(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		{ID: "detail-redacted", Kind: transcript.Reasoning, Metadata: transcript.ReasoningMetadata{Status: "redacted"}, Content: transcript.ReasoningContent{Text: "signature-bytes"}},
	})
	if _, err := f.service.TranscriptItemDetail(t.Context(), testSession, "detail-redacted", true); errcode.CodeOf(err) != errcode.TranscriptItemNotOpenable {
		t.Fatalf("redacted thought: %v", err)
	}
}
