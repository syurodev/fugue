package snapshot

import (
	"context"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
)

// TestACancelledFirstOpenDoesNotFailTheNextOne: a turn that gave up while the
// shadow repository was being made must not leave that folder without
// snapshots until the host restarts.
func TestACancelledFirstOpenDoesNotFailTheNextOne(t *testing.T) {
	t.Parallel()
	git := Locate(context.Background())
	if !git.OK() {
		t.Fatalf("snapshot: git unavailable: %s", git.Reason)
	}
	clk := clock.NewFake(time.Date(2026, 11, 2, 10, 0, 0, 0, time.UTC))
	engine := NewWithDeps(filepath.Join(t.TempDir(), "snapshots"), git, Limits{}, clk, ids.NewUUIDv7(clk, ids.NewDeterministic("open-retry")))
	work := t.TempDir()
	cancelled, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := engine.Open(cancelled, work); err == nil {
		t.Fatal("open under a cancelled context succeeded")
	}
	if _, err := engine.Open(context.Background(), work); err != nil {
		t.Fatalf("open after a cancelled one = %v, want it to initialise", err)
	}
}
