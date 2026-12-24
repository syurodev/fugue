package snapshot

import (
	"context"
	"os"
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

// TestAKilledSetupsConfigLockDoesNotFailTheNextOpen: a setup killed inside
// "git config" leaves config.lock, which every later "git config" refuses.
func TestAKilledSetupsConfigLockDoesNotFailTheNextOpen(t *testing.T) {
	t.Parallel()
	git := Locate(context.Background())
	if !git.OK() {
		t.Fatalf("snapshot: git unavailable: %s", git.Reason)
	}
	clk := clock.NewFake(time.Date(2026, 11, 2, 10, 0, 0, 0, time.UTC))
	data, work := filepath.Join(t.TempDir(), "snapshots"), t.TempDir()
	open := func() (*Repo, error) {
		return NewWithDeps(data, git, Limits{}, clk, ids.NewUUIDv7(clk, ids.NewDeterministic("config-lock"))).Open(context.Background(), work)
	}
	first, err := open()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(first.gitDir, "config.lock"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := open(); err != nil {
		t.Fatalf("open with a leftover config.lock = %v, want it to initialise", err)
	}
}
