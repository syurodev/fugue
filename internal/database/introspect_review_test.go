package database

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// keptSchema is the one schema these tests let the connection's filter show.
const keptSchema = "keep"

// Concurrent completion snapshots share the cached schema list: appending their
// own warnings must not write into its backing array (-race finds it).
func TestCompletionSnapshotDoesNotShareTheCachedWarnings(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.schemas = func() *SchemaList {
		out := &SchemaList{}
		for _, n := range []string{"a", "b", "c", "d"} {
			// Three denied schemas give the cached warnings a spare slot.
			out.Schemas = append(out.Schemas, SchemaInfo{Name: Ident{Name: n}, Accessible: n == "a"})
		}
		return out
	}
	cat.colWarnings = []Warning{{Code: WarnPermissionDenied, Schema: "a"}}
	if _, err := f.svc.ListSchemas(ctx, id, "", ""); err != nil {
		t.Fatal(err)
	}
	const workers = 8
	done := make(chan error, workers)
	for range workers {
		supervise.Go(ctx, "test.snapshot", func(ctx context.Context) error {
			done <- f.snapshots(ctx, id, 25)
			return nil
		})
	}
	for range workers {
		if err := testutil.Await(t, done); err != nil {
			t.Fatal(err)
		}
	}
	list, err := f.svc.ListSchemas(ctx, id, "", "")
	if err != nil || len(list.Warnings) != 3 {
		t.Fatalf("the cached list's warnings changed: %+v, %v", list.Warnings, err)
	}
	// The spare slot after the cached warnings must still be empty: a snapshot
	// that appended to the shared slice would have written its own warning there.
	if spare := list.Warnings[:cap(list.Warnings)]; len(spare) > 3 && spare[3] != (Warning{}) {
		t.Fatalf("a snapshot wrote %+v into the cached warnings' backing array", spare[3])
	}
}

// snapshots takes n completion snapshots and returns the first failure.
func (f *fixture) snapshots(ctx context.Context, id string, n int) error {
	for range n {
		if _, err := f.svc.CompletionSnapshot(ctx, id, "", "", nil); err != nil {
			return fmt.Errorf("snapshot: %w", err)
		}
	}
	return nil
}

// A type of any length reaches the cache capped, so a huge ENUM cannot fill it.
func TestCompletionSnapshotCapsColumnTypesBeforeCaching(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.columns = func(string) []ColumnRef {
		return []ColumnRef{{Table: "t", Kind: KindTable, Column: "e", Type: "enum(" + strings.Repeat("'v',", 60000) + ")"}}
	}
	comp, err := f.svc.CompletionSnapshot(ctx, id, "", "", []string{"a"})
	if err != nil || len(comp.Schemas[0].Tables[0].Columns[0].Type) > MaxCatalogCommentBytes {
		t.Fatalf("snapshot = %+v, %v", comp, err)
	}
	var held int
	f.svc.catalog.mu.Lock()
	for _, e := range f.svc.catalog.entries {
		if e.columns != nil {
			held = len(e.columns.refs[0].Type)
		}
	}
	f.svc.catalog.mu.Unlock()
	if held == 0 || held > MaxCatalogCommentBytes {
		t.Fatalf("the cache holds a %d byte type", held)
	}
}

func TestCatalogCacheByteBudget(t *testing.T) {
	t.Parallel()
	c := newCatalogCache()
	c.maxBytes, c.maxItem = 1000, 400
	put := func(schema string, size int) {
		c.store(catalogKey{conn: "c", schema: schema}, 1, 0, c.epoch("c"), size, func(e *catalogEntry) bool { e.objects = &ObjectList{}; return true })
	}
	put("a", 300)
	put("b", 300)
	put("c", 300)
	put("d", 300)
	if c.bytes > c.maxBytes || len(c.entries) > 3 {
		t.Fatalf("%d bytes in %d entries: the budget of %d was not kept", c.bytes, len(c.entries), c.maxBytes)
	}
	put("huge", 401)
	if _, ok := c.entries[catalogKey{conn: "c", schema: "huge"}]; ok {
		t.Fatal("a value over the per-item limit was cached")
	}
	c.invalidate("c", "", "", true)
	if c.bytes != 0 || len(c.entries) != 0 {
		t.Fatalf("%d bytes left after dropping everything", c.bytes)
	}
}

// A table description grows its entry, and a reset of the table map gives the
// bytes back.
func TestCatalogCacheCountsDescribedTables(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	cat.table = func(schema, table string) (*TableDescription, error) {
		return &TableDescription{Schema: Ident{Name: schema}, Name: Ident{Name: table}, Comment: strings.Repeat("c", 3000)}, nil
	}
	for i := range maxCachedTables + 5 {
		if _, err := f.svc.DescribeTable(ctx, id, "", "", "a", fmt.Sprintf("t%d", i)); err != nil {
			t.Fatal(err)
		}
	}
	f.svc.catalog.mu.Lock()
	defer f.svc.catalog.mu.Unlock()
	sum := 0
	for _, e := range f.svc.catalog.entries {
		sum += e.size
		if e.size != e.tablesSize {
			t.Fatalf("entry size %d, tables %d", e.size, e.tablesSize)
		}
	}
	if sum != f.svc.catalog.bytes {
		t.Fatalf("the byte count %d drifted from the entries' %d", f.svc.catalog.bytes, sum)
	}
}

// A value read under another connection revision is never served.
func TestCatalogEntryOfAnotherRevisionIsDropped(t *testing.T) {
	t.Parallel()
	c := newCatalogCache()
	k := catalogKey{conn: "c"}
	c.store(k, 1, 10, c.epoch("c"), 5, func(e *catalogEntry) bool { e.schemas = &SchemaList{}; return true })
	hit := false
	c.read(k, 1, 11, func(*catalogEntry) { hit = true })
	if hit || c.bytes != 0 {
		t.Fatalf("an entry of revision 10 served revision 11 (hit %t, %d bytes)", hit, c.bytes)
	}
}

// A read in flight while the connection is saved must not cache what it read
// under the old settings; and a delete drops what was cached.
func TestCatalogSaveAndDeleteDropWhatWasRead(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	c := pgConn("cat")
	saved := f.saveWithPassword(&c)
	ctx := t.Context()
	gate := make(chan struct{})
	cat.gate, cat.reading = gate, make(chan struct{})
	done := make(chan error, 1)
	supervise.Go(ctx, "test.read", func(ctx context.Context) error {
		_, err := f.svc.ListObjects(ctx, saved.ID, "", "", "a")
		done <- err
		return nil
	})
	testutil.Await(t, cat.reading)
	saved.SchemaFilter = []string{"b"}
	if _, err := f.svc.Save(ctx, &SaveInput{Config: saved}); err != nil {
		t.Fatal(err)
	}
	close(gate)
	// The read ends with an error or a value; either way it stores nothing.
	if err := testutil.Await(t, done); err != nil {
		t.Logf("the raced read ended with an error: %v", err)
	}
	f.svc.catalog.mu.Lock()
	n := len(f.svc.catalog.entries)
	f.svc.catalog.mu.Unlock()
	if n != 0 {
		t.Fatalf("%d entries cached by a read that raced a save", n)
	}
	if _, err := f.svc.ListSchemas(ctx, saved.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if err := f.svc.Delete(ctx, saved.ID, ""); err != nil {
		t.Fatal(err)
	}
	f.svc.catalog.mu.Lock()
	n = len(f.svc.catalog.entries)
	f.svc.catalog.mu.Unlock()
	if n != 0 {
		t.Fatalf("%d entries survive the connection's delete", n)
	}
}

// More raw schemas than the cap means the filter ran after a cut read: say so
// even when the filter leaves few.
func TestCatalogSchemasOverTheCapWarnWhateverTheFilterLeaves(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id := f.saveCatalogConn(func(c *Connection) { c.SchemaFilter = []string{keptSchema} })
	cat.schemas = func() *SchemaList {
		out := &SchemaList{}
		for i := range MaxSchemas + 1 {
			out.Schemas = append(out.Schemas, SchemaInfo{Name: Ident{Name: fmt.Sprintf("s%d", i)}, Accessible: true})
		}
		out.Schemas[3].Name.Name = keptSchema
		return out
	}
	list, err := f.svc.ListSchemas(t.Context(), id, "", "")
	if err != nil || len(list.Schemas) != 1 || !hasWarning(list.Warnings, WarnTruncated, "") {
		t.Fatalf("schemas = %d, warnings %+v, %v", len(list.Schemas), list.Warnings, err)
	}
}

// A default, comment or definition cut at its cap is reported.
func TestDescribeTableWarnsWhenATextHitsItsCap(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	for name, mut := range map[string]func(*TableDescription){
		"default": func(d *TableDescription) { d.Columns[0].Default = strings.Repeat("d", MaxCatalogCommentBytes+1) },
		"comment": func(d *TableDescription) { d.Comment = strings.Repeat("c", MaxCatalogCommentBytes+1) },
		"definition": func(d *TableDescription) {
			d.Indexes = []Index{{Definition: strings.Repeat("i", MaxCatalogCommentBytes+1)}}
		},
	} {
		cat.table = func(schema, table string) (*TableDescription, error) {
			d := &TableDescription{Schema: Ident{Name: schema}, Name: Ident{Name: table}, Columns: []Column{{Name: Ident{Name: "x"}}}}
			mut(d)
			return d, nil
		}
		f.svc.InvalidateCatalog(id)
		d, err := f.svc.DescribeTable(ctx, id, "", "", "a", name)
		if err != nil || !hasWarning(d.Warnings, WarnTruncated, "a") {
			t.Fatalf("%s: warnings %+v, %v", name, d.Warnings, err)
		}
	}
	cat.table = func(schema, table string) (*TableDescription, error) {
		return &TableDescription{Schema: Ident{Name: schema}, Name: Ident{Name: table}, Columns: []Column{{Name: Ident{Name: "x"}, Default: strings.Repeat("d", MaxCatalogCommentBytes)}}}, nil
	}
	f.svc.InvalidateCatalog(id)
	if d, err := f.svc.DescribeTable(ctx, id, "", "", "a", "exact"); err != nil || hasWarning(d.Warnings, WarnTruncated, "") {
		t.Fatalf("a default of exactly the cap was reported cut: %+v, %v", d.Warnings, err)
	}
}

func TestDisplayNameDoublesBackslashesAndCutsOnWholeEscapes(t *testing.T) {
	t.Parallel()
	if got, forged := displayName(`a\u{202E}b`), displayName("a\u202eb"); got == forged || got != `a\\u{202E}b` {
		t.Fatalf("a name spelling an escape shows as %q, a real one as %q: they must differ", got, forged)
	}
	// 1024 bytes fit 170 escapes of 6 bytes; the 171st is dropped whole.
	long := displayName(strings.Repeat("\u202e", 500))
	if len(long) > MaxCatalogNameBytes || !strings.HasSuffix(long, "}") || strings.Count(long, `\u{202E}`)*len(`\u{202E}`) != len(long) {
		t.Fatalf("display %q is cut inside an escape", long[len(long)-12:])
	}
	if got := displayName(strings.Repeat("é", 600)); len(got) > MaxCatalogNameBytes || strings.ContainsRune(got, '�') {
		t.Fatalf("a multibyte name was cut inside a character")
	}
}

func TestWarningsCarryTheDisplayFormOfNames(t *testing.T) {
	t.Parallel()
	got := cleanWarnings([]Warning{{Code: WarnPermissionDenied, Schema: "s\u202e\n", Object: "o\xff"}})
	want := []Warning{{Code: WarnPermissionDenied, Schema: `s\u{202E}\u{000A}`, Object: `o\u{FFFD}`}}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("warnings (-want +got):\n%s", diff)
	}
}

func TestSensitiveColumnPatternsMatchSegmentsAndFoldCaseOnMySQL(t *testing.T) {
	t.Parallel()
	if columnSensitive([]string{"a*.t.c"}, false, "a.b", "t", "c") != true {
		t.Fatal("a segment glob must match a schema name that holds a dot")
	}
	if columnSensitive([]string{"s.*.c"}, false, "s", "t.u", "c") != true || columnSensitive([]string{"s.t.c"}, false, "s", "t.u", "c") {
		t.Fatal("segments are matched one by one")
	}
	if columnSensitive([]string{"S.T.C"}, false, "s", "t", "c") || !columnSensitive([]string{"S.T.C"}, true, "s", "t", "c") {
		t.Fatal("case folds on MySQL only")
	}
}

func TestCatalogRequiresDeletedConnectionToVanish(t *testing.T) {
	t.Parallel()
	f, _ := newCatalogFixture(t)
	id := f.saveCatalogConn(nil)
	if err := f.svc.Delete(t.Context(), id, ""); err != nil {
		t.Fatal(err)
	}
	_, err := f.svc.ListSchemas(t.Context(), id, "", "")
	wantCode(t, err, errcode.DatabaseNotFound)
}

// A Save between the read of the connection and the lease on its pool must not
// leave the call's results in the cache: the epoch is taken before the read.
func TestCatalogSaveBetweenGetAndAcquireStoresNothing(t *testing.T) {
	t.Parallel()
	f, _ := newCatalogFixture(t)
	c := pgConn("cat")
	saved := f.saveWithPassword(&c)
	saved.SchemaFilter = []string{"b"}
	f.svc.catalog.afterGet = func() {
		f.svc.catalog.afterGet = nil
		if _, err := f.svc.Save(t.Context(), &SaveInput{Config: saved}); err != nil {
			t.Error(err)
		}
	}
	if _, err := f.svc.ListSchemas(t.Context(), saved.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	f.svc.catalog.mu.Lock()
	n := len(f.svc.catalog.entries)
	f.svc.catalog.mu.Unlock()
	if n != 0 {
		t.Fatalf("%d entries cached by a call that began before a save", n)
	}
}

// Every warning the service adds names a schema or object by its display form.
func TestServiceWarningsCarryDisplayNames(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id, ctx := f.saveCatalogConn(nil), t.Context()
	const evil = "e\u202ev"
	const shown = `e\u{202E}v`
	cat.schemas = func() *SchemaList {
		return &SchemaList{Schemas: []SchemaInfo{{Name: Ident{Name: evil}}, {Name: Ident{Name: "a"}, Accessible: true}}}
	}
	list, err := f.svc.ListSchemas(ctx, id, "", "")
	if err != nil || !hasWarning(list.Warnings, WarnPermissionDenied, shown) {
		t.Fatalf("schema warnings %+v, %v", list.Warnings, err)
	}
	cat.objects = func(string) *ObjectList {
		return &ObjectList{Objects: []Object{{Name: Ident{Name: badUTF8}}}}
	}
	objs, err := f.svc.ListObjects(ctx, id, "", "", evil)
	if err != nil || !hasWarning(objs.Warnings, WarnSkippedName, shown) {
		t.Fatalf("object warnings %+v, %v", objs.Warnings, err)
	}
	cat.table = func(string, string) (*TableDescription, error) {
		return &TableDescription{Schema: Ident{Name: evil}, Name: Ident{Name: "t"}, Columns: []Column{{Name: Ident{Name: badUTF8}}}}, nil
	}
	d, err := f.svc.DescribeTable(ctx, id, "", "", evil, "t")
	if err != nil || !hasWarning(d.Warnings, WarnSkippedName, shown) {
		t.Fatalf("table warnings %+v, %v", d.Warnings, err)
	}
	filtered := f.saveCatalogConn(func(c *Connection) { c.Name, c.SchemaFilter = "filtered", []string{"a"} })
	comp, err := f.svc.CompletionSnapshot(ctx, filtered, "", "", []string{evil})
	if err != nil || !hasWarning(comp.Warnings, WarnNotVisible, shown) {
		t.Fatalf("snapshot warnings %+v, %v", comp.Warnings, err)
	}
}

func TestDDLPartWarnings(t *testing.T) {
	t.Parallel()
	if got := partWarnings(false, MaxTableIndexes, "s", "t"); len(got) != 0 {
		t.Fatalf("warnings %+v for a readable part within the cap", got)
	}
	if got := partWarnings(true, 0, "s", "t"); !hasWarning(got, WarnPermissionDenied, "s") {
		t.Fatalf("a denied view or check read gave %+v", got)
	}
	if got := partWarnings(false, MaxTableIndexes+1, "s", "t"); !hasWarning(got, WarnTruncated, "s") {
		t.Fatalf("more checks than the cap gave %+v", got)
	}
}

// A byte count that outlived its entries ends the eviction loop.
func TestCatalogCacheEvictionHasASafetyExit(t *testing.T) {
	t.Parallel()
	c := newCatalogCache()
	c.maxBytes, c.bytes = 10, 100
	c.store(catalogKey{conn: "c"}, 1, 0, c.epoch("c"), 5, func(e *catalogEntry) bool { e.objects = &ObjectList{}; return true })
	if c.bytes != 0 || len(c.entries) != 0 {
		t.Fatalf("%d bytes in %d entries", c.bytes, len(c.entries))
	}
}

// The connection form lists every schema, filtered or not, so a schema the
// filter hides can be shown again. The tree's cached list keeps the filter.
func TestListSchemasUnfilteredIgnoresTheFilterAndLeavesTheCacheAlone(t *testing.T) {
	t.Parallel()
	f, cat := newCatalogFixture(t)
	id := f.saveCatalogConn(func(c *Connection) { c.SchemaFilter = []string{keptSchema} })
	cat.schemas = func() *SchemaList {
		out := &SchemaList{}
		for _, n := range []string{keptSchema, "hidden"} {
			out.Schemas = append(out.Schemas, SchemaInfo{Name: Ident{Name: n}, Accessible: true})
		}
		return out
	}
	ctx := t.Context()
	all, err := f.svc.ListSchemasUnfiltered(ctx, id, "", "")
	if err != nil || len(all.Schemas) != 2 {
		t.Fatalf("unfiltered = %+v, %v", all, err)
	}
	filtered, err := f.svc.ListSchemas(ctx, id, "", "")
	if err != nil || len(filtered.Schemas) != 1 || filtered.Schemas[0].Name.Name != keptSchema {
		t.Fatalf("filtered = %+v, %v (the unfiltered read leaked into the cache or ignored the filter)", filtered, err)
	}
	// The unfiltered read is not cached: a second call reads the server again.
	before := cat.count("schemas")
	if _, err := f.svc.ListSchemasUnfiltered(ctx, id, "", ""); err != nil {
		t.Fatal(err)
	}
	if cat.count("schemas") != before+1 {
		t.Fatalf("the unfiltered list was served from the cache")
	}
}
