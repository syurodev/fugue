package app

import (
	"context"
	"errors"
	"runtime"

	"github.com/syurodev/fugue/internal/vendorstore"
)

// maxSequenceConflicts bounds how often one team write re-reads the team and
// appends again after losing the optimistic sequence race. A team's event log
// has many routine writers (task progress, turn events, the silence watchdog,
// the mailbox delivery); every lost race means another writer committed, so
// the retries make progress and the bound only guards a store that keeps
// reporting a conflict for another reason. It is sized well above the writers
// one team can have at once (the agent cap, the lead, the watchdog and the
// user), so a decision the user already made is not lost to routine traffic.
const maxSequenceConflicts = 64

// retryOnSequenceConflict runs attempt, which re-reads the team and appends at
// its fresh sequence, again while it reports vendorstore.ErrSequenceConflict.
// It stops at the first other result, when the context ends, or when the
// budget is spent, and then returns the last error for the caller to wrap.
// Each retry yields the processor first so the winning writer can finish.
func retryOnSequenceConflict(ctx context.Context, attempt func() error) error {
	var err error
	for range maxSequenceConflicts {
		if err = attempt(); !errors.Is(err, vendorstore.ErrSequenceConflict) {
			return err
		}
		if ctxErr := ctx.Err(); ctxErr != nil {
			return boundaryError("retry the team write", ctxErr)
		}
		runtime.Gosched()
	}
	return err
}
