package app

import (
	"context"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
)

func (t *Transcripts) isClosing() bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.closing
}

func dataDirLockHeld(t *testing.T, dir string, clk *clock.Fake) bool {
	t.Helper()
	store, err := storage.OpenStore(t.Context(), testStoreConfig(dir), clk, ids.NewUUIDv7(clk, ids.NewDeterministic("probe")))
	if err != nil {
		return true
	}
	if closeErr := store.Close(); closeErr != nil {
		t.Fatalf("close the probe store: %v", closeErr)
	}
	return false
}

func startOrderHost(t *testing.T) (*HostProcess, string, *clock.Fake) {
	t.Helper()
	clk := clock.NewFake(time.Unix(0, 0))
	dir := t.TempDir()
	hp, err := StartHost(t.Context(), testHostDeps(t, dir, clk, newScriptedTransport()))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := hp.Close(); closeErr != nil {
			t.Errorf("close host: %v", closeErr)
		}
	})
	return hp, dir, clk
}

// TestHostCloseKeepsTheStoresOpenUntilEveryWriterStopped pins the shutdown
// order of HostProcess.Close (FUG-221): the lifetime context is cancelled and
// every writer joined before the transcript read model, the vendor store, the
// host store and the data-directory lock close. A writer that outlives the
// store close writes fugue.db's journal into a directory its owner already
// treats as released; on macOS, where fsync is slow, that shows as a temp
// directory that cannot be removed.
func TestHostCloseKeepsTheStoresOpenUntilEveryWriterStopped(t *testing.T) {
	t.Parallel()
	hp, dir, clk := startOrderHost(t)
	cancelled := make(chan struct{})
	release := make(chan struct{})
	releaseOnce := sync.OnceFunc(func() { close(release) })
	// Cleanups run last in, first out: this one lets the writer end before the
	// host's own close waits for it, so a failed assertion cannot hang.
	t.Cleanup(releaseOnce)
	// A task the vendor sessions own and the host's task list does not.
	hp.rt.vendors.sessions.spawn("test.vendor-writer", func(ctx context.Context) error {
		<-ctx.Done()
		close(cancelled)
		<-release
		return nil
	})
	closed := make(chan error, 1)
	supervise.Go(t.Context(), "test.close", func(context.Context) error {
		closed <- hp.Close()
		return nil
	})

	testutil.Await(t, cancelled)
	if hp.rt.transcripts.isClosing() {
		t.Error("the transcript read model closed before the writers stopped")
	}
	if !dataDirLockHeld(t, dir, clk) {
		t.Error("the data-directory lock was released before the writers stopped")
	}
	select {
	case err := <-closed:
		t.Fatalf("Close returned (%v) while a vendor session task was still running", err)
	default:
	}
	releaseOnce()
	if err := testutil.Await(t, closed); err != nil {
		t.Fatalf("Close: %v", err)
	}
	if dataDirLockHeld(t, dir, clk) {
		t.Error("the data-directory lock is still held after Close")
	}
}

// TestHostDrainJoinsWritersBeforeClosingTheStore pins the same order on the
// drain path, which `fugue serve` takes before it calls Close: the drain closes
// the store itself, so it must join the writers first.
func TestHostDrainJoinsWritersBeforeClosingTheStore(t *testing.T) {
	t.Parallel()
	hp, _, _ := startOrderHost(t)
	started := make(chan struct{})
	storeClosedAtStop := make(chan bool, 1)
	release := make(chan struct{})
	releaseOnce := sync.OnceFunc(func() { close(release) })
	t.Cleanup(releaseOnce)
	hp.rt.goTask("test.writer", func(ctx context.Context) error {
		close(started)
		// The drain cancels the lifetime context once the transport is done.
		// A drain that finishes without joining this task closes the store
		// and signals DrainDone instead.
		select {
		case <-ctx.Done():
		case <-hp.DrainDone():
		}
		storeClosedAtStop <- hp.StoreClosed()
		<-release
		return nil
	})
	testutil.Await(t, started)
	hp.Stop("test")

	if closedEarly := testutil.Await(t, storeClosedAtStop); closedEarly {
		t.Error("the drain closed the store while a writer was still running")
	}
	select {
	case <-hp.DrainDone():
		t.Fatal("the drain finished while a writer was still running")
	default:
	}
	releaseOnce()
	testutil.Await(t, hp.DrainDone())
	if !hp.StoreClosed() {
		t.Error("the drain did not close the store after the writer stopped")
	}
}

// TestHostOwnsTheTeamLoops pins that the team wake pump, the merge queue and the
// dispatcher's disk watch run through the host's task list, which Close joins.
// Started on their own they outlived Close and could still be in a git merge or
// a store write when the data directory was released.
func TestHostOwnsTheTeamLoops(t *testing.T) {
	t.Parallel()
	hp, _, _ := startOrderHost(t)
	hp.tasksMu.Lock()
	defer hp.tasksMu.Unlock()
	listed := make(map[string]bool, len(hp.tasks))
	for _, task := range hp.tasks {
		listed[task.Name()] = true
	}
	for _, name := range []string{"team-wake", "team-merge-queue", "team-dispatch-disk-watch"} {
		if !listed[name] {
			t.Errorf("the host's task list lacks %q", name)
		}
	}
}
