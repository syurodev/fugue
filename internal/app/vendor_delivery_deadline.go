package app

import (
	"context"
	"errors"
	"fmt"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// VendorDeliveryLimit is how long the vendor may take over one Send or Steer.
// Nothing else ends a call the vendor never answers (a blocked stdin write, an
// RPC with no reply), and the actor serves nothing, Stop included, meanwhile.
const VendorDeliveryLimit = 2 * time.Minute

// errVendorSilent is its own code: whether the vendor took the message is not
// known, so no client may offer to send it again as if it did not.
var errVendorSilent = errcode.New(errcode.VendorDeliveryUnknown, "the vendor did not answer and the session was stopped; the message may have been delivered")

// handOver runs one delivery call, which reports whether it failed. Past
// VendorDeliveryLimit it closes the vendor session, which is what ends such a
// call, and returns the failure that stops the actor: the session is stored as
// stopped, where the user can resume it.
func (a *vendorSessionActor) handOver(ctx context.Context, call func() (failed bool)) error {
	timer := a.manager.deps.Clock.NewTimer(VendorDeliveryLimit)
	returned := make(chan struct{})
	// The watcher and the caller both claim this: a tick that fires late never
	// closes a session whose call has returned.
	var settled atomic.Bool
	watched := make(chan struct{})
	a.manager.spawn("app.vendor-delivery-deadline", func(context.Context) error {
		defer close(watched)
		select {
		case <-returned:
		case <-timer.C():
			if !settled.CompareAndSwap(false, true) {
				return nil
			}
			// The actor's failure closes again and records what the stop proved.
			if _, err := a.session.Close(context.WithoutCancel(ctx), vendor.CloseActorFailure); err != nil {
				a.logError(context.WithoutCancel(ctx), "closing a silent vendor session failed", err)
			}
		}
		return nil
	})
	failed := call()
	expired := !settled.CompareAndSwap(false, true)
	// Stopped here, not by the watcher, so no timer outlasts the call.
	timer.Stop()
	close(returned)
	if expired {
		// The close that has begun ends before the actor takes anything else.
		<-watched
	}
	if failed && expired {
		return fmt.Errorf("%w: %w", errVendorSilent, ErrVendorActorFailed)
	}
	return nil
}

// actorFailureMessage words the log line of an actor that stops on its own.
func actorFailureMessage(cause error) string {
	if errors.Is(cause, errVendorSilent) {
		return "vendor session actor stopped after the vendor did not answer a delivery"
	}
	return "vendor session actor stopped after a persistence failure"
}
