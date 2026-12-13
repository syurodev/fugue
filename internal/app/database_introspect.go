package app

import (
	"context"

	"github.com/syurodev/fugue/internal/database"
)

// The introspection result types are the database package's.
type (
	// DBSchemaList is the result of ListSchemas.
	DBSchemaList = database.SchemaList
	// DBObjectList is the result of ListObjects.
	DBObjectList = database.ObjectList
	// DBTableDescription is the result of DescribeTable.
	DBTableDescription = database.TableDescription
	// DBDDL is the result of TableDdl.
	DBDDL = database.DDL
	// DBCompletion is the result of CompletionSnapshot.
	DBCompletion = database.Completion
	// DBIdent is a name a server sent, exact and for display.
	DBIdent = database.Ident
	// DBCatalogWarning says what a partial catalog result lacks.
	DBCatalogWarning = database.Warning
	// DBColumn is one column of a described table.
	DBColumn = database.Column
	// DBKey is a primary or unique key.
	DBKey = database.Key
	// DBForeignKey is one foreign key.
	DBForeignKey = database.ForeignKey
)

// ListSchemas lists the schemas a connection shows, or with ignoreFilter every
// schema the server has. A filtered result is shared with the cache and must
// not be changed.
func (s *DatabaseService) ListSchemas(ctx context.Context, principal, id, workspaceID, db string, ignoreFilter bool) (*DBSchemaList, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	read := s.svc.ListSchemas
	if ignoreFilter {
		read = s.svc.ListSchemasUnfiltered
	}
	out, err := read(ctx, id, workspaceID, db)
	return out, dbErr("list database schemas", err)
}

// ListObjects lists the objects of a schema, names only.
func (s *DatabaseService) ListObjects(ctx context.Context, principal, id, workspaceID, db, schema string) (*DBObjectList, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.ListObjects(ctx, id, workspaceID, db, schema)
	return out, dbErr("list database objects", err)
}

// DescribeTable describes a table, view or materialized view.
func (s *DatabaseService) DescribeTable(ctx context.Context, principal, id, workspaceID, db, schema, table string) (*DBTableDescription, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.DescribeTable(ctx, id, workspaceID, db, schema, table)
	return out, dbErr("describe database table", err)
}

// TableDdl returns the CREATE statement of a table, view or materialized view.
func (s *DatabaseService) TableDdl(ctx context.Context, principal, id, workspaceID, db, schema, table string) (*DBDDL, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.TableDdl(ctx, id, workspaceID, db, schema, table)
	return out, dbErr("read database table ddl", err)
}

// RefreshSchema drops the cached catalog of a schema, or of the whole database.
func (s *DatabaseService) RefreshSchema(ctx context.Context, principal, id, workspaceID, db, schema string) error {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return err
	}
	return dbErr("refresh database schema", s.svc.RefreshSchema(ctx, id, workspaceID, db, schema))
}

// CompletionSnapshot returns the tables and columns of the chosen schemas.
func (s *DatabaseService) CompletionSnapshot(ctx context.Context, principal, id, workspaceID, db string, schemas []string) (*DBCompletion, error) {
	if err := requireDatabaseAppPrincipal(principal); err != nil {
		return nil, err
	}
	out, err := s.svc.CompletionSnapshot(ctx, id, workspaceID, db, schemas)
	return out, dbErr("read database completion snapshot", err)
}
