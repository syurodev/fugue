package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// queuePrompt holds a prompt while the turn runs. A session with no turn takes
// a Send instead, so the caller learns the queue is not the way.
func (a *vendorSessionActor) queuePrompt(p *queuedPrompt) error {
	if a.detaching {
		return vendor.ErrSessionClosed
	}
	if a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	return a.manager.prompts.Add(a.info.ID, p)
}

// afterFugueTurn runs when a Fugue turn has ended and the session is ready: a
// completed turn sends the next held prompt. Any other end has already dropped
// the queue (see append): the user stopped it or it failed, and the held
// prompts were written for a turn that went on.
func (a *vendorSessionActor) afterFugueTurn(ctx context.Context, outcome string) error {
	if outcome != vendorstore.OutcomeCompleted {
		return nil
	}
	return a.drainQueue(ctx)
}

// drainQueue sends the oldest held prompt as a new turn. A prompt the vendor
// refuses is dropped with the rest of the queue: the next one would meet the
// same refusal. Only the error code is logged, never the prompt.
func (a *vendorSessionActor) drainQueue(ctx context.Context) error {
	next, ok := a.manager.prompts.Next(a.info.ID)
	if !ok {
		return nil
	}
	err := a.syncAfter(ctx, a.send(ctx, next.input))
	if err == nil {
		return nil
	}
	if errors.Is(err, ErrVendorActorFailed) {
		return err
	}
	a.manager.prompts.Cancel(a.info.ID, "")
	a.logError(ctx, "queued prompt could not be sent", err)
	return nil
}

// dropQueueAfter drops the held prompts when the turn ended any way but
// completed: a stop, a failure or an unknown end. They were written for a turn
// that went on, so sending them into the next one would surprise the user.
func (a *vendorSessionActor) dropQueueAfter(end *vendorstore.Event) {
	if end.TurnID == a.turnID && end.Outcome != vendorstore.OutcomeCompleted {
		a.manager.prompts.Cancel(a.info.ID, "")
	}
}
