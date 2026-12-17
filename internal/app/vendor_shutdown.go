package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/vendorstore"
)

// vendorShutdown is what the host's close needs of the vendor runtime.
type vendorShutdown struct {
	vaultSvc             *VaultService
	unregisterVaultGuard func()
	sessions             *VendorSessions
	prRefresher          *workItemsPRRefresher
	wiObs                *workItemsObserver
	transcripts          *Transcripts
	vs                   *vendorstore.Store
}

// wireVendorShutdown splits the vendor runtime's shutdown into the three steps
// of HostProcess.stopWriters and Close, in the order they must run.
func (hp *HostProcess) wireVendorShutdown(base context.Context, sd vendorShutdown) {
	hp.stopVendor = func() error {
		sd.vaultSvc.Close()
		// The API client goes before vault guard teardown so in-flight sends stop.
		if hp.rt.apiClientService != nil {
			hp.rt.apiClientService.Close()
		}
		if hp.rt.argocdService != nil {
			hp.rt.argocdService.Close()
		}
		// The database service goes first: its pools forward through the tunnels.
		if hp.rt.databaseService != nil {
			hp.rt.databaseService.Close()
		}
		if hp.rt.sshService != nil {
			hp.rt.sshService.Close()
		}
		if sd.unregisterVaultGuard != nil {
			sd.unregisterVaultGuard()
		}
		var budgetErr error
		if hp.rt.teamBudgets != nil {
			budgetErr = hp.rt.teamBudgets.Stop()
		}
		// Stops run on the host's lifetime context without its cancellation,
		// so a host close never skips the F9.2 stop order.
		err := errors.Join(budgetErr, sd.sessions.CloseAll(context.WithoutCancel(base)), sd.prRefresher.Stop(), sd.wiObs.Stop())
		hp.rt.sessionTools.tokens.revokeAll()
		hp.rt.sessionTools.endAllSessions()
		return err
	}
	hp.waitVendorTasks = func() error { return sd.sessions.WaitTasks(context.WithoutCancel(base)) }
	hp.closeVendorStores = func() error { return errors.Join(sd.transcripts.Close(), sd.vs.Close()) }
}
