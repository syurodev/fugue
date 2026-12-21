package app

// TranscriptItemDetail (FUG-547): the typed body of an opened row, from a real store, with the lock, redaction
// and openability rules of the rows it belongs to.

import (
	"context"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/transcript"
)

const (
	detailBash  = "detail-bash"
	detailLong  = "detail-long"
	detailEdit  = "detail-edit"
	detailTable = "detail-table"
	detailRun   = "detail-run"
	detailFile  = "src/main.go"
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
			ID: detailEdit, Kind: transcript.FileChange, Metadata: transcript.FileChangeMetadata{Change: "modify", Added: 1, Removed: 1},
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

func TestTranscriptItemDetailMasksSecretsInEveryField(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, func(context.Context) ([]secrets.KnownValue, error) {
		return []secrets.KnownValue{{Value: redact.NewSecret(knownAPIToken), Kind: secrets.KindCredential}}, nil
	})
	f.awaitKnownValues()
	token := githubToken()
	recordItems(t, f, []transcript.Item{
		userItem(rowsLead),
		detailTool(detailBash, rowsTool, "failed", `{"command":"curl -H '`+knownAPIToken+`'"}`, "denied for "+knownAPIToken+" and "+token),
		detailTool(detailTable, "mcp__db__query", rowsSucceeded, `{"auth":"`+token+`"}`, `[{"key":"`+knownAPIToken+`"}]`),
	})
	for _, id := range []string{detailBash, detailTable} {
		result := readDetail(t, f, id, true)
		encoded := encodeDetailForTest(&result.Detail)
		if strings.Contains(encoded, knownAPIToken) || strings.Contains(encoded, token) {
			t.Fatalf("%s leaks a secret: %s", id, encoded)
		}
	}
}

func encodeDetailForTest(d *transcript.Detail) string {
	var out strings.Builder
	out.WriteString(d.Title + "|" + d.Reason + "|")
	if d.Input != nil {
		out.WriteString(d.Input.Text + "|")
	}
	if d.Terminal != nil {
		out.WriteString(d.Terminal.Command + "|" + d.Terminal.Output + "|")
	}
	if d.Table != nil {
		out.WriteString(d.Table.CSV + "|" + d.Table.JSON + "|" + d.Table.Raw + "|")
	}
	return out.String()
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
