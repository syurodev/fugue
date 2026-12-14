package app

import (
	"context"

	"github.com/syurodev/fugue/internal/database"
)

// The query types are the database types; the transport maps proto to them.
type (
	// DBSessionInfo is an open query session.
	DBSessionInfo = database.SessionInfo
	// DBRunInput is a RunQuery request.
	DBRunInput = database.RunInput
	// DBRunOutput is the outcome of a run.
	DBRunOutput = database.RunOutput
	// DBResult is the outcome of one statement.
	DBResult = database.Result
	// DBCell is the whole value of a cell a page cut.
	DBCell = database.Cell
	// DBTxInfo is the transaction state of a session.
	DBTxInfo = database.TxInfo
	// DBHistoryEntry is one run of one statement.
	DBHistoryEntry = database.HistoryEntry
	// DBExportInput is an export request.
	DBExportInput = database.ExportInput
	// DBExportGrantInput registers the file a save dialog chose.
	DBExportGrantInput = database.ExportGrantInput
	// DBExportGrant is a one-time token for that file.
	DBExportGrant = database.ExportGrant
	// DBExportOutput says what an export wrote.
	DBExportOutput = database.ExportOutput
	// DBExportFormat is a file format of an export.
	DBExportFormat = database.ExportFormat
	// DBHistorySource says who ran a statement.
	DBHistorySource = database.HistorySource
	// DBValueKind is the type of a cell.
	DBValueKind = database.ValueKind
	// DBValue is one typed cell.
	DBValue = database.Value
	// DBResultColumn describes a result column.
	DBResultColumn = database.ResultColumn
)

// OpenSession opens a query session on a connection.
func (s *DatabaseService) OpenSession(ctx context.Context, principal, connectionID, workspaceID string) (DBSessionInfo, error) {
	return s.OpenDatabaseSession(ctx, principal, connectionID, workspaceID, "")
}

// OpenDatabaseSession opens a query session on one database of a PostgreSQL
// connection saved with no database; an empty database is the connection's own.
func (s *DatabaseService) OpenDatabaseSession(ctx context.Context, principal, connectionID, workspaceID, database string) (DBSessionInfo, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBSessionInfo{}, err
	}
	out, err := s.svc.OpenDatabaseSession(ctx, connectionID, workspaceID, database)
	return out, dbErr("open database session", err)
}

// CloseSession closes a query session and cancels what it runs.
func (s *DatabaseService) CloseSession(ctx context.Context, principal, sessionID, workspaceID string) error {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return err
	}
	return dbErr("close database session", s.svc.CloseSession(ctx, sessionID, workspaceID))
}

// RunQuery runs the statements of the SQL on the session. A statement that fails
// on the server is in the output, not an error.
func (s *DatabaseService) RunQuery(ctx context.Context, principal string, in *DBRunInput) (DBRunOutput, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBRunOutput{}, err
	}
	out, err := s.svc.RunQuery(ctx, in)
	return out, dbErr("run database query", err)
}

// FetchPage reads the next page of a run's last result.
func (s *DatabaseService) FetchPage(ctx context.Context, principal, sessionID, workspaceID, queryID string, pageRows int) (DBResult, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBResult{}, err
	}
	out, err := s.svc.FetchPage(ctx, sessionID, workspaceID, queryID, pageRows)
	return out, dbErr("fetch database page", err)
}

// FetchCell reads a cell a page cut.
func (s *DatabaseService) FetchCell(ctx context.Context, principal, sessionID, workspaceID, queryID string, result int, row int64, column int) (DBCell, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBCell{}, err
	}
	out, err := s.svc.FetchCell(ctx, sessionID, workspaceID, queryID, result, row, column)
	return out, dbErr("fetch database cell", err)
}

// CancelQuery stops the statement the session runs now.
func (s *DatabaseService) CancelQuery(ctx context.Context, principal, sessionID, workspaceID string) (bool, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return false, err
	}
	out, err := s.svc.CancelQuery(ctx, sessionID, workspaceID)
	return out, dbErr("cancel database query", err)
}

// TransactionState reports the transaction state of a session.
func (s *DatabaseService) TransactionState(ctx context.Context, principal, sessionID, workspaceID string) (DBTxInfo, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBTxInfo{}, err
	}
	out, err := s.svc.TransactionState(ctx, sessionID, workspaceID)
	return out, dbErr("read database transaction state", err)
}

// Commit commits the session's open transaction.
func (s *DatabaseService) Commit(ctx context.Context, principal, sessionID, workspaceID string) (DBTxInfo, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBTxInfo{}, err
	}
	out, err := s.svc.Commit(ctx, sessionID, workspaceID)
	return out, dbErr("commit database transaction", err)
}

// Rollback rolls the session's open transaction back.
func (s *DatabaseService) Rollback(ctx context.Context, principal, sessionID, workspaceID string) (DBTxInfo, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBTxInfo{}, err
	}
	out, err := s.svc.Rollback(ctx, sessionID, workspaceID)
	return out, dbErr("roll back database transaction", err)
}

// ListHistory returns the newest history entries of a connection.
func (s *DatabaseService) ListHistory(ctx context.Context, principal, connectionID, workspaceID, search string, limit int) ([]DBHistoryEntry, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.ListHistory(ctx, connectionID, workspaceID, search, limit)
	return out, dbErr("list database history", err)
}

// ClearHistory deletes the history of a connection.
func (s *DatabaseService) ClearHistory(ctx context.Context, principal, connectionID, workspaceID string) (int64, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return 0, err
	}
	out, err := s.svc.ClearHistory(ctx, connectionID, workspaceID)
	return out, dbErr("clear database history", err)
}

// RegisterExportGrant records the save dialog's path and returns its token.
func (s *DatabaseService) RegisterExportGrant(ctx context.Context, principal string, in *DBExportGrantInput) (DBExportGrant, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBExportGrant{}, err
	}
	out, err := s.svc.RegisterExportGrant(ctx, in)
	return out, dbErr("register database export grant", err)
}

// ExportResult streams the rows of a read statement to a file.
func (s *DatabaseService) ExportResult(ctx context.Context, principal string, in *DBExportInput) (DBExportOutput, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBExportOutput{}, err
	}
	out, err := s.svc.ExportResult(ctx, in)
	return out, dbErr("export database result", err)
}
