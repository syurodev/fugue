package database

import (
	"fmt"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func hasWarning(ws []Warning, code, schema string) bool {
	for _, w := range ws {
		if w.Code == code && (schema == "" || w.Schema == schema) {
			return true
		}
	}
	return false
}

func objectNames(l *ObjectList) map[string]ObjectKind {
	out := map[string]ObjectKind{}
	for i := range l.Objects {
		out[l.Objects[i].Name.Name] = l.Objects[i].Kind
	}
	return out
}

// quoter returns the identifier quoting of the engine under test.
func (l *catalogLive) quoter() func(string) string {
	if l.srv.engine == EngineMySQL {
		return quoteMy
	}
	return quotePG
}

// qualified names an object in the engine's own way: MySQL tables of the CI
// database are written without a schema.
func (l *catalogLive) qualified(schema, table string) string {
	if l.srv.engine == EngineMySQL {
		return quoteMy(table)
	}
	return quotePG(schema) + "." + quotePG(table)
}

// DB-E11: a role that may not use one schema gets what it can read and a
// warning, not a failed call. MySQL shows a user only the schemas it holds a
// privilege on, so there the schema is simply not visible.
func TestDBE11PartialPermissionGivesWarningsAndTheRest(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			l.buildFixture()
			if srv.engine == EnginePostgres {
				user := strings.ReplaceAll(l.prefix, "_", "") + "ro"
				l.cleanup("DROP OWNED BY "+quotePG(user), "DROP ROLE "+quotePG(user))
				l.admin.exec(fmt.Sprintf("CREATE ROLE %s LOGIN PASSWORD '%s'", quotePG(user), itPhrase))
				l.admin.exec(fmt.Sprintf("GRANT USAGE ON SCHEMA %s, %s TO %s", quotePG(l.schema("a")), quotePG(l.schema("b")), quotePG(user)))
				l.assertPartialPG(l.save(user))
				return
			}
			l.assertPartialMySQL(l.save(itUser))
		})
	}
}

func (l *catalogLive) assertPartialMySQL(id string) {
	t, ctx := l.t, l.t.Context()
	objs, err := l.f.svc.ListObjects(ctx, id, "", "", "mysql")
	if err != nil || len(objs.Objects) != 0 || !hasWarning(objs.Warnings, WarnNotVisible, "mysql") {
		t.Fatalf("ListObjects(mysql) = %+v, %v", objs, err)
	}
	ok, err := l.f.svc.ListObjects(ctx, id, "", "", itDatabase)
	if err != nil || objectNames(ok)[l.table("parent")] != KindTable {
		t.Fatalf("ListObjects(%s) = %+v, %v", itDatabase, ok, err)
	}
}

func (l *catalogLive) assertPartialPG(id string) {
	t, ctx, locked := l.t, l.t.Context(), l.schema("locked")
	schemas, err := l.f.svc.ListSchemas(ctx, id, "", "")
	if err != nil {
		t.Fatal(err)
	}
	access := map[string]bool{}
	for i := range schemas.Schemas {
		access[schemas.Schemas[i].Name.Name] = schemas.Schemas[i].Accessible
	}
	if !access[l.schema("a")] || access[locked] || !hasWarning(schemas.Warnings, WarnPermissionDenied, locked) {
		t.Fatalf("schemas = %+v warnings %+v", access, schemas.Warnings)
	}
	objs, err := l.f.svc.ListObjects(ctx, id, "", "", locked)
	if err != nil || len(objs.Objects) != 0 || !hasWarning(objs.Warnings, WarnPermissionDenied, locked) {
		t.Fatalf("ListObjects(locked) = %+v, %v: a schema without USAGE must not list its objects", objs, err)
	}
	a, err := l.f.svc.ListObjects(ctx, id, "", "", l.schema("a"))
	if err != nil || objectNames(a)["parent"] != KindTable {
		t.Fatalf("ListObjects(a) = %+v, %v", a, err)
	}
	l.assertPartialDescribe(id)
}

// assertDDLIgnoresLockedKeys checks that a key another schema holds on this
// table is not part of its DDL: the warning about the locked schema must not
// withhold the text.
func (l *catalogLive) assertDDLIgnoresLockedKeys(id string) {
	ddl, err := l.f.svc.TableDdl(l.t.Context(), id, "", "", l.schema("a"), "parent")
	if err != nil || ddl.Text == "" || len(ddl.Warnings) != 0 {
		l.t.Fatalf("TableDdl(a.parent) = %d bytes, warnings %+v, %v", len(ddl.Text), ddl.Warnings, err)
	}
}

func (l *catalogLive) assertPartialDescribe(id string) {
	l.assertDDLIgnoresLockedKeys(id)
	t, ctx, locked := l.t, l.t.Context(), l.schema("locked")
	d, err := l.f.svc.DescribeTable(ctx, id, "", "", l.schema("a"), "parent")
	if err != nil {
		t.Fatal(err)
	}
	if len(d.ReferencedBy) != 2 || !hasWarning(d.Warnings, WarnPermissionDenied, locked) {
		t.Fatalf("referenced by %d keys, warnings %+v: the key held in the locked schema must be left out and reported", len(d.ReferencedBy), d.Warnings)
	}
	s, err := l.f.svc.DescribeTable(ctx, id, "", "", locked, "secret")
	if err != nil || len(s.Columns) != 0 || !hasWarning(s.Warnings, WarnPermissionDenied, locked) {
		t.Fatalf("DescribeTable(locked.secret) = %+v, %v", s, err)
	}
	comp, err := l.f.svc.CompletionSnapshot(ctx, id, "", "", nil)
	if err != nil {
		t.Fatal(err)
	}
	for i := range comp.Schemas {
		if comp.Schemas[i].Name.Name == locked {
			t.Fatal("the completion snapshot read a schema the role may not use")
		}
	}
}

const (
	hostileTable  = "we\"i`rd'; DROP TABLE t;--\n\u202eevil"
	hostileColumn = "c`ol\"\n\u202d;x"
)

// DB-E11: hostile object names (quotes, ';', bidi characters, newlines) come
// back exactly, show with visible escapes, and never break a statement Fugue
// generates: the DDL, run again, recreates the same name.
func TestDBE11HostileNamesRoundTripExactly(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			schema, table, decoy := l.schema("h"), hostileTable, "t"
			quote := l.quoter()
			if srv.engine == EngineMySQL {
				table, decoy = l.prefix+hostileTable, l.prefix+"t"
				l.cleanup("DROP TABLE IF EXISTS "+quote(table), "DROP TABLE IF EXISTS "+quote(decoy))
			} else {
				l.cleanup("DROP SCHEMA IF EXISTS " + quote(schema) + " CASCADE")
				l.admin.exec("CREATE SCHEMA " + quote(schema))
			}
			l.admin.exec(fmt.Sprintf("CREATE TABLE %s (id int)", l.qualified(schema, decoy)))
			l.admin.exec(fmt.Sprintf("CREATE TABLE %s (id int, %s text)", l.qualified(schema, table), quote(hostileColumn)))
			l.assertHostileRoundTrip(l.save(itUser), schema, table, decoy)
		})
	}
}

func (l *catalogLive) assertHostileRoundTrip(id, schema, table, decoy string) {
	t, ctx, svc := l.t, l.t.Context(), l.f.svc
	objs, err := svc.ListObjects(ctx, id, "", "", schema)
	if err != nil {
		t.Fatal(err)
	}
	shown := ""
	for i := range objs.Objects {
		if objs.Objects[i].Name.Name == table {
			shown = objs.Objects[i].Name.Display
		}
	}
	if shown == "" || strings.ContainsAny(shown, "\n\u202e") || !strings.Contains(shown, `\u{202E}`) || !strings.Contains(shown, `\u{000A}`) {
		t.Fatalf("hostile table: display %q (the exact name must be listed and its display escaped)", shown)
	}
	ddl := l.describeHostile(id, schema, table)
	l.admin.exec("DROP TABLE " + l.qualified(schema, table))
	l.admin.exec(ddl)
	svc.InvalidateCatalog(id)
	again, err := svc.DescribeTable(ctx, id, "", "", schema, table)
	if err != nil || len(again.Columns) != 2 || again.Columns[1].Name.Name != hostileColumn {
		t.Fatalf("the DDL did not recreate the table exactly: %+v, %v", again, err)
	}
	l.assertTableListed(id, schema, decoy)
}

// assertTableListed checks that a table is still listed: the hostile name did
// not run as a statement that dropped it.
func (l *catalogLive) assertTableListed(id, schema, table string) {
	objs, err := l.f.svc.ListObjects(l.t.Context(), id, "", "", schema)
	if err != nil || objectNames(objs)[table] != KindTable {
		l.t.Fatalf("table %q is gone: %+v, %v", table, objs, err)
	}
}

// describeHostile describes the hostile table by its exact name and returns its
// DDL.
func (l *catalogLive) describeHostile(id, schema, table string) string {
	t, ctx, svc := l.t, l.t.Context(), l.f.svc
	d, err := svc.DescribeTable(ctx, id, "", "", schema, table)
	if err != nil {
		t.Fatalf("DescribeTable by the exact name: %v", err)
	}
	if len(d.Columns) != 2 || d.Columns[1].Name.Name != hostileColumn || strings.ContainsAny(d.Columns[1].Name.Display, "\n\u202d") {
		t.Fatalf("columns = %+v", d.Columns)
	}
	ddl, err := svc.TableDdl(ctx, id, "", "", schema, table)
	if err != nil || !ddl.HiddenCharacters {
		t.Fatalf("TableDdl = %+v, %v", ddl, err)
	}
	return ddl.Text
}

// DB-E11: reads are cached until RefreshSchema or an invalidation (the query
// flow's DDL hook), and then see the change.
func TestDBE11CacheHoldsUntilRefreshOrInvalidation(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			l.buildFixture()
			id := l.save(itUser)
			for i, how := range []string{"invalidate", "refresh"} {
				l.assertStaleUntil(id, fmt.Sprintf("late%d", i), how)
			}
		})
	}
}

// assertStaleUntil makes a table behind the cache's back, sees it is not listed
// yet, and sees it listed after the invalidation how names.
func (l *catalogLive) assertStaleUntil(id, name, how string) {
	t, ctx, svc, schema := l.t, l.t.Context(), l.f.svc, l.fixtureSchemas()[0]
	l.cleanup("DROP TABLE IF EXISTS " + l.qualified(schema, l.table(name)))
	before, err := svc.ListObjects(ctx, id, "", "", schema)
	if err != nil {
		t.Fatal(err)
	}
	l.admin.exec("CREATE TABLE " + l.qualified(schema, l.table(name)) + " (id int)")
	cached, err := svc.ListObjects(ctx, id, "", "", schema)
	if err != nil || len(cached.Objects) != len(before.Objects) {
		t.Fatalf("%s: the listing changed without a refresh: %v", how, err)
	}
	if how == "invalidate" {
		svc.InvalidateCatalog(id)
	} else if err = svc.RefreshSchema(ctx, id, "", "", schema); err != nil {
		t.Fatal(err)
	}
	fresh, err := svc.ListObjects(ctx, id, "", "", schema)
	if err != nil || objectNames(fresh)[l.table(name)] != KindTable {
		t.Fatalf("%s: new table not listed: %v", how, err)
	}
}

// The completion snapshot reads only the schemas the connection shows, and the
// sensitive column patterns mark columns on a described table.
func TestCompletionSnapshotHonoursSchemaFilterAndSensitiveColumns(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			l.buildFixture()
			filter := []string{itDatabase}
			if srv.engine == EnginePostgres {
				filter = []string{l.schema("a")}
			}
			id := l.saveWith(itUser, filter, []string{"*." + l.table("parent") + ".code"})
			l.assertFilteredSnapshot(id)
			l.assertSensitiveColumns(id)
		})
	}
}

func (l *catalogLive) assertFilteredSnapshot(id string) {
	t, ctx := l.t, l.t.Context()
	comp, err := l.f.svc.CompletionSnapshot(ctx, id, "", "", nil)
	if err != nil || comp.Truncated || len(comp.Schemas) != 1 {
		t.Fatalf("snapshot = %+v, %v", comp, err)
	}
	found := false
	for i := range comp.Schemas[0].Tables {
		if tb := &comp.Schemas[0].Tables[i]; tb.Name.Name == l.table("parent") {
			found = len(tb.Columns) >= 4 && tb.Columns[0].Name.Name == "id"
		}
	}
	if !found {
		t.Fatalf("the parent table is not in the snapshot: %+v", comp.Schemas[0])
	}
	if l.srv.engine == EnginePostgres {
		if _, err = l.f.svc.ListObjects(ctx, id, "", "", l.schema("b")); errcode.CodeOf(err) != errcode.NotFound {
			t.Fatalf("a schema the filter hides: %v", err)
		}
	}
}

func (l *catalogLive) assertSensitiveColumns(id string) {
	d, err := l.f.svc.DescribeTable(l.t.Context(), id, "", "", l.fixtureSchemas()[0], l.table("parent"))
	if err != nil {
		l.t.Fatal(err)
	}
	for i := range d.Columns {
		if col := &d.Columns[i]; col.Sensitive != (col.Name.Name == "code") {
			l.t.Fatalf("column %q sensitive = %t", col.Name.Name, col.Sensitive)
		}
	}
}

// The estimate of a described table comes from the server's statistics.
func TestDescribeTableEstimatesRows(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			l.buildFixture()
			schema, table := l.fixtureSchemas()[0], l.table("parent")
			analyze := "ANALYZE " + l.qualified(schema, table)
			if srv.engine == EngineMySQL {
				analyze = "ANALYZE TABLE " + quoteMy(table)
			}
			for i := 1; i <= 10; i++ {
				l.admin.exec(fmt.Sprintf("INSERT INTO %s (id, code) VALUES (%d, 'c%d')", l.qualified(schema, table), i, i))
			}
			l.admin.exec(analyze)
			d, err := l.f.svc.DescribeTable(t.Context(), l.save(itUser), "", "", schema, table)
			if err != nil || d.EstimatedRows < 0 || srv.engine == EnginePostgres && d.EstimatedRows != 10 {
				t.Fatalf("estimated rows = %d, %v", d.EstimatedRows, err)
			}
		})
	}
}

// A schema of 5,000 tables lists from the cache (FUG-290): the second listing
// is the cached value itself, so no catalog read, so no server round trip.
func TestLivePostgresFiveThousandTablesListFromCache(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		if srv.engine != EnginePostgres {
			continue
		}
		l := newCatalogLive(t, srv)
		schema := l.schema("big")
		// A DROP SCHEMA ... CASCADE of 5,000 tables runs out of lock slots, so the
		// tables go in batches, as they came.
		drops := []string{"DROP SCHEMA IF EXISTS " + quotePG(schema)}
		l.admin.exec("CREATE SCHEMA " + quotePG(schema))
		for start := 0; start < 5000; start += 250 {
			var create, drop strings.Builder
			for i := start; i < start+250; i++ {
				name := quotePG(schema) + "." + quotePG(fmt.Sprintf("t%04d", i))
				fmt.Fprintf(&create, "CREATE TABLE %s (id int);", name)
				fmt.Fprintf(&drop, "DROP TABLE IF EXISTS %s;", name)
			}
			l.admin.exec(create.String())
			drops = append([]string{drop.String()}, drops...)
		}
		l.cleanup(drops...)
		id := l.save(itUser)
		first, err := l.f.svc.ListObjects(t.Context(), id, "", "", schema)
		if err != nil || len(first.Objects) != 5000 {
			t.Fatalf("first listing = %d objects, %v", len(first.Objects), err)
		}
		if second, err := l.f.svc.ListObjects(t.Context(), id, "", "", schema); err != nil || second != first {
			t.Fatalf("second listing was not served from the cache: %v", err)
		}
	}
}
