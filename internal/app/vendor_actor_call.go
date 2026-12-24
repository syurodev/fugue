package app

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/vendor"
)

// operationKey marks the context of a deduplicated vendor operation
// (vendorOps).
type operationKey struct{}

// call hands a command to the actor and waits for its answer. The context can
// always withdraw a command the actor has not accepted. Once accepted, the
// actor runs it on its own context, so for a deduplicated operation the context
// no longer ends the wait: the operation stays in flight until the actor
// answers or ends, and never records a failure for work that goes on.
func (a *vendorSessionActor) call(ctx context.Context, command *actorCommand) error {
	select {
	case <-a.done:
		return actorEnded(command.kind)
	default:
	}
	result := make(chan error, 1)
	request := actorRequest{command: *command, result: result}
	if times, ok := ctx.Value(deliveryTimesKey{}).(*deliveryTimes); ok {
		request.command.times = times
	}
	accepted, err := a.submit(ctx, &request)
	if !accepted {
		return err
	}
	return a.answer(ctx, command.kind, result)
}

// submit gives the request to the actor, unless the context or the actor ends
// first; accepted false makes err the answer of the call.
func (a *vendorSessionActor) submit(ctx context.Context, request *actorRequest) (accepted bool, err error) {
	lap := a.stopwatch()
	// An ended context withdraws the command even from an actor that is free.
	if err := ctx.Err(); err != nil {
		return false, fmt.Errorf("send actor command: %w", err)
	}
	select {
	case a.commands <- *request:
	case <-a.done:
		return false, actorEnded(request.command.kind)
	case <-ctx.Done():
		return false, fmt.Errorf("send actor command: %w", ctx.Err())
	}
	if request.command.times != nil {
		request.command.times.wait = lap()
	}
	return true, nil
}

// answer waits for what the accepted command did.
func (a *vendorSessionActor) answer(ctx context.Context, kind commandKind, result <-chan error) error {
	abandoned := ctx.Done()
	if ctx.Value(operationKey{}) != nil {
		abandoned = nil
	}
	select {
	case err := <-result:
		return err
	case <-abandoned:
		return fmt.Errorf("wait for actor command: %w", ctx.Err())
	case <-a.done:
		// The answer may have been sent just before the actor ended.
		select {
		case err := <-result:
			return err
		default:
			return actorEnded(kind)
		}
	}
}

// actorEnded is the answer of an actor that is gone: a close has nothing left
// to do.
func actorEnded(kind commandKind) error {
	if kind == commandClose {
		return nil
	}
	return vendor.ErrSessionClosed
}

// settle records a new actor's session and marks it ready. The process runs by
// now, so the start's bound no longer applies: cutting it here would leave a
// session nobody owns, or report one that exists as failed.
func settle(ctx context.Context, actor *vendorSessionActor, record commandKind) error {
	ctx = context.WithoutCancel(ctx)
	if err := actor.call(ctx, &actorCommand{kind: record}); err != nil {
		return err
	}
	return actor.call(ctx, &actorCommand{kind: commandReady})
}
