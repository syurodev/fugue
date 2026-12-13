package app

import (
	"context"

	"github.com/syurodev/fugue/internal/database"
)

// The table workbench's types are the database types; the transport maps proto to them.
type (
	// DBBrowseInput is a BrowseTable request.
	DBBrowseInput = database.BrowseInput
	// DBBrowseOutput is the first page of a browsed table.
	DBBrowseOutput = database.BrowseOutput
	// DBFKJump is a jump along a foreign key.
	DBFKJump = database.FKJump
	// DBCountInput is a CountRows request.
	DBCountInput = database.CountInput
	// DBCountOutput is an exact row count.
	DBCountOutput = database.CountOutput
	// DBStatementError is a statement the server refused.
	DBStatementError = database.StatementError
)

// BrowseTable reads a table through the session.
func (s *DatabaseService) BrowseTable(ctx context.Context, principal string, in *DBBrowseInput) (DBBrowseOutput, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBBrowseOutput{}, err
	}
	out, err := s.svc.BrowseTable(ctx, in)
	return out, dbErr("browse database table", err)
}

// CountRows counts the rows of a table exactly.
func (s *DatabaseService) CountRows(ctx context.Context, principal string, in *DBCountInput) (DBCountOutput, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return DBCountOutput{}, err
	}
	out, err := s.svc.CountRows(ctx, in)
	return out, dbErr("count database rows", err)
}
