package database

import (
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/config"
)

// DB-E11: golden output per engine for the fixture schema with every object
// kind, foreign keys in both directions (across schemas on PostgreSQL) and a
// table without a primary key. FUGUE_UPDATE_GOLDEN=1 rewrites the files.
func TestDBE11CatalogGolden(t *testing.T) {
	t.Parallel()
	for _, srv := range liveServers(t) {
		t.Run(string(srv.engine), func(t *testing.T) {
			t.Parallel()
			l := newCatalogLive(t, srv)
			l.buildFixture()
			got := l.golden(l.renderFixture(l.save(itUser)))
			path := filepath.Join("testdata", "catalog_"+l.flavor+".golden")
			if v, _ := (config.ProcessEnv{}).Lookup("FUGUE_UPDATE_GOLDEN"); v == "1" {
				writeGolden(t, path, got)
			}
			want, err := fs.ReadFile(os.DirFS("."), path)
			if err != nil {
				t.Fatalf("no golden file (FUGUE_UPDATE_GOLDEN=1 writes it): %v", err)
			}
			if diff := cmp.Diff(string(want), got); diff != "" {
				t.Fatalf("catalog (-want +got):\n%s", diff)
			}
		})
	}
}

func writeGolden(t *testing.T, path, text string) {
	t.Helper()
	if err := os.MkdirAll("testdata", 0o750); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o600); err != nil {
		t.Fatal(err)
	}
}

// renderFixture reads the whole fixture through the service and writes it as
// text.
func (l *catalogLive) renderFixture(id string) string {
	l.t.Helper()
	var b strings.Builder
	l.renderSchemas(&b, id)
	for _, schema := range l.fixtureSchemas() {
		l.renderObjects(&b, id, schema)
	}
	for _, st := range l.fixtureTables() {
		l.renderOneTable(&b, id, l.schema(st[0]), l.table(st[1]))
	}
	return b.String()
}

func (l *catalogLive) renderSchemas(b *strings.Builder, id string) {
	schemas, err := l.f.svc.ListSchemas(l.t.Context(), id, "", "")
	if err != nil {
		l.t.Fatal(err)
	}
	for i := range schemas.Schemas {
		s := &schemas.Schemas[i]
		if l.ownsSchema(s.Name.Name) {
			fmt.Fprintf(b, "schema %s accessible=%t\n", s.Name.Name, s.Accessible)
		}
	}
}

// ownsSchema says whether a schema belongs to the fixture: the shared CI
// database on MySQL, the run's own schemas on PostgreSQL.
func (l *catalogLive) ownsSchema(name string) bool {
	if l.srv.engine == EngineMySQL {
		return name == itDatabase
	}
	return strings.HasPrefix(name, l.prefix)
}

func (l *catalogLive) renderObjects(b *strings.Builder, id, schema string) {
	objs, err := l.f.svc.ListObjects(l.t.Context(), id, "", "", schema)
	if err != nil {
		l.t.Fatal(err)
	}
	for i := range objs.Objects {
		o := &objs.Objects[i]
		// The MySQL database is shared with other tests: only the run's own.
		if l.srv.engine == EnginePostgres || strings.HasPrefix(o.Name.Name, l.prefix) {
			fmt.Fprintf(b, "object %s.%s %s\n", schema, o.Name.Name, o.Kind)
		}
	}
}

func (l *catalogLive) renderOneTable(b *strings.Builder, id, schema, table string) {
	ctx := l.t.Context()
	d, err := l.f.svc.DescribeTable(ctx, id, "", "", schema, table)
	if err != nil {
		l.t.Fatalf("DescribeTable(%s.%s): %v", schema, table, err)
	}
	b.WriteString(renderTable(d))
	ddl, err := l.f.svc.TableDdl(ctx, id, "", "", schema, table)
	if err != nil {
		l.t.Fatalf("TableDdl(%s.%s): %v", schema, table, err)
	}
	fmt.Fprintf(b, "ddl %s.%s hidden=%t\n%s\n", schema, table, ddl.HiddenCharacters, ddl.Text)
}

// fixtureSchemas are the real schemas the fixture lives in.
func (l *catalogLive) fixtureSchemas() []string {
	if l.srv.engine == EngineMySQL {
		return []string{itDatabase}
	}
	return []string{l.schema("a"), l.schema("b"), l.schema("locked")}
}
