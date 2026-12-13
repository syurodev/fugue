package hostapi

import (
	"math"
	"strings"

	"github.com/syurodev/fugue/internal/app"
	databasev1 "github.com/syurodev/fugue/pkg/pb/fugue/database/v1"
)

// pageRows clamps a proto uint32 to an int the service takes; the service
// applies its own limits.
func pageRows(n uint32) int { return int(min(n, math.MaxInt32)) }

// exportFormat maps the proto enum to the host's format names; an unspecified or
// unknown value maps to a name the service refuses.
func exportFormat(f databasev1.DbExportFormat) app.DBExportFormat {
	return app.DBExportFormat(strings.ToLower(strings.TrimPrefix(f.String(), "DB_EXPORT_FORMAT_")))
}

func protoHistorySource(s app.DBHistorySource) databasev1.DbHistorySource {
	return databasev1.DbHistorySource(databasev1.DbHistorySource_value["DB_HISTORY_SOURCE_"+strings.ToUpper(string(s))])
}

func protoTxState(t *app.DBTxInfo) *databasev1.DbTransactionState {
	return &databasev1.DbTransactionState{Open: t.Open, Failed: t.Failed, Running: t.Running}
}

func protoValueKind(k app.DBValueKind) databasev1.DbValueKind {
	names := [...]string{"NULL", "BOOL", "INT", "BIG_INT", "DECIMAL", "FLOAT", "TEXT", "BINARY", "DATE", "TIME", "TIMESTAMP", "JSON", "OTHER"}
	if int(k) >= len(names) {
		return databasev1.DbValueKind_DB_VALUE_KIND_OTHER
	}
	return databasev1.DbValueKind(databasev1.DbValueKind_value["DB_VALUE_KIND_"+names[k]])
}

func protoValue(v *app.DBValue) *databasev1.DbValue {
	return &databasev1.DbValue{Kind: protoValueKind(v.Kind), BoolValue: v.Bool, IntValue: v.Int, Text: v.Text, Length: v.Len, Truncated: v.Truncated}
}

func protoColumn(c *app.DBResultColumn) *databasev1.DbResultColumn {
	return &databasev1.DbResultColumn{
		Name: c.Name, TypeName: c.TypeName, Nullable: c.Nullable,
		SourceSchema: c.SourceSchema, SourceTable: c.SourceTable, SourceColumn: c.SourceColumn,
	}
}

func protoDBResult(r *app.DBResult) *databasev1.DbResult {
	out := &databasev1.DbResult{
		Index: safeUint32(r.Index), Kind: databasev1.DbStatementKind(databasev1.DbStatementKind_value["DB_STATEMENT_KIND_"+strings.ToUpper(string(r.Kind))]),
		StartOffset: safeUint32(r.StartOffset), EndOffset: safeUint32(r.EndOffset),
		HasMore: r.HasMore, Cut: r.Cut, RowsAffected: r.RowsAffected, HasRowsAffected: r.HasRowsAffected,
		DurationMs: r.Duration.Milliseconds(), Notices: r.Notices,
	}
	for _, w := range r.Warnings {
		out.Warnings = append(out.Warnings, string(w))
	}
	for i := range r.Columns {
		out.Columns = append(out.Columns, protoColumn(&r.Columns[i]))
	}
	out.Rows = make([]*databasev1.DbRow, len(r.Rows))
	for i, row := range r.Rows {
		cells := make([]*databasev1.DbValue, len(row))
		for j := range row {
			cells[j] = protoValue(&row[j])
		}
		out.Rows[i] = &databasev1.DbRow{Cells: cells}
	}
	if r.Err != nil {
		out.Error = protoStatementError(r.Err)
	}
	return out
}

func protoStatementError(e *app.DBStatementError) *databasev1.DbStatementError {
	return &databasev1.DbStatementError{ErrorCode: string(e.Code), SqlState: e.SQLState, Message: e.Message, Position: safeUint32(e.Position)}
}

// fkJump maps the proto jump; nil stays nil.
func fkJump(j *databasev1.DbFkJump) *app.DBFKJump {
	if j == nil {
		return nil
	}
	out := &app.DBFKJump{SourceSchema: j.GetSourceSchema(), SourceTable: j.GetSourceTable(), Name: j.GetForeignKey()}
	for _, v := range j.GetValues() {
		out.Values = append(out.Values, app.DBValue{
			Kind: valueKind(v.GetKind()), Bool: v.GetBoolValue(), Int: v.GetIntValue(), Text: v.GetText(), Len: v.GetLength(), Truncated: v.GetTruncated(),
		})
	}
	return out
}

// valueKind is the inverse of protoValueKind; an unknown kind becomes Other.
func valueKind(k databasev1.DbValueKind) app.DBValueKind {
	names := [...]string{"NULL", "BOOL", "INT", "BIG_INT", "DECIMAL", "FLOAT", "TEXT", "BINARY", "DATE", "TIME", "TIMESTAMP", "JSON", "OTHER"}
	for i, n := range names {
		if databasev1.DbValueKind_value["DB_VALUE_KIND_"+n] == int32(k) {
			return app.DBValueKind(i)
		}
	}
	return app.DBValueKind(len(names) - 1)
}

func wrapTxState(s *databasev1.DbTransactionState) *databasev1.TransactionStateResponse {
	return &databasev1.TransactionStateResponse{State: s}
}

func wrapCommit(s *databasev1.DbTransactionState) *databasev1.CommitResponse {
	return &databasev1.CommitResponse{State: s}
}

func wrapRollback(s *databasev1.DbTransactionState) *databasev1.RollbackResponse {
	return &databasev1.RollbackResponse{State: s}
}

func wrapClosed(struct{}) *databasev1.CloseSessionResponse { return &databasev1.CloseSessionResponse{} }

func wrapCanceled(canceled bool) *databasev1.CancelQueryResponse {
	return &databasev1.CancelQueryResponse{Canceled: canceled}
}

func wrapCleared(n int64) *databasev1.ClearHistoryResponse {
	return &databasev1.ClearHistoryResponse{Cleared: n}
}
