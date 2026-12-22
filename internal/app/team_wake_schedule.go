package app

// When the wake loop runs without a trigger (FUG-585). Triggers deliver mail
// promptly; this timer only ends an open digest window and looks again at what
// no trigger reaches.

import (
	"context"
	"time"
)

// heldRetryInterval is how long held mail waits when no trigger reaches it,
// such as a refused send or the end of a resume backoff.
const heldRetryInterval = 30 * time.Second

// nextPassAt returns when the loop runs again without a trigger, if it has to.
// A digest window still open when the last pass began wakes at its end (§6.1:
// at most 30 s). All other mail was held by that pass, so it waits
// heldRetryInterval: a moment already passed must never be armed again, or
// the loop spins for as long as the recipient stays held.
//
// Two states hide mail from the listing and arm the retry on their own: a
// send still in flight, whose claimed rows are `delivering` and return to
// pending without a trigger when it is refused, and a listing that failed.
func (w *teamWake) nextPassAt(ctx context.Context, passStart time.Time) (time.Time, bool) {
	// Read before the listing: a send that ends in between has already
	// released its rows, so the listing shows them.
	inflight := w.hasInflight()
	recipients, err := w.deps.Store.PendingMailbox(ctx)
	if ctx.Err() != nil {
		return time.Time{}, false
	}
	retry := w.deps.Clock.Now().Add(heldRetryInterval)
	if err != nil {
		return retry, true
	}
	next := time.Time{}
	if inflight {
		next = retry
	}
	for _, r := range recipients {
		at := time.UnixMilli(r.EarliestPending).Add(digestWait)
		if r.HasImmediate || !at.After(passStart) {
			at = retry
		}
		if next.IsZero() || at.Before(next) {
			next = at
		}
	}
	return next, !next.IsZero()
}

func (w *teamWake) hasInflight() bool {
	w.inflightMu.Lock()
	defer w.inflightMu.Unlock()
	return len(w.inflight) > 0
}
