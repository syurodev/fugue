package database

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// execIn runs statements in one database of the live server as the CI user.
func execIn(t *testing.T, srv liveServer, database string, statements ...string) {
	t.Helper()
	cfg, err := pgx.ParseConfig(fmt.Sprintf("host=%s port=%d user=%s password=%s dbname=%s sslmode=disable", srv.host, srv.port, itUser, itPhrase, database))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.WithoutCancel(t.Context())
	conn, err := pgx.ConnectConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := conn.Close(ctx); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	for _, s := range statements {
		if _, err = conn.Exec(ctx, s); err != nil {
			t.Fatalf("%.60q: %v", s, err)
		}
	}
}

const fug316Table = "fug316_items"

// multiDB is a role with a database of its own, a second database holding a
// table, and a connection saved as that role with no database.
type multiDB struct {
	*catalogLive
	id, user, second string
	// largeObjects is the count of large objects before the test touches the second database.
	largeObjects string
}

func newMultiDB(t *testing.T, srv liveServer) *multiDB {
	t.Helper()
	l := newCatalogLive(t, srv)
	base := strings.ReplaceAll(l.prefix, "_", "")
	m := &multiDB{catalogLive: l, user: base + "u", second: base + "two"}
	// Cleanup is registered before anything is created.
	l.cleanup("DROP DATABASE IF EXISTS "+quotePG(m.second)+" WITH (FORCE)", "DROP DATABASE IF EXISTS "+quotePG(m.user)+" WITH (FORCE)", "DROP ROLE IF EXISTS "+quotePG(m.user))
	l.admin.exec(fmt.Sprintf("CREATE ROLE %s LOGIN PASSWORD '%s'", quotePG(m.user), itPhrase))
	l.admin.exec("CREATE DATABASE " + quotePG(m.user) + " OWNER " + quotePG(m.user))
	l.admin.exec("CREATE DATABASE " + quotePG(m.second) + " OWNER " + quotePG(m.user))
	qualified := schemaPublic + "." + fug316Table
	execIn(t, srv, m.second, "ALTER SCHEMA public OWNER TO "+quotePG(m.user),
		"CREATE TABLE "+qualified+" (id int PRIMARY KEY, label text)", "INSERT INTO "+qualified+" VALUES (1, 'one'), (2, 'two')",
		"ALTER TABLE "+qualified+" OWNER TO "+quotePG(m.user),
		// A function that switches the read-only default off, and one that writes: a filter may call either.
		"CREATE FUNCTION fug_flip() RETURNS text LANGUAGE sql AS $$ SELECT set_config('default_transaction_read_only', 'off', false) $$",
		"CREATE FUNCTION fug_write() RETURNS int LANGUAGE sql AS $$ INSERT INTO "+qualified+" VALUES (99, 'x') RETURNING 1 $$")
	c := srv.conn()
	c.User, c.Database = m.user, ""
	m.id = l.f.saveLive(&c).ID
	m.largeObjects = l.admin.one("SELECT count(*) FROM pg_largeobject_metadata")
	return m
}

func (m *multiDB) hasTable(database string) bool {
	m.t.Helper()
	objs, err := m.f.svc.ListObjects(m.t.Context(), m.id, "", database, schemaPublic)
	if err != nil {
		m.t.Fatal(err)
	}
	for i := range objs.Objects {
		if objs.Objects[i].Name.Name == fug316Table {
			return true
		}
	}
	return false
}

// assertWorkbench reads the second database's table through a session bound to it.
func (m *multiDB) assertWorkbench() {
	m.t.Helper()
	ctx := m.t.Context()
	sess, err := m.f.svc.OpenDatabaseSession(ctx, m.id, "", m.second)
	if err != nil {
		m.t.Fatal(err)
	}
	m.t.Cleanup(func() {
		if closeErr := m.f.svc.CloseSession(context.WithoutCancel(ctx), sess.ID, ""); closeErr != nil {
			m.t.Error(closeErr)
		}
	})
	out, err := m.f.svc.BrowseTable(ctx, &BrowseInput{SessionID: sess.ID, Schema: schemaPublic, Table: fug316Table, SortColumn: -1})
	if err != nil || len(out.Result.Rows) != 2 {
		m.t.Fatalf("the workbench read %+v, %v; want 2 rows", out.Result.Rows, err)
	}
	count, err := m.f.svc.CountRows(ctx, &CountInput{SessionID: sess.ID, Schema: schemaPublic, Table: fug316Table})
	if err != nil || count.Rows != 2 {
		m.t.Fatalf("CountRows = %+v, %v", count, err)
	}
	m.assertBrowseOnly(sess.ID)
	m.assertFiltersReadOnly(sess.ID)
	m.assertPoolReadOnly()
	m.assertFlipIsCaught()
}

// wantClosedSession accepts the two ways a closed session refuses: the refusal itself,
// or the session already gone because its close ran first.
func wantClosedSession(t *testing.T, err error) {
	t.Helper()
	if code := errcode.CodeOf(err); code != errcode.FailedPrecondition && code != errcode.DatabaseSessionNotFound {
		t.Fatalf("error = %v, want failed_precondition or session_not_found", err)
	}
}

// assertFlipIsCaught checks that a filter calling an existing function that
// turns the read-only default off cannot be followed by a write: the session is
// refused afterwards and no row is written.
func (m *multiDB) assertFlipIsCaught() {
	m.t.Helper()
	ctx := m.t.Context()
	sess, err := m.f.svc.OpenDatabaseSession(ctx, m.id, "", m.second)
	if err != nil {
		m.t.Fatal(err)
	}
	m.t.Cleanup(func() {
		if closeErr := m.f.svc.CloseSession(context.WithoutCancel(ctx), sess.ID, ""); closeErr != nil {
			m.t.Error(closeErr)
		}
	})
	in := BrowseInput{SessionID: sess.ID, Schema: schemaPublic, Table: fug316Table, SortColumn: -1}
	// The flip passes the name checks; it may succeed or be caught at once.
	flip := in
	flip.Filter = "fug_flip() <> ''"
	if _, err = m.f.svc.BrowseTable(ctx, &flip); err != nil {
		wantClosedSession(m.t, err)
	}
	write := in
	write.Filter = "fug_write() = 1"
	_, err = m.f.svc.BrowseTable(ctx, &write)
	wantClosedSession(m.t, err)
	_, err = m.f.svc.BrowseTable(ctx, &in)
	if err == nil {
		m.t.Fatal("a session that lost its read-only state served another read")
	}
	if rows := queryIn(m.t, m.srv, m.second, "SELECT count(*)::text FROM "+schemaPublic+"."+fug316Table+" WHERE id = 99"); rows != "0" {
		m.t.Fatalf("the write went through: %s row(s) with id 99", rows)
	}
}

// assertFiltersReadOnly checks that a filter with a side effect on another
// database is refused for the browse and the count, and a plain one still runs.
func (m *multiDB) assertFiltersReadOnly(session string) {
	m.t.Helper()
	ctx := m.t.Context()
	for _, filter := range []string{
		"lo_create(0) > 0", "set_config('application_name', 'x', false) <> ''", "nextval('fug316_seq') > 0", "setval('fug316_seq', 1) > 0",
		"set_config('default_transaction_read_only', 'off', false) = 'off'", "dblink_exec('x', 'y') <> ''", "pg_terminate_backend(1)",
	} {
		_, err := m.f.svc.BrowseTable(ctx, &BrowseInput{SessionID: session, Schema: schemaPublic, Table: fug316Table, Filter: filter, SortColumn: -1})
		wantCode(m.t, err, errcode.FailedPrecondition)
		_, err = m.f.svc.CountRows(ctx, &CountInput{SessionID: session, Schema: schemaPublic, Table: fug316Table, Filter: filter})
		wantCode(m.t, err, errcode.FailedPrecondition)
	}
	out, err := m.f.svc.BrowseTable(ctx, &BrowseInput{SessionID: session, Schema: schemaPublic, Table: fug316Table, Filter: "id = 1", SortColumn: -1})
	if err != nil || len(out.Result.Rows) != 1 {
		m.t.Fatalf("a plain filter: %+v, %v", out.Result.Rows, err)
	}
	if n := m.admin.one("SELECT count(*) FROM pg_largeobject_metadata"); n != m.largeObjects {
		m.t.Fatalf("large objects went from %s to %s", m.largeObjects, n)
	}
}

// assertPoolReadOnly checks that the server itself refuses a write on the pool
// of another database, whatever the host would have let through.
func (m *multiDB) assertPoolReadOnly() {
	m.t.Helper()
	ctx := m.t.Context()
	conn, err := m.f.svc.Get(ctx, m.id, "")
	if err != nil {
		m.t.Fatal(err)
	}
	lease, err := m.f.svc.acquireFor(ctx, &conn, "", m.second)
	if err != nil {
		m.t.Fatal(err)
	}
	defer lease.Release()
	c, err := lease.Handle().OpenConn(ctx)
	if err != nil {
		m.t.Fatal(err)
	}
	defer c.Discard(ctx)
	rs, err := c.Query(ctx, "DELETE FROM "+schemaPublic+"."+fug316Table)
	if err == nil {
		rs.Next()
		err = rs.Err()
		rs.Close(ctx)
	}
	if err == nil {
		m.t.Fatal("the pool of another database let a write through")
	}
}

// assertBrowseOnly checks that a session bound to another database runs no SQL,
// transaction or export, and that the refused write changed nothing.
func (m *multiDB) assertBrowseOnly(session string) {
	m.t.Helper()
	ctx := m.t.Context()
	table := schemaPublic + "." + fug316Table
	for _, sql := range []string{selectOne, "BEGIN; DELETE FROM " + table + "; COMMIT", "DELETE FROM " + table} {
		_, err := m.f.svc.RunQuery(ctx, &RunInput{SessionID: session, SQL: sql})
		wantCode(m.t, err, errcode.FailedPrecondition)
	}
	_, err := m.f.svc.Commit(ctx, session, "")
	wantCode(m.t, err, errcode.FailedPrecondition)
	_, err = m.f.svc.Rollback(ctx, session, "")
	wantCode(m.t, err, errcode.FailedPrecondition)
	_, err = m.f.svc.ExportResult(ctx, &ExportInput{SessionID: session, SQL: selectOne, Owner: "o"})
	wantCode(m.t, err, errcode.FailedPrecondition)
	_, err = m.f.svc.RegisterExportGrant(ctx, &ExportGrantInput{SessionID: session, Owner: "o", Path: m.t.TempDir() + "/out.csv"})
	wantCode(m.t, err, errcode.FailedPrecondition)
	// Reads of the session still work, and the table is intact.
	if tx, txErr := m.f.svc.TransactionState(ctx, session, ""); txErr != nil || tx.Open {
		m.t.Fatalf("TransactionState = %+v, %v", tx, txErr)
	}
	count, err := m.f.svc.CountRows(ctx, &CountInput{SessionID: session, Schema: schemaPublic, Table: fug316Table})
	if err != nil || count.Rows != 2 {
		m.t.Fatalf("after the refused statements CountRows = %+v, %v", count, err)
	}
}

// assertDefaultIsOwn checks that the database the server opens for the login
// is served by the connection's own pool, with no session bound elsewhere.
func (m *multiDB) assertDefaultIsOwn() {
	m.t.Helper()
	ctx := m.t.Context()
	if _, err := m.f.svc.ListSchemas(ctx, m.id, "", ""); err != nil {
		m.t.Fatal(err)
	}
	sess, err := m.f.svc.OpenDatabaseSession(ctx, m.id, "", m.user)
	if err != nil {
		m.t.Fatal(err)
	}
	m.t.Cleanup(func() {
		if closeErr := m.f.svc.CloseSession(context.WithoutCancel(ctx), sess.ID, ""); closeErr != nil {
			m.t.Error(closeErr)
		}
	})
	if got, ok := m.f.svc.sessions.get(sess.ID); !ok || got.database != "" {
		m.t.Fatalf("a session on the default database is bound to %q, want the own pool", got.database)
	}
	if _, err = m.f.svc.RunQuery(ctx, &RunInput{SessionID: sess.ID, SQL: selectOne}); err != nil {
		m.t.Fatalf("the default database must run SQL: %v", err)
	}
}

// assertRefused checks that names the server does not list, or that are no
// identifier, open no pool and no session.
func (m *multiDB) assertRefused() {
	m.t.Helper()
	ctx := m.t.Context()
	for _, bad := range []string{"fug316_not_a_database", "postgres; DROP DATABASE x", "nul\x00name"} {
		_, err := m.f.svc.ListSchemas(ctx, m.id, "", bad)
		wantCode(m.t, err, errcode.InvalidArgument)
		if _, err = m.f.svc.OpenDatabaseSession(ctx, m.id, "", bad); err == nil {
			m.t.Fatalf("a session on database %q was opened", bad)
		}
	}
}

// assertCatalog reads the second database's catalog through the connection.
func (m *multiDB) assertCatalog() {
	m.t.Helper()
	ctx := m.t.Context()
	names, err := m.f.svc.ListDatabases(ctx, m.id, "")
	if err != nil || !slices.Contains(names, m.user) || !slices.Contains(names, m.second) {
		m.t.Fatalf("databases = %v, %v; want %q and %q", names, err, m.user, m.second)
	}
	list, err := m.f.svc.ListSchemas(ctx, m.id, "", m.second)
	if err != nil || !hasSchema(list, schemaPublic) {
		m.t.Fatalf("schemas of %q = %+v, %v", m.second, list, err)
	}
	if !m.hasTable(m.second) || m.hasTable(m.user) {
		m.t.Fatal("the table must be listed in the second database and only there")
	}
	d, err := m.f.svc.DescribeTable(ctx, m.id, "", m.second, schemaPublic, fug316Table)
	if err != nil || len(d.Columns) != 2 {
		m.t.Fatalf("DescribeTable = %+v, %v", d, err)
	}
}

// queryIn returns the single value a query gives in one database of the live server.
func queryIn(t *testing.T, srv liveServer, database, query string) string {
	t.Helper()
	ctx := context.WithoutCancel(t.Context())
	cfg, err := pgx.ParseConfig(fmt.Sprintf("host=%s port=%d user=%s password=%s dbname=%s sslmode=disable", srv.host, srv.port, itUser, itPhrase, database))
	if err != nil {
		t.Fatal(err)
	}
	conn, err := pgx.ConnectConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := conn.Close(ctx); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	var v string
	if err = conn.QueryRow(ctx, query).Scan(&v); err != nil {
		t.Fatal(err)
	}
	return v
}

// FUG-316: a PostgreSQL connection with no database lists the server's
// databases; expanding a second one reads its own catalog, the table workbench
// reads its table, and a database the server does not list is refused.
func TestFUG316ConnectionWithoutDatabaseBrowsesAnotherDatabase(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EnginePostgres {
			continue
		}
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			m := newMultiDB(t, srv)
			m.assertCatalog()
			m.assertWorkbench()
			m.assertDefaultIsOwn()
			m.assertRefused()
		})
	}
}
