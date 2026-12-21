package hostapi

import (
	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

// The mapping of the typed bodies of an item detail (FUG-547) onto their wire messages.

func protoDiffBody(body *app.TranscriptDiffBody) *transcriptv1.TranscriptDiffBody {
	out := &transcriptv1.TranscriptDiffBody{}
	for i := range body.Files {
		file := &body.Files[i]
		wire := &transcriptv1.TranscriptDiffFile{
			Path: file.Path, OldPath: file.OldPath, Added: safeUint32(file.Added), Removed: safeUint32(file.Removed),
		}
		for j := range file.Hunks {
			hunk := &file.Hunks[j]
			wireHunk := &transcriptv1.TranscriptDiffHunk{Header: hunk.Header, OldStart: safeUint32(hunk.OldStart), NewStart: safeUint32(hunk.NewStart)}
			for _, line := range hunk.Lines {
				wireHunk.Lines = append(wireHunk.Lines, &transcriptv1.TranscriptDiffLine{
					Kind: protoDiffLineKind(line.Kind), Text: line.Text, OldLine: safeUint32(line.OldLine), NewLine: safeUint32(line.NewLine),
				})
			}
			wire.Hunks = append(wire.Hunks, wireHunk)
		}
		out.Files = append(out.Files, wire)
	}
	return out
}

func protoDiffLineKind(kind app.TranscriptDiffLineKind) transcriptv1.TranscriptDiffLineKind {
	switch kind {
	case app.TranscriptDiffContext:
		return transcriptv1.TranscriptDiffLineKind_TRANSCRIPT_DIFF_LINE_KIND_CONTEXT
	case app.TranscriptDiffAdd:
		return transcriptv1.TranscriptDiffLineKind_TRANSCRIPT_DIFF_LINE_KIND_ADD
	case app.TranscriptDiffDel:
		return transcriptv1.TranscriptDiffLineKind_TRANSCRIPT_DIFF_LINE_KIND_DEL
	}
	return transcriptv1.TranscriptDiffLineKind_TRANSCRIPT_DIFF_LINE_KIND_UNSPECIFIED
}

func protoTerminalBody(body *app.TranscriptTerminalBody) *transcriptv1.TranscriptTerminalBody {
	out := &transcriptv1.TranscriptTerminalBody{Command: body.Command, Output: body.Output, CommandPrefix: body.CommandPrefix}
	for _, span := range body.Spans {
		out.Spans = append(out.Spans, &transcriptv1.TranscriptTerminalSpan{
			Start: safeUint32(span.Start), End: safeUint32(span.End), Fg: safeUint32(span.FG), Bold: span.Bold, Dim: span.Dim,
		})
	}
	return out
}

func protoEntriesBody(body *app.TranscriptEntriesBody) *transcriptv1.TranscriptEntriesBody {
	out := &transcriptv1.TranscriptEntriesBody{Total: safeUint32(body.Total), Note: body.Note}
	for _, entry := range body.Entries {
		out.Entries = append(out.Entries, &transcriptv1.TranscriptDetailEntry{Path: entry.Path, Line: uint64(max(entry.Line, 0))})
	}
	return out
}

func protoTableBody(body *app.TranscriptTableBody) *transcriptv1.TranscriptTableBody {
	out := &transcriptv1.TranscriptTableBody{
		Columns: body.Columns, TotalRows: safeUint32(body.TotalRows), Note: body.Note, CsvText: body.CSV, JsonText: body.JSON,
		CopyCsvLabel: body.CopyCSV, CopiedCsvLabel: body.CopiedCSV, CopyJsonLabel: body.CopyJSON, CopiedJsonLabel: body.CopiedJSON,
		Raw: body.Raw, TableLabel: body.TableLabel, RawLabel: body.RawLabel, EmptyNote: body.EmptyNote,
		RowsLabel: body.RowsLabel, ColumnsNote: body.ColumnsNote, CopyNote: body.CopyNote,
	}
	for _, row := range body.Rows {
		wire := &transcriptv1.TranscriptTableRow{}
		for _, cell := range row {
			wire.Cells = append(wire.Cells, &transcriptv1.TranscriptTableCell{Kind: protoCellKind(cell.Kind), Text: cell.Text})
		}
		out.Rows = append(out.Rows, wire)
	}
	return out
}

func protoCellKind(kind app.TranscriptCellKind) transcriptv1.TranscriptTableCellKind {
	switch kind {
	case app.TranscriptCellNull:
		return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_NULL
	case app.TranscriptCellBool:
		return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_BOOL
	case app.TranscriptCellNumber:
		return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_NUMBER
	case app.TranscriptCellString:
		return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_STRING
	case app.TranscriptCellJSON:
		return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_JSON
	}
	return transcriptv1.TranscriptTableCellKind_TRANSCRIPT_TABLE_CELL_KIND_UNSPECIFIED
}

func protoMcpErrorBody(body *app.TranscriptMcpErrorBody) *transcriptv1.TranscriptMcpErrorBody {
	return &transcriptv1.TranscriptMcpErrorBody{
		Code: body.Code, Message: body.Message, Details: body.Details, Raw: body.Raw, ErrorLabel: body.ErrorLabel,
		ShowDetailsLabel: body.ShowDetails, HideDetailsLabel: body.HideDetails, DetailsLabel: body.DetailsLabel, RawLabel: body.RawLabel,
	}
}
