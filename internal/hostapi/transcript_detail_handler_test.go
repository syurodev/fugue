package hostapi

import (
	"fmt"
	"testing"

	"connectrpc.com/connect"

	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

func TestTranscriptItemDetailRPCOpensAMessageAndTypesItsErrors(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	session := v.start(t, "transcript-detail-start", wsID)
	if err := v.send(t, "transcript-detail-send", session.SessionId, "detail-body"); err != nil {
		t.Fatal(err)
	}
	rows, err := v.transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: session.SessionId}))
	if err != nil {
		t.Fatal(err)
	}
	var id string
	for _, row := range rows.Msg.Rows {
		if row.Type == "user" {
			id = row.ItemId
		}
	}
	if id == "" {
		t.Fatalf("no user row: %+v", rows.Msg.Rows)
	}
	got, err := v.transcripts.TranscriptItemDetail(t.Context(), connect.NewRequest(&transcriptv1.TranscriptItemDetailRequest{SessionId: session.SessionId, ItemId: id}))
	if err != nil {
		t.Fatal(err)
	}
	if got.Msg.ItemId != id || got.Msg.GetText().GetText() != "detail-body" || got.Msg.Labels.GetCopy() == "" || got.Msg.ContentLocked {
		t.Fatalf("detail = %+v", got.Msg)
	}
	_, err = v.transcripts.TranscriptItemDetail(t.Context(), connect.NewRequest(&transcriptv1.TranscriptItemDetailRequest{SessionId: session.SessionId, ItemId: "no-such-item"}))
	if connect.CodeOf(err) != connect.CodeNotFound {
		t.Fatalf("a missing item: %v", err)
	}
}

// protoDigest is a response in one comparable line: its body and the facts a client draws from it.
func protoDigest(out *transcriptv1.TranscriptItemDetailResponse) string {
	switch {
	case out.GetDiff() != nil:
		line := out.GetDiff().Files[0].Hunks[0].Lines[1]
		return fmt.Sprintf("diff %s %v %d %q", out.GetDiff().Files[0].Path, line.Kind, line.NewLine, line.Text)
	case out.GetTerminal() != nil:
		span := out.GetTerminal().Spans[0]
		return fmt.Sprintf("terminal %s fg=%d bold=%v %d-%d", out.GetTerminal().Command, span.Fg, span.Bold, span.Start, span.End)
	case out.GetEntries() != nil:
		return fmt.Sprintf("entries %s:%d total=%d %s", out.GetEntries().Entries[0].Path, out.GetEntries().Entries[0].Line, out.GetEntries().Total, out.GetEntries().Note)
	case out.GetTable() != nil:
		table := out.GetTable()
		return fmt.Sprintf("table rows=%d %v %q %q %s", len(table.Rows), table.Rows[0].Cells[1].Kind, table.CsvText, table.JsonText, table.CopyCsvLabel)
	}
	return protoDigestRest(out)
}

func protoDigestRest(out *transcriptv1.TranscriptItemDetailResponse) string {
	switch {
	case out.GetReport() != nil:
		return "report " + out.GetReport().Text
	case out.GetFetched() != nil:
		return "fetched " + out.GetFetched().Url + " " + out.GetFetched().Output
	case out.GetJson() != nil:
		return "json " + out.GetJson().Text
	case out.GetJira() != nil:
		return fmt.Sprintf("jira %s %s %s", out.GetJira().Key, out.GetJira().StatusCategory, out.GetJira().ReadLabel)
	case out.GetMcpError() != nil:
		return fmt.Sprintf("error %s %s %s", out.GetMcpError().Code, out.GetMcpError().Message, out.GetMcpError().ErrorLabel)
	case out.GetText() != nil:
		return fmt.Sprintf("text %s input=%s cut=%d/%s reason=%s", out.GetText().Text, out.Input.Text, out.Cut.OmittedBytes, out.Cut.ShowFullLabel, out.Reason)
	}
	return fmt.Sprintf("none locked=%v note=%s", out.ContentLocked, out.LockedNote)
}

func TestProtoItemDetailMapsEveryBody(t *testing.T) {
	t.Parallel()
	diff := &app.TranscriptDiffBody{Files: []app.TranscriptDiffFile{{Path: "x", Added: 1, Removed: 1, Hunks: []app.TranscriptDiffHunk{{
		Header: "@@ -1 +1 @@", OldStart: 1, NewStart: 1,
		Lines: []app.TranscriptDiffLine{{Kind: app.TranscriptDiffDel, Text: "a", OldLine: 1}, {Kind: app.TranscriptDiffAdd, Text: "b", NewLine: 1}},
	}}}}}
	cases := []struct {
		name   string
		detail app.TranscriptDetailBody
		want   string
	}{
		{"diff", app.TranscriptDetailBody{Diff: diff}, `diff x TRANSCRIPT_DIFF_LINE_KIND_ADD 1 "b"`},
		{"terminal", app.TranscriptDetailBody{Terminal: &app.TranscriptTerminalBody{Command: "ls", Output: "ab", Spans: []app.TranscriptTerminalSpan{{Start: 0, End: 1, FG: 2, Bold: true}}}}, "terminal ls fg=2 bold=true 0-1"},
		{"entries", app.TranscriptDetailBody{Entries: &app.TranscriptEntriesBody{Entries: []app.TranscriptDetailEntry{{Path: "lib.go", Line: 3}}, Total: 9, Note: "n"}}, "entries lib.go:3 total=9 n"},
		{"report", app.TranscriptDetailBody{Report: &app.TranscriptDetailText{Label: "result", Text: "r"}}, "report r"},
		{"fetched", app.TranscriptDetailBody{Fetched: &app.TranscriptFetchedBody{URL: "https://e.com", Output: "o"}}, "fetched https://e.com o"},
		{"json tree", app.TranscriptDetailBody{JSON: &app.TranscriptDetailText{Text: "{}"}}, "json {}"},
		{"table", tableDetail(), `table rows=1 TRANSCRIPT_TABLE_CELL_KIND_NULL "a,b\n1," "[]" Copy CSV`},
		{"jira", app.TranscriptDetailBody{Jira: &app.TranscriptJiraBody{JiraCard: app.TranscriptJiraCard{Key: "FUG-1", StatusCategory: "done"}, ReadLabel: "Read 5 min ago"}}, "jira FUG-1 done Read 5 min ago"},
		{"mcp error", app.TranscriptDetailBody{McpError: &app.TranscriptMcpErrorBody{McpError: app.TranscriptMcpError{Code: "7", Message: "m"}, ErrorLabel: "Error"}}, "error 7 m Error"},
		{"text with input, cut and reason", app.TranscriptDetailBody{
			Text: &app.TranscriptDetailText{Text: "t"}, Input: &app.TranscriptDetailText{Label: "input", Text: "i"},
			Cut: &app.TranscriptDetailCut{OmittedBytes: 4, Note: "cut", ShowFullLabel: "more"}, Reason: "why",
		}, "text t input=i cut=4/more reason=why"},
		{"vault locked", app.TranscriptDetailBody{Locked: true, LockedNote: "Locked."}, "none locked=true note=Locked."},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			out := protoItemDetail(&app.TranscriptItemDetailResult{ID: "i", Revision: 2, Detail: tc.detail})
			if out.ItemId != "i" || out.Revision != 2 {
				t.Fatalf("identity = %+v", out)
			}
			if _, err := proto.Marshal(out); err != nil {
				t.Fatalf("the response does not encode: %v", err)
			}
			if got := protoDigest(out); got != tc.want {
				t.Fatalf("response = %s, want %s", got, tc.want)
			}
		})
	}
}

func tableDetail() app.TranscriptDetailBody {
	table := app.TranscriptTable{
		Columns: []string{"a", "b"}, TotalRows: 1,
		Rows: [][]app.TranscriptTableCell{{{Kind: app.TranscriptCellNumber, Text: "1"}, {Kind: app.TranscriptCellNull, Text: "NULL"}}},
	}
	return app.TranscriptDetailBody{Table: &app.TranscriptTableBody{Table: table, CSV: "a,b\n1,", JSON: "[]", CopyCSV: "Copy CSV"}}
}

// A text the host cut or cleaned is valid UTF-8, so the response always encodes.
func TestProtoItemDetailEncodesEveryBodyOfAHostileText(t *testing.T) {
	t.Parallel()
	hostile := "a\x1b\u00e9b"
	for _, tc := range []app.TranscriptDetailBody{
		{Text: &app.TranscriptDetailText{Text: hostile}},
		{Terminal: &app.TranscriptTerminalBody{Command: hostile, Output: hostile}},
	} {
		out := protoItemDetail(&app.TranscriptItemDetailResult{ID: "i", Detail: tc})
		if _, err := proto.Marshal(out); err != nil {
			t.Fatalf("the response does not encode: %v", err)
		}
	}
}

func TestNotOpenableIsAFailedPrecondition(t *testing.T) {
	t.Parallel()
	if got := connectCode(errcode.TranscriptItemNotOpenable); got != connect.CodeFailedPrecondition {
		t.Fatalf("code = %v", got)
	}
}

// Detail.Size is the upper bound the 8 MiB backstop is checked against: it never falls under the encoded size,
// including on the shapes whose wire overhead dwarfs their text (a diff of empty lines, a table of empty cells).
func TestDetailSizeBoundsTheEncodedResponse(t *testing.T) {
	t.Parallel()
	const maxInt32 = 1<<31 - 1
	lines := make([]app.TranscriptDiffLine, 500_000)
	for i := range lines {
		lines[i] = app.TranscriptDiffLine{Kind: app.TranscriptDiffAdd, OldLine: maxInt32, NewLine: maxInt32}
	}
	row := make([]app.TranscriptTableCell, 200)
	for i := range row {
		row[i] = app.TranscriptTableCell{Kind: app.TranscriptCellString}
	}
	rows := make([][]app.TranscriptTableCell, 100)
	for i := range rows {
		rows[i] = row
	}
	spans := make([]app.TranscriptTerminalSpan, 20_000)
	for i := range spans {
		spans[i] = app.TranscriptTerminalSpan{Start: maxInt32, End: maxInt32, FG: 8, Bold: true, Dim: true}
	}
	entries := make([]app.TranscriptDetailEntry, 200)
	for i := range entries {
		entries[i] = app.TranscriptDetailEntry{Line: maxInt32}
	}
	cases := map[string]app.TranscriptDetailBody{
		"diff of empty lines":  {Diff: &app.TranscriptDiffBody{Files: []app.TranscriptDiffFile{{Hunks: []app.TranscriptDiffHunk{{Lines: lines}}}}}},
		"table of empty cells": {Table: &app.TranscriptTableBody{Table: app.TranscriptTable{Columns: make([]string, 200), Rows: rows, TotalRows: 1 << 30}}},
		"terminal spans":       {Terminal: &app.TranscriptTerminalBody{Spans: spans}},
		"entries":              {Entries: &app.TranscriptEntriesBody{Entries: entries, Total: maxInt32}},
	}
	for name, detail := range cases {
		out := protoItemDetail(&app.TranscriptItemDetailResult{ID: "i", Revision: maxInt32, Detail: detail})
		encoded, size := proto.Size(out), detail.Size()
		t.Logf("%s: encoded %d, Size() %d", name, encoded, size)
		if size < encoded {
			t.Errorf("%s: Size() = %d is under the encoded size %d", name, size, encoded)
		}
	}
}
