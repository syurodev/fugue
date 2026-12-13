package database

import (
	"context"
	"slices"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// fakeCatalog is a catalog a test controls; it counts every read, so a test can
// see what the cache saved. Each read returns fresh data: the service cleans in
// place.
const (
	typeInt     = "int"
	typeText    = "text"
	schemaAlpha = "alpha"
)

type fakeCatalog struct {
	mu      sync.Mutex
	calls   map[string]int
	schemas func() *SchemaList
	objects func(schema string) *ObjectList
	table   func(schema, table string) (*TableDescription, error)
	ddl     func(schema, table string) *DDL
	columns func(schema string) []ColumnRef
	// colWarnings are returned with every column read.
	colWarnings []Warning
	// gate, when set, holds every ReadObjects after it signalled reading.
	gate    chan struct{}
	reading chan struct{}
}

func newFakeCatalog() *fakeCatalog {
	c := &fakeCatalog{calls: map[string]int{}}
	c.schemas = func() *SchemaList {
		return &SchemaList{Schemas: []SchemaInfo{{Name: Ident{Name: "a"}, Accessible: true}, {Name: Ident{Name: "b"}, Accessible: true}}}
	}
	c.objects = func(schema string) *ObjectList {
		return &ObjectList{Schema: Ident{Name: schema}, Objects: []Object{{Name: Ident{Name: "t1"}, Kind: KindTable}}}
	}
	c.table = func(schema, table string) (*TableDescription, error) {
		return &TableDescription{
			Schema: Ident{Name: schema}, Name: Ident{Name: table}, Kind: KindTable, EstimatedRows: -1,
			Columns: []Column{{Name: Ident{Name: "id"}, Ordinal: 1, Type: typeInt}, {Name: Ident{Name: "secret"}, Ordinal: 2, Type: typeText}},
		}, nil
	}
	c.ddl = func(string, string) *DDL { return &DDL{Text: "ddl text"} }
	c.columns = func(string) []ColumnRef {
		return []ColumnRef{{Table: "t1", Kind: KindTable, Column: "id", Type: typeInt}}
	}
	return c
}

func (c *fakeCatalog) count(name string) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.calls[name]
}

func (c *fakeCatalog) note(name string) {
	c.mu.Lock()
	c.calls[name]++
	c.mu.Unlock()
}

type catalogDriver struct {
	cat *fakeCatalog
	fakeDriver
}

func (d *catalogDriver) Open(ctx context.Context, spec *Spec) (Handle, error) {
	h, err := d.fakeDriver.Open(ctx, spec)
	if err != nil {
		return nil, err
	}
	return &catalogHandle{Handle: h, cat: d.cat}, nil
}

type catalogHandle struct {
	Handle
	cat *fakeCatalog
}

func (h *catalogHandle) ReadSchemas(context.Context) (*SchemaList, error) {
	h.cat.note("schemas")
	return h.cat.schemas(), nil
}

func (h *catalogHandle) ReadObjects(ctx context.Context, schema string) (*ObjectList, error) {
	h.cat.note("objects")
	// The gate holds the first read only.
	h.cat.mu.Lock()
	gate := h.cat.gate
	h.cat.gate = nil
	h.cat.mu.Unlock()
	if gate != nil {
		select {
		case h.cat.reading <- struct{}{}:
		case <-ctx.Done():
			return nil, errcode.Wrap(errcode.Canceled, "read objects", ctx.Err())
		}
		select {
		case <-gate:
		case <-ctx.Done():
			return nil, errcode.Wrap(errcode.Canceled, "read objects", ctx.Err())
		}
	}
	return h.cat.objects(schema), nil
}

func (h *catalogHandle) ReadTable(_ context.Context, schema, table string) (*TableDescription, error) {
	h.cat.note("table")
	return h.cat.table(schema, table)
}

func (h *catalogHandle) ReadDDL(_ context.Context, schema, table string) (*DDL, error) {
	h.cat.note("ddl")
	return h.cat.ddl(schema, table), nil
}

func (h *catalogHandle) ReadColumns(_ context.Context, schema string) ([]ColumnRef, []Warning, error) {
	h.cat.note("columns")
	return h.cat.columns(schema), slices.Clone(h.cat.colWarnings), nil
}

// catalogFixture is a fixture whose drivers read the fake catalog.
func newCatalogFixture(t *testing.T) (*fixture, *fakeCatalog) {
	t.Helper()
	f := newFixture(t)
	cat := newFakeCatalog()
	d := &catalogDriver{cat: cat, fakeDriver: fakeDriver{version: f.driver.version}}
	f.opts.Drivers = map[Engine]Driver{EnginePostgres: d, EngineMySQL: d}
	f.svc = f.build()
	return f, cat
}

func (f *fixture) saveCatalogConn(mut func(*Connection)) string {
	f.t.Helper()
	c := pgConn("cat")
	if mut != nil {
		mut(&c)
	}
	return f.saveWithPassword(&c).ID
}
