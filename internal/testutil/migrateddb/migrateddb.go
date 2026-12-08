package migrateddb

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/storage"
)

// tb is the part of testing.TB the helpers use; a narrow interface lets the
// failure paths be tested with a recording stand-in. After a failure the helper
// returns, so a stand-in that does not stop the goroutine is safe.
type tb interface {
	Helper()
	Fatal(args ...any)
	Context() context.Context
}

var (
	once     sync.Once
	template []byte
	buildErr error
)

// build migrates a scratch database once and keeps its bytes in memory, so no
// file outlives the test binary.
func build(ctx context.Context) ([]byte, error) {
	once.Do(func() { template, buildErr = migrateScratch(ctx) })
	return template, buildErr
}

func migrateScratch(ctx context.Context) (raw []byte, err error) {
	dir, err := os.MkdirTemp("", "fugue-migrateddb-")
	if err != nil {
		return nil, fmt.Errorf("create the template directory: %w", err)
	}
	defer func() { err = errors.Join(err, os.RemoveAll(dir)) }()
	// The template does not depend on the caller's context: the first caller
	// builds it for all, and a cancelled first test must not poison the rest.
	return migrateInto(context.WithoutCancel(ctx), dir)
}

// migrateInto migrates a database file in dir and returns its bytes.
func migrateInto(ctx context.Context, dir string) ([]byte, error) {
	db, err := storage.Open(ctx, filepath.Join(dir, "template.db"))
	if err != nil {
		return nil, fmt.Errorf("open the template database: %w", err)
	}
	migErr := storage.Migrate(ctx, db, clock.NewFake(time.Unix(0, 0)))
	if err = errors.Join(migErr, db.Close()); err != nil {
		return nil, fmt.Errorf("migrate the template database: %w", err)
	}
	raw, err := fs.ReadFile(os.DirFS(dir), "template.db")
	if err != nil {
		return nil, fmt.Errorf("read the template database: %w", err)
	}
	return raw, nil
}

// Write puts a migrated, unopened database file at path (mode 0600) and
// returns path. The directory must exist.
func Write(t tb, path string) string {
	t.Helper()
	raw, err := build(t.Context())
	if err != nil {
		t.Fatal(err)
		return path
	}
	if err = os.WriteFile(path, raw, 0o600); err != nil {
		t.Fatal(fmt.Errorf("write the migrated database: %w", err))
	}
	return path
}

// SeedDataDir puts a migrated database at the data-directory path of dir
// unless dir already holds one, so a host started there finds nothing to
// migrate.
func SeedDataDir(t tb, dir string) {
	t.Helper()
	path := storage.DBPath(dir)
	if _, err := os.Stat(path); err != nil {
		Write(t, path)
	}
}
