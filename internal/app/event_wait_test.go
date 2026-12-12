package app

import (
	"context"
	"errors"
	"testing"

	"github.com/syurodev/fugue/internal/testutil"
)

// nextWithin returns the next event of sub, failing the test if none arrives
// within testutil.HangTimeout. t.Context() has no deadline, so an unbounded
// wait on a missed event stalls the whole package until its timeout and the
// log never says which event was missing (FUG-279). what names the event the
// test expects, for that failure message. ok=false means the stream ended.
func nextWithin(t *testing.T, sub *Subscription, what string) (Event, bool) {
	t.Helper()
	return nextWithinCtx(t, t.Context(), sub, what)
}

// nextWithinCtx is nextWithin for a caller that owns the parent context.
func nextWithinCtx(t *testing.T, parent context.Context, sub *Subscription, what string) (Event, bool) {
	t.Helper()
	ctx, cancel := context.WithTimeout(parent, testutil.HangTimeout)
	defer cancel()
	ev, ok := sub.Next(ctx)
	if !ok && errors.Is(ctx.Err(), context.DeadlineExceeded) {
		t.Fatalf("hang: no %s within %v", what, testutil.HangTimeout)
	}
	return ev, ok
}
