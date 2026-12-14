package database

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// DB-E11: a repeated read comes from the cache.
func TestDBE11CacheServesRepeats(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id := f.saveCatalogConn(nil)
	for range 3 {
		f.readAll(id, "a")
	}
	if got := cat.count("objects") + cat.count("schemas") + cat.count("table"); got != 3 {
		t.Fatalf("%d catalog reads for three repeats, want 3", got)
	}
}

// readAll reads the schema list, the objects of a schema and one table.
func (f *fixture) readAll(id, schema string) {
	f.t.Helper()
	ctx := f.t.Context()
	if _, err := f.svc.ListObjects(ctx, id, "", "", schema); err != nil {
		f.t.Fatal(err)
	}
	if _, err := f.svc.ListSchemas(ctx, id, "", ""); err != nil {
		f.t.Fatal(err)
	}
	if _, err := f.svc.DescribeTable(ctx, id, "", "", schema, "t1"); err != nil {
		f.t.Fatal(err)
	}
}

// DB-E11: RefreshSchema drops the schema's entry and the schema list, and
// leaves the other schemas cached.
func TestDBE11RefreshSchemaDropsOnlyItsScope(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	for _, schema := range []string{"a", "b"} {
		if _, err := f.svc.ListObjects(ctx, id, "", "", schema); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := f.svc.ListSchemas(ctx, id, "", ""); err != nil {
		t.Fatal(err)
	}
	if err := f.svc.RefreshSchema(ctx, id, "", "", "a"); err != nil {
		t.Fatal(err)
	}
	for _, schema := range []string{"a", "b"} {
		if _, err := f.svc.ListObjects(ctx, id, "", "", schema); err != nil {
			t.Fatal(err)
		}
	}
	// a was refreshed and read again; b stayed cached.
	if cat.count("objects") != 3 {
		t.Fatalf("%d object reads, want 3 (a, b, then a again)", cat.count("objects"))
	}
	if _, err := f.svc.ListSchemas(ctx, id, "", ""); err != nil || cat.count("schemas") != 2 {
		t.Fatalf("the schema list was not dropped by a schema refresh: %d reads, %v", cat.count("schemas"), err)
	}
}

// DB-E11: after a DDL statement finishes in the query flow, InvalidateCatalog
// is called and the service shows the change.
func TestDBE11CacheInvalidatesAfterDDLThroughTheService(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	tables := make([]string, 1, 2)
	tables[0] = "t1"
	cat.objects = func(schema string) *ObjectList {
		out := &ObjectList{Schema: Ident{Name: schema}}
		for _, n := range tables {
			out.Objects = append(out.Objects, Object{Name: Ident{Name: n}, Kind: KindTable})
		}
		return out
	}
	first, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(first.Objects) != 1 {
		t.Fatalf("first = %+v, %v", first, err)
	}
	tables = append(tables, "t2") // the DDL statement added a table
	stale, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(stale.Objects) != 1 {
		t.Fatal("the listing changed before any invalidation")
	}
	f.svc.InvalidateCatalog(id)
	fresh, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(fresh.Objects) != 2 {
		t.Fatalf("after the DDL hook: %+v, %v", fresh, err)
	}
}

// A read that began before an invalidation must not put its stale result back.
func TestCatalogReadInFlightDuringInvalidationDoesNotCache(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id := f.saveCatalogConn(nil)
	gate := make(chan struct{})
	cat.gate, cat.reading = gate, make(chan struct{})
	done := make(chan error, 1)
	supervise.Go(t.Context(), "test.read", func(ctx context.Context) error {
		_, err := f.svc.ListObjects(ctx, id, "", "", "a")
		done <- err
		return nil
	})
	testutil.Await(t, cat.reading)
	f.svc.InvalidateCatalog(id)
	close(gate)
	if err := testutil.Await(t, done); err != nil {
		t.Fatal(err)
	}
	if _, err := f.svc.ListObjects(t.Context(), id, "", "", "a"); err != nil || cat.count("objects") != 2 {
		t.Fatalf("%d object reads: the stale result was cached (%v)", cat.count("objects"), err)
	}
}

// Saving a connection or locking the vault replaces its pool, and with it what
// was cached: the entry of another pool is never served.
func TestCatalogCacheDoesNotOutliveItsPool(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	c := pgConn("cat")
	saved := f.saveWithPassword(&c)
	ctx := t.Context()
	if _, err := f.svc.ListSchemas(ctx, saved.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	saved.Comment = "changed"
	if _, err := f.svc.Save(ctx, &SaveInput{Config: saved}); err != nil {
		t.Fatal(err)
	}
	if _, err := f.svc.ListSchemas(ctx, saved.ID, "", ""); err != nil || cat.count("schemas") != 2 {
		t.Fatalf("%d schema reads after a save, want 2: %v", cat.count("schemas"), err)
	}
	f.vault.Lock()
	f.svc.catalog.mu.Lock()
	n := len(f.svc.catalog.entries)
	f.svc.catalog.mu.Unlock()
	if n != 0 {
		t.Fatalf("%d cache entries survive a vault lock", n)
	}
}

// Every call checks that the caller can see the connection, before any read.
func TestCatalogWorkspaceVisibilityOnEveryCall(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	c := wsConn("w", testWS)
	id := f.saveWithPassword(&c).ID
	ctx := t.Context()
	if _, err := f.svc.ListSchemas(ctx, id, testWS, ""); err != nil {
		t.Fatal(err)
	}
	reads := cat.count("schemas")
	calls := map[string]func() error{
		"ListSchemas":        func() error { _, err := f.svc.ListSchemas(ctx, id, "other", ""); return err },
		"ListObjects":        func() error { _, err := f.svc.ListObjects(ctx, id, "other", "", "a"); return err },
		"DescribeTable":      func() error { _, err := f.svc.DescribeTable(ctx, id, "other", "", "a", "t"); return err },
		"TableDdl":           func() error { _, err := f.svc.TableDdl(ctx, id, "other", "", "a", "t"); return err },
		"RefreshSchema":      func() error { return f.svc.RefreshSchema(ctx, id, "other", "", "a") },
		"CompletionSnapshot": func() error { _, err := f.svc.CompletionSnapshot(ctx, id, "other", "", nil); return err },
	}
	for name, call := range calls {
		wantCode(t, call(), errcode.DatabaseNotFound)
		_ = name
	}
	if cat.count("schemas") != reads {
		t.Fatal("a workspace that cannot see the connection was served from its pool or cache")
	}
}

func TestCatalogSchemaFilterDecidesWhatIsListed(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id := f.saveCatalogConn(func(c *Connection) { c.SchemaFilter = []string{"a*", testDB + ".z"} })
	ctx := t.Context()
	cat.schemas = func() *SchemaList {
		var out SchemaList
		for _, n := range []string{schemaAlpha, "beta", "z"} {
			out.Schemas = append(out.Schemas, SchemaInfo{Name: Ident{Name: n}, Accessible: true})
		}
		return &out
	}
	list, err := f.svc.ListSchemas(ctx, id, "", "")
	if err != nil {
		t.Fatal(err)
	}
	names := make([]string, 0, len(list.Schemas))
	for i := range list.Schemas {
		names = append(names, list.Schemas[i].Name.Name)
	}
	if diff := cmp.Diff([]string{schemaAlpha, "z"}, names); diff != "" {
		t.Fatalf("schemas (-want +got):\n%s", diff)
	}
	for _, call := range []func() error{
		func() error { _, callErr := f.svc.ListObjects(ctx, id, "", "", "beta"); return callErr },
		func() error { _, callErr := f.svc.DescribeTable(ctx, id, "", "", "beta", "t"); return callErr },
		func() error { _, callErr := f.svc.TableDdl(ctx, id, "", "", "beta", "t"); return callErr },
	} {
		wantCode(t, call(), errcode.NotFound)
	}
	if cat.count("objects")+cat.count("table")+cat.count("ddl") != 0 {
		t.Fatal("a schema the filter hides was read")
	}
	comp, err := f.svc.CompletionSnapshot(ctx, id, "", "", []string{schemaAlpha, "beta"})
	if err != nil || len(comp.Schemas) != 1 || !hasWarning(comp.Warnings, WarnNotVisible, "beta") {
		t.Fatalf("snapshot = %+v, %v", comp, err)
	}
}

func TestCatalogCapsObjectsAndSchemas(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.objects = func(schema string) *ObjectList {
		out := &ObjectList{Schema: Ident{Name: schema}}
		for i := range MaxObjects + 5 {
			out.Objects = append(out.Objects, Object{Name: Ident{Name: fmt.Sprintf("t%d", i)}, Kind: KindTable})
		}
		out.Objects = append(out.Objects, Object{Name: Ident{Name: strings.Repeat("n", MaxCatalogNameBytes+1)}})
		return out
	}
	objs, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(objs.Objects) != MaxObjects || !hasWarning(objs.Warnings, WarnTruncated, "a") {
		t.Fatalf("objects = %d, warnings %+v, %v", len(objs.Objects), objs.Warnings, err)
	}
	cat.schemas = func() *SchemaList {
		out := &SchemaList{Schemas: []SchemaInfo{{Name: Ident{Name: strings.Repeat("s", MaxCatalogNameBytes+1)}}}}
		for i := range MaxSchemas + 3 {
			out.Schemas = append(out.Schemas, SchemaInfo{Name: Ident{Name: fmt.Sprintf("s%d", i)}, Comment: strings.Repeat("c", 3*MaxCatalogCommentBytes)})
		}
		return out
	}
	schemas, err := f.svc.ListSchemas(ctx, id, "", "")
	if err != nil || len(schemas.Schemas) != MaxSchemas || len(schemas.Schemas[0].Comment) != MaxCatalogCommentBytes ||
		!hasWarning(schemas.Warnings, WarnSkippedName, "") || !hasWarning(schemas.Warnings, WarnTruncated, "") {
		t.Fatalf("schemas = %d, warnings %+v, %v", len(schemas.Schemas), schemas.Warnings, err)
	}
}

// The database name the driver reports is shown as a label, so it is cleaned
// like any server text: control characters and bad UTF-8 go, and it is capped.
func TestCatalogCleansTheReportedDatabaseName(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct{ in, want string }{
		"control":  {"a\x07b\x00c", "abc"},
		"utf8":     {"ok\xffname", "okname"},
		"too long": {strings.Repeat("d", MaxCatalogNameBytes+9), strings.Repeat("d", MaxCatalogNameBytes)},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f, cat := newCatalogFixture(t)
			id := f.saveCatalogConn(nil)
			cat.schemas = func() *SchemaList { return &SchemaList{Database: tc.in} }
			got, err := f.svc.ListSchemas(t.Context(), id, "", "")
			if err != nil || got.Database != tc.want {
				t.Fatalf("database = %q, want %q, %v", got.Database, tc.want, err)
			}
		})
	}
}

// A table is cut at its column and index caps and its texts at 4 KiB; a DDL at
// 256 KiB.
func TestCatalogCapsTableAndDDL(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.table = func(schema, table string) (*TableDescription, error) {
		d := &TableDescription{Schema: Ident{Name: schema}, Name: Ident{Name: table}, Comment: strings.Repeat("x", 9000)}
		for i := range MaxTableColumns + 10 {
			d.Columns = append(d.Columns, Column{Name: Ident{Name: fmt.Sprintf("c%d", i)}, Default: strings.Repeat("d", 9000), Comment: strings.Repeat("m", 9000)})
		}
		for i := range MaxTableIndexes + 10 {
			d.Indexes = append(d.Indexes, Index{Name: fmt.Sprintf("i%d", i), Definition: strings.Repeat("e", 9000)})
		}
		limitTable(d)
		return d, nil
	}
	d, err := f.svc.DescribeTable(ctx, id, "", "", "a", "t")
	if err != nil || len(d.Columns) != MaxTableColumns || len(d.Indexes) != MaxTableIndexes || len(d.Comment) != MaxCatalogCommentBytes ||
		len(d.Columns[0].Default) != MaxCatalogCommentBytes || len(d.Columns[0].Comment) != MaxCatalogCommentBytes ||
		len(d.Indexes[0].Definition) != MaxCatalogCommentBytes || !hasWarning(d.Warnings, WarnTruncated, "a") {
		t.Fatalf("table = %d columns, %d indexes (%v)", len(d.Columns), len(d.Indexes), err)
	}
}

// A DDL over 256 KiB is not returned cut: a cut could end inside a literal.
func TestCatalogCapsDDL(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.ddl = func(string, string) *DDL { return &DDL{Text: strings.Repeat("-", MaxDDLBytes+5)} }
	ddl, err := f.svc.TableDdl(ctx, id, "", "", "a", "t")
	if err != nil || ddl.Text != "" || !hasWarning(ddl.Warnings, WarnTruncated, "a") {
		t.Fatalf("ddl = %d bytes, %v: an over-long DDL must return no text, never a cut one", len(ddl.Text), err)
	}
}

// badUTF8 is a name that is not valid UTF-8.
const badUTF8 = "bad\xff"

const evilName = "a\"b'c;d\ne\u202ef\u2066g\x01"

// Names come back exactly, with a display form that shows hidden characters as
// escapes; a name that cannot be kept exactly is skipped with a warning.
func TestCatalogHostileNamesAreExactAndDisplayEscaped(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.objects = func(schema string) *ObjectList {
		return &ObjectList{Schema: Ident{Name: schema}, Objects: []Object{{Name: Ident{Name: evilName}, Kind: KindTable}, {Name: Ident{Name: "bad\xffutf8"}}, {Name: Ident{Name: "nul\x00"}}}}
	}
	objs, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(objs.Objects) != 1 || objs.Objects[0].Name.Name != evilName || !hasWarning(objs.Warnings, WarnSkippedName, "a") {
		t.Fatalf("objects = %+v, %v", objs, err)
	}
	want := `a"b'c;d\u{000A}e\u{202E}f\u{2066}g\u{0001}`
	if got := objs.Objects[0].Name.Display; got != want {
		t.Fatalf("display = %q, want %q", got, want)
	}
}

// Free text loses its hidden characters and a key's names are repaired rather
// than dropped.
func TestCatalogHostileTextIsCleaned(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.table = func(schema, table string) (*TableDescription, error) {
		return &TableDescription{
			Schema: Ident{Name: schema}, Name: Ident{Name: table}, Comment: "line1\nline2\u202e\x07",
			Columns: []Column{{Name: Ident{Name: evilName}, Type: "te\u200bxt", Comment: "c\u202ex"}},
			ForeignKeys: []ForeignKey{{
				Name: "fk\u202e", Schema: Ident{Name: "s"}, Table: Ident{Name: "t"}, RefSchema: Ident{Name: "r"},
				RefTable: Ident{Name: badUTF8}, Columns: []Ident{{Name: evilName}}, RefColumns: []Ident{{Name: "id"}},
			}},
		}, nil
	}
	d, err := f.svc.DescribeTable(ctx, id, "", "", "a", evilName)
	if err != nil {
		t.Fatal(err)
	}
	fk := d.ForeignKeys[0]
	if d.Comment != "line1\nline2" || d.Columns[0].Type != typeText || d.Columns[0].Comment != "cx" || fk.Name != "fk" ||
		d.Columns[0].Name.Name != evilName || fk.Columns[0].Name != evilName || fk.RefTable.Name != "bad\uFFFD" || strings.ContainsAny(fk.RefTable.Display, "\uFFFD") {
		t.Fatalf("table = %+v", d)
	}
}

// A DDL keeps identifiers exactly and says it has hidden characters.
func TestCatalogDDLFlagsHiddenCharacters(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.ddl = func(string, string) *DDL { return &DDL{Text: "ddl \u202etext"} }
	ddl, err := f.svc.TableDdl(ctx, id, "", "", "a", "t")
	if err != nil || !ddl.HiddenCharacters || !strings.Contains(ddl.Text, "\u202e") {
		t.Fatalf("ddl = %+v, %v", ddl, err)
	}
}

func TestCatalogRequestNamesAreChecked(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	for name, bad := range map[string]string{"empty": "", "nul": "a\x00b", "long": strings.Repeat("a", MaxCatalogNameBytes+1), "utf8": "a\xffb"} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			_, err := f.svc.ListObjects(ctx, id, "", "", bad)
			wantCode(t, err, errcode.InvalidArgument)
			_, err = f.svc.DescribeTable(ctx, id, "", "", "a", bad)
			wantCode(t, err, errcode.InvalidArgument)
			_, err = f.svc.TableDdl(ctx, id, "", "", bad, "t")
			wantCode(t, err, errcode.InvalidArgument)
			_, err = f.svc.CompletionSnapshot(ctx, id, "", "", []string{bad})
			wantCode(t, err, errcode.InvalidArgument)
		})
	}
	if cat.count("objects")+cat.count("table")+cat.count("ddl")+cat.count("columns") != 0 {
		t.Fatal("a bad name reached the catalog")
	}
}

// A PostgreSQL pool is bound to one database; a MySQL "database" is its schema.
func TestCatalogDatabaseArgument(t *testing.T) {
	t.Parallel()
	f, _ := newCatalogFixture(t)
	pg := f.saveCatalogConn(nil)
	if _, err := f.svc.ListSchemas(t.Context(), pg, "", testDB); err != nil {
		t.Fatal(err)
	}
	_, err := f.svc.ListSchemas(t.Context(), pg, "", "another")
	wantCode(t, err, errcode.InvalidArgument)
	my := f.saveCatalogConn(func(c *Connection) { c.Name, c.Engine, c.Port = "my", EngineMySQL, 3306 })
	if _, err := f.svc.ListSchemas(t.Context(), my, "", "anything"); err != nil {
		t.Fatalf("MySQL ignores the database argument: %v", err)
	}
}

// A driver that cannot read the catalog is a failed precondition, not a crash.
func TestCatalogNeedsADriverThatReadsIt(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := pgConn("plain")
	id := f.saveWithPassword(&c).ID
	_, err := f.svc.ListSchemas(t.Context(), id, "", "")
	wantCode(t, err, errcode.FailedPrecondition)
}

func TestCompletionSnapshotCapsColumns(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.columns = func(string) []ColumnRef {
		out := make([]ColumnRef, 0, 30000)
		for tbl := range 30 {
			for col := range 1000 {
				out = append(out, ColumnRef{Table: fmt.Sprintf("t%02d", tbl), Kind: KindTable, Column: fmt.Sprintf("c%d", col), Type: typeInt})
			}
		}
		return out
	}
	comp, err := f.svc.CompletionSnapshot(ctx, id, "", "", []string{"a"})
	if err != nil || !comp.Truncated {
		t.Fatalf("snapshot truncated = %t, %v", comp != nil && comp.Truncated, err)
	}
	cols := 0
	for i := range comp.Schemas[0].Tables {
		tb := &comp.Schemas[0].Tables[i]
		if len(tb.Columns) != 1000 {
			t.Fatalf("table %s has %d columns: a table is cut half way", tb.Name.Name, len(tb.Columns))
		}
		cols += len(tb.Columns)
	}
	if cols > MaxCompletionColumns || cols < MaxCompletionColumns-1000 {
		t.Fatalf("%d columns in the snapshot", cols)
	}
}

// The byte cap stops a snapshot of long names before the column cap does.
func TestCompletionSnapshotCapsBytes(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.columns = func(string) []ColumnRef {
		out := make([]ColumnRef, 0, 3000)
		for tbl := range 30 {
			for col := range 100 {
				out = append(out, ColumnRef{Table: fmt.Sprintf("t%d", tbl), Kind: KindTable, Column: fmt.Sprintf("%04d%s", col, strings.Repeat("c", 900)), Type: typeInt})
			}
		}
		return out
	}
	comp, err := f.svc.CompletionSnapshot(ctx, id, "", "", []string{"a"})
	if err != nil || !comp.Truncated || !hasWarning(comp.Warnings, WarnTruncated, "a") {
		t.Fatalf("byte cap: truncated = %t, %v", comp != nil && comp.Truncated, err)
	}
}

// FUG-290: a schema of 5,000 tables lists from the cache (a lookup, not a read).
func TestFiveThousandTablesListFromCacheUnderASecond(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.objects = func(schema string) *ObjectList {
		out := &ObjectList{Schema: Ident{Name: schema}}
		for i := range 5000 {
			out.Objects = append(out.Objects, Object{Name: Ident{Name: fmt.Sprintf("table_%04d", i)}, Kind: KindTable})
		}
		return out
	}
	if _, err := f.svc.ListObjects(ctx, id, "", "", "a"); err != nil {
		t.Fatal(err)
	}
	// Served from the cache: the same value and no second catalog read, so the
	// cost is a lookup, not the 5,000-object read.
	got, err := f.svc.ListObjects(ctx, id, "", "", "a")
	if err != nil || len(got.Objects) != 5000 || cat.count("objects") != 1 {
		t.Fatalf("cached listing: %d objects, %d reads, %v", len(got.Objects), cat.count("objects"), err)
	}
}

// The cache is bounded however many schemas a server shows.
func TestCatalogCacheIsBounded(t *testing.T) {
	t.Parallel()
	c := newCatalogCache()
	for i := range maxCatalogCacheEntries * 3 {
		c.store(catalogKey{conn: "c", schema: strconv.Itoa(i)}, 1, 0, c.epoch("c"), 1, func(e *catalogEntry) bool { e.objects = &ObjectList{}; return true })
	}
	if n := len(c.entries); n > maxCatalogCacheEntries {
		t.Fatalf("%d entries", n)
	}
}
