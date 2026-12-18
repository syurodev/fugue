package vendor_test

// The listing stop watch (FUG-405): the stop runs when the context ends, and
// release returns only after a running stop has finished, so no goroutine of a
// listing outlives the listing.

import (
	"context"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

func TestStopListingOnDoneJoinsARunningStop(t *testing.T) {
	t.Parallel()
	ctx, cancel := context.WithCancel(t.Context())
	started := make(chan struct{})
	finish := make(chan struct{})
	var finished atomic.Bool
	release := vendor.StopListingOnDone(ctx, "test.listing-stop", func() {
		close(started)
		<-finish
		finished.Store(true)
	})
	cancel()
	<-started

	released := make(chan struct{})
	supervise.Go(context.Background(), "test.listing-release", func(context.Context) error {
		release()
		close(released)
		return nil
	})
	select {
	case <-released:
		t.Fatal("release returned while the stop was still running")
	default:
	}
	close(finish)
	<-released
	if !finished.Load() {
		t.Fatal("release returned before the stop finished")
	}
}

func TestStopListingOnDoneDoesNotStopAFinishedListing(t *testing.T) {
	t.Parallel()
	var stops atomic.Int32
	release := vendor.StopListingOnDone(t.Context(), "test.listing-stop", func() { stops.Add(1) })
	release()
	if stops.Load() != 0 {
		t.Fatalf("stop ran %d times for a listing that finished in time", stops.Load())
	}
}
