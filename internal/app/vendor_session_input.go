package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
)

// requireVault refuses to hand a message to the vendor once the vault locked.
// The service checks when an operation starts; the actor may reach it later.
func (a *vendorSessionActor) requireVault() error {
	if a.manager.deps.Vault.Snapshot().State != vault.StateUnlocked {
		return errcode.New(errcode.VendorVaultLocked, "the vault is locked")
	}
	return nil
}

func (a *vendorSessionActor) steer(ctx context.Context, input vendor.Input, times *deliveryTimes) error {
	if a.state.Kind != vendor.StateRunning || a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	if err := a.requireVault(); err != nil {
		return err
	}
	lap := a.stopwatch()
	var err error
	silent := a.handOver(ctx, func() bool {
		err = a.session.Steer(ctx, vendor.TurnRef{ID: a.turnID}, input)
		return err != nil
	})
	times.vendor, times.delivered = lap(), err == nil
	if silent != nil {
		return silent
	}
	// A closed session took nothing: saying so keeps the user's message.
	if errors.Is(err, vendor.ErrSessionClosed) {
		return vendor.ErrSessionClosed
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
