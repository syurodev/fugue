package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendor"
)

func (a *vendorSessionActor) steer(ctx context.Context, input vendor.Input) error {
	if a.state.Kind != vendor.StateRunning || a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	err := a.session.Steer(ctx, vendor.TurnRef{ID: a.turnID}, input)
	if errors.Is(err, vendor.ErrSessionClosed) {
		return nil
	}
	return safeActorError(err)
}

func (a *vendorSessionActor) interrupt(ctx context.Context) error {
	if a.state.Kind != vendor.StateRunning || a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	turnID := a.turnID
	a.userInterruptTurnID = turnID
	if a.manager.deps.Relay != nil {
		a.manager.deps.Relay.CancelTurn(a.info.ID, turnID)
	}
	supervise.Go(ctx, "user-interrupt-"+a.info.ID, func(taskCtx context.Context) error {
		err := a.session.Interrupt(taskCtx, vendor.TurnRef{ID: turnID})
		select {
		case a.interruptResults <- vaultInterruptResult{turnID: turnID, err: err}:
		case <-taskCtx.Done():
		}
		return nil
	})
	return nil
}
