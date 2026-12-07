package app

import (
	"context"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	testOpSession = "session-1"
	testOpClose   = "close"
	testOpSend    = "send"
)

func newTestVendorOps(t *testing.T, clk clock.Clock) *vendorOps {
	t.Helper()
	return newVendorOps(clk, func(name string, fn func(context.Context) error) *supervise.Task {
		task := supervise.Go(t.Context(), name, fn)
		t.Cleanup(func() {
			if err := task.Wait(); err != nil {
				t.Errorf("vendor command task: %v", err)
			}
		})
		return task
	})
}

// A close whose caller stops waiting keeps running; the retry with the same
// command_id attaches to it and the stop runs exactly once (Q-56 A).
func TestRetrySameCommandIDAttachesToInFlightClose(t *testing.T) {
	t.Parallel()
	ops := newTestVendorOps(t, clock.NewFake(time.Unix(0, 0)))
	release := make(chan struct{})
	var runs atomic.Int32
	closeOp := func(opCtx context.Context) (VendorSessionView, error) {
		runs.Add(1)
		select {
		case <-release:
		case <-opCtx.Done():
			t.Error("the close operation inherited the caller's cancellation")
		}
		return VendorSessionView{ID: testOpSession, State: testStateClosed}, nil
	}
	expired, cancel := context.WithCancel(t.Context())
	cancel()
	if _, done, err := ops.run(expired, "close-1", []string{testOpClose, testOpSession}, time.Minute, closeOp); err != nil || done {
		t.Fatalf("first close = done %v, err %v; want pending", done, err)
	}
	close(release)
	view, done, err := ops.run(t.Context(), "close-1", []string{testOpClose, testOpSession}, time.Minute, closeOp)
	if err != nil || !done || view.State != testStateClosed {
		t.Fatalf("retried close = %+v, done %v, err %v", view, done, err)
	}
	if got := runs.Load(); got != 1 {
		t.Fatalf("close ran %d times, want once", got)
	}
	_, _, err = ops.run(t.Context(), "close-1", []string{testOpClose, "session-2"}, time.Minute, closeOp)
	if errcode.CodeOf(err) != errcode.VendorCommandConflict {
		t.Fatalf("reused command_id for another session = %v, want command conflict", err)
	}
}

func TestVendorCommandResultsExpireAfterRetention(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Unix(0, 0))
	ops := newTestVendorOps(t, clk)
	var runs atomic.Int32
	op := func(context.Context) (VendorSessionView, error) {
		runs.Add(1)
		return VendorSessionView{}, nil
	}
	for range 2 {
		if _, _, err := ops.run(t.Context(), "send-1", []string{testOpSend}, time.Minute, op); err != nil {
			t.Fatal(err)
		}
	}
	clk.Advance(defaultDedupTTL + time.Second)
	if _, _, err := ops.run(t.Context(), "send-1", []string{testOpSend}, time.Minute, op); err != nil {
		t.Fatal(err)
	}
	if got := runs.Load(); got != 2 {
		t.Fatalf("operation ran %d times, want 2 (once, then again after retention)", got)
	}
	if _, _, err := ops.run(t.Context(), "", []string{testOpSend}, time.Minute, op); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("empty command_id = %v, want invalid_argument", err)
	}
}

// The host maximum is measured on the injected clock: advancing it ends the
// operation's own context, and wall time passing does not (FUG-209).
func TestOperationContextEndsWhenTheInjectedClockReachesTheLimit(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Unix(0, 0))
	ops := newTestVendorOps(t, clk)
	started := make(chan struct{})
	ended := make(chan error, 1)
	slow := func(opCtx context.Context) (VendorSessionView, error) {
		close(started)
		<-opCtx.Done()
		ended <- opCtx.Err()
		return VendorSessionView{}, nil
	}
	canceled, cancel := context.WithCancel(t.Context())
	cancel()
	if _, done, err := ops.run(canceled, "slow-1", []string{testOpSend, testOpSession}, 5*time.Second, slow); err != nil || done {
		t.Fatalf("run = done %v, err %v; want pending", done, err)
	}
	<-started
	select {
	case err := <-ended:
		t.Fatalf("the operation ended (%v) before the injected clock reached the limit", err)
	default:
	}
	clk.Advance(5 * time.Second)
	if err := <-ended; err == nil {
		t.Fatal("the operation context did not end at the limit")
	}
}

// A caller that waits past the limit on the injected clock gets done=false
// while an operation that ignores its context keeps running.
func TestCallerWaitEndsWhenTheInjectedClockReachesTheLimit(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Unix(0, 0))
	ops := newTestVendorOps(t, clk)
	release := make(chan string)
	stuck := func(opCtx context.Context) (VendorSessionView, error) {
		return VendorSessionView{ID: <-release}, opCtx.Err()
	}
	result := make(chan bool, 1)
	waiter := supervise.Go(t.Context(), "test.caller-wait", func(ctx context.Context) error {
		_, done, err := ops.run(ctx, "stuck-1", []string{testOpSend, testOpSession}, 5*time.Second, stuck)
		result <- done && err == nil
		return nil
	})
	t.Cleanup(func() {
		if err := waiter.Wait(); err != nil {
			t.Errorf("caller wait task: %v", err)
		}
	})
	// The operation's budget timer and the caller's wait timer.
	testutil.Spin(t, "both budget timers armed", func() bool { return clk.Pending() >= 2 })
	select {
	case <-result:
		t.Fatal("the wait ended before the injected clock reached the limit")
	default:
	}
	clk.Advance(5 * time.Second)
	if done := <-result; done {
		t.Fatal("a wait past the limit reported done")
	}
	release <- testOpSession
}
