package app

import (
	"context"
	"runtime/pprof"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

// releasedSnapshots records the start snapshots the actor releases.
type releasedSnapshots struct {
	*heldSnapshots
	released chan string
}

func (s releasedSnapshots) Release(_ context.Context, start TurnSnapshot) error {
	s.released <- start.ID
	return nil
}

// A send refused after its start snapshot leaves no snapshot behind: no turn
// will ever end it.
func TestASendRefusedAfterItsSnapshotReleasesIt(t *testing.T) {
	t.Parallel()
	port := releasedSnapshots{heldSnapshots: newHeldSnapshots(), released: make(chan string, 1)}
	h := newQueueHarnessWith(t, &vendor.Capability{}, port)
	send := startDelivery(t, h.svc.Send, "c-locked", promptA)
	testutil.Await(t, port.entered)
	h.vault.locked.Store(true)
	close(port.release)
	requireCode(t, testutil.Await(t, send), errcode.VendorVaultLocked)
	if len(port.released) != 1 {
		t.Fatal("the start snapshot of the refused send was not released")
	}
}

// A delivery the vendor takes after the deadline claimed it is still a success,
// and the close the watcher began ends before the actor takes anything else.
func TestADeliveryThatReturnsDuringTheDeadlineCloseWaitsForIt(t *testing.T) {
	t.Parallel()
	// The actor inherits the label of the goroutine that starts it.
	pprof.SetGoroutineLabels(pprof.WithLabels(t.Context(), pprof.Labels(deliveryLabel, t.Name())))
	h := newQueueHarness(t, &vendor.Capability{})
	gate, entered := make(chan struct{}), make(chan struct{})
	closing, closeGate := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	h.session.closeStarted, h.session.closeGate = closing, closeGate
	// Released on a failure too, so the harness can still close the session.
	releaseClose := sync.OnceFunc(func() { close(closeGate) })
	defer releaseClose()
	first := startDelivery(t, h.svc.Send, "c-late", promptA)
	testutil.Await(t, entered)
	for _, timer := range []error{
		h.clock.BlockUntilArmed(t.Context(), VendorDeliveryLimit),
		h.clock.BlockUntilArmed(t.Context(), VendorAnswerLimit),
	} {
		if timer != nil {
			t.Fatal(timer)
		}
	}
	h.clock.Advance(VendorDeliveryLimit)
	requireCode(t, testutil.Await(t, first), errcode.DeadlineExceeded)
	testutil.Await(t, closing)
	retry := startDelivery(t, h.svc.Send, "c-late", promptA)
	close(gate)
	testutil.Spin(t, "the delivery settled or waiting for the close", func() bool {
		return len(retry) > 0 || blockedIn(t, t.Name(), "(*vendorSessionActor).handOver+")
	})
	if len(retry) > 0 {
		t.Fatal("the actor went on while the deadline was still closing the session")
	}
	releaseClose()
	if err := testutil.Await(t, retry); err != nil {
		t.Fatalf("send = %v, want the real result of a delivery that succeeded", err)
	}
}
