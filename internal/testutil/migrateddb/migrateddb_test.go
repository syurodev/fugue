package migrateddb

import (
	"io/fs"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/storage"
)

const schemaQuery = "SELECT group_concat(type || ':' || name || ':' || ifnull(sql, ''), char(10)) FROM (SELECT * FROM sqlite_master ORDER BY type, name)"

func TestOpenHoldsTheSchemaOfARealMigrationOnTheProductionPragmas(t *testing.T) {
	t.Parallel()
	db, err := storage.Open(t.Context(), Write(t, filepath.Join(t.TempDir(), "test.db")))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	})
	if err = storage.VerifyPragmas(t.Context(), db); err != nil {
		t.Fatalf("pragmas: %v", err)
	}
	fresh, err := storage.Open(t.Context(), filepath.Join(t.TempDir(), "fresh.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := fresh.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	})
	if err = storage.Migrate(t.Context(), fresh, clock.NewFake(time.Unix(0, 0))); err != nil {
		t.Fatal(err)
	}
	var got, want string
	if err = db.QueryRowContext(t.Context(), schemaQuery).Scan(&got); err != nil {
		t.Fatal(err)
	}
	if err = fresh.QueryRowContext(t.Context(), schemaQuery).Scan(&want); err != nil {
		t.Fatal(err)
	}
	if got != want {
		t.Fatal("the template schema differs from a fresh migration")
	}
}

func TestEachCallerGetsItsOwnFile(t *testing.T) {
	t.Parallel()
	first := Write(t, filepath.Join(t.TempDir(), "a.db"))
	second := Write(t, filepath.Join(t.TempDir(), "b.db"))
	if first == second {
		t.Fatal("two callers got the same path")
	}
	if err := os.WriteFile(first, []byte("changed"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got, err := fs.ReadFile(os.DirFS(filepath.Dir(second)), filepath.Base(second)); err != nil || string(got) == "changed" {
		t.Fatalf("the second file followed the first: %q, %v", got, err)
	}
}

type recorder struct {
	testing.TB
	failed bool
}

func (r *recorder) Helper()      {}
func (r *recorder) Fatal(...any) { r.failed = true }

func TestWriteFailsTheTestWhenTheDirectoryIsMissing(t *testing.T) {
	t.Parallel()
	rec := &recorder{TB: t}
	Write(rec, filepath.Join(t.TempDir(), "missing", "x.db"))
	if !rec.failed {
		t.Fatal("writing into a missing directory did not fail")
	}
}

func TestSeedDataDirKeepsAnExistingDatabase(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	path := storage.DBPath(dir)
	if err := os.WriteFile(path, []byte("existing"), 0o600); err != nil {
		t.Fatal(err)
	}
	SeedDataDir(t, dir)
	if got, err := fs.ReadFile(os.DirFS(dir), storage.DBFileName); err != nil || string(got) != "existing" {
		t.Fatalf("the existing database was replaced: %q, %v", got, err)
	}
	fresh := t.TempDir()
	SeedDataDir(t, fresh)
	if _, err := os.Stat(storage.DBPath(fresh)); err != nil {
		t.Fatalf("an empty directory got no database: %v", err)
	}
}

func TestMigrateIntoReportsADirectoryItCannotUse(t *testing.T) {
	t.Parallel()
	file := filepath.Join(t.TempDir(), "a-file")
	if err := os.WriteFile(file, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := migrateInto(t.Context(), file); err == nil {
		t.Fatal("a directory that is a file did not fail")
	}
}
