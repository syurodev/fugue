package app

import (
	"context"
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

func TestTaskSetWaitReturnsOnceEveryTaskIsDone(t *testing.T) {
	t.Parallel()
	var set taskSet
	if err := set.wait(t.Context()); err != nil {
		t.Fatalf("wait on an empty set = %v", err)
	}
	release := make(chan struct{})
	set.start()
	task := supervise.Go(t.Context(), "test.counted", func(context.Context) error {
		defer set.done()
		<-release
		return nil
	})
	waited := make(chan error, 1)
	supervise.Go(t.Context(), "test.wait", func(ctx context.Context) error {
		waited <- set.wait(ctx)
		return nil
	})
	// A task that starts while the waiter is blocked is waited for too.
	set.start()
	second := supervise.Go(t.Context(), "test.second", func(context.Context) error {
		defer set.done()
		<-release
		return nil
	})
	select {
	case err := <-waited:
		t.Fatalf("wait returned (%v) with two tasks running", err)
	default:
	}
	close(release)
	if err := testutil.Await(t, waited); err != nil {
		t.Fatalf("wait = %v", err)
	}
	if err := errors.Join(task.Wait(), second.Wait()); err != nil {
		t.Fatalf("tasks: %v", err)
	}
}

func TestTaskSetWaitGivesUpWhenItsContextEnds(t *testing.T) {
	t.Parallel()
	var set taskSet
	set.start()
	t.Cleanup(set.done)
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if err := set.wait(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("wait = %v, want context.Canceled", err)
	}
}

// TestVendorSessionsWaitTasksJoinsEveryTaskItStarted pins that the manager
// counts the tasks no actor owns (paced sends, session stops), so the host can
// wait for them before it closes the stores.
func TestVendorSessionsWaitTasksJoinsEveryTaskItStarted(t *testing.T) {
	t.Parallel()
	f := newEmptySessionsFixture(t)
	m := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: &edgeAdapter{},
		Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("wait-tasks-"),
	})
	release := make(chan struct{})
	started := make(chan struct{})
	m.spawn("test.vendor-task", func(context.Context) error {
		close(started)
		<-release
		return nil
	})
	testutil.Await(t, started)
	waited := make(chan error, 1)
	supervise.Go(t.Context(), "test.wait", func(ctx context.Context) error {
		waited <- m.WaitTasks(ctx)
		return nil
	})
	select {
	case err := <-waited:
		t.Fatalf("WaitTasks returned (%v) with a task running", err)
	default:
	}
	close(release)
	if err := testutil.Await(t, waited); err != nil {
		t.Fatalf("WaitTasks = %v", err)
	}
	mustCloseActorSessions(t, m)
}
