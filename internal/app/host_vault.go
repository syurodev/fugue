package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/vault"
)

// newHostVault opens the host vault and the Host API vault service over it;
// the service is published on hp before any later step can fail, so the
// caller's error paths own closing it.
func newHostVault(ctx context.Context, hp *HostProcess, store *storage.Store, deps *HostDeps) (*vault.Service, *VaultService, error) {
	v, err := vault.NewService(ctx, vault.NewSQLKeyringStore(store.DB()), deps.IDs)
	if err != nil {
		return nil, nil, errcode.Wrap(errcode.Internal, "create the host vault", err)
	}
	vaultSvc, err := newVaultService(v, hp.rt.hub, deps.Clock)
	if err != nil {
		return nil, nil, errcode.Wrap(errcode.Internal, "create the host vault service", err)
	}
	hp.rt.vaultService = vaultSvc
	return v, vaultSvc, nil
}
