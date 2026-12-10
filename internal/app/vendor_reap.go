package app

import (
	"context"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func reapLeftoverVendorProcesses(ctx context.Context, vs *vendorstore.Store, identities []vendorstore.ProcessIdentity, deps *HostDeps) {
	for i := range identities {
		id := &identities[i]
		treeGone := id.PID <= 0
		if id.PID > 0 {
			identity := process.Identity{PID: int(id.PID), StartToken: id.StartToken, ScopeUnit: id.ScopeUnit}
			proof, err := process.Reap(ctx, identity, &process.ReapOptions{Clock: deps.Clock})
			if err != nil {
				slog.Warn("reaping a leftover vendor process failed",
					"error_code", string(errcode.CodeOf(err)))
			} else if process.TreeConfirmedGone(proof) {
				treeGone = true
			}
		}
		if id.ClosedUnproved && treeGone && vs != nil {
			if err := vs.ProveClosedStop(ctx, id.SessionID); err != nil {
				slog.Warn("reconciling closed unproved vendor session failed",
					"session_id", id.SessionID,
					"error_code", string(errcode.CodeOf(err)))
			}
		}
	}
}
