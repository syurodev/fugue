package app

import (
	"context"
	"errors"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// It returns the unfinished sessions whose process it could not confirm gone:
// the store records no stop proof for them, so the caller must hold them back.
func reapLeftoverVendorProcesses(ctx context.Context, vs *vendorstore.Store, identities []vendorstore.ProcessIdentity, deps *HostDeps) []string {
	var unreaped []string
	for i := range identities {
		id := &identities[i]
		treeGone := reapOneLeftoverProcess(ctx, id, deps)
		if !id.ClosedUnproved && !treeGone {
			unreaped = append(unreaped, id.SessionID)
		}
		if id.ClosedUnproved && treeGone && vs != nil {
			if err := vs.ProveClosedStop(ctx, id.SessionID); err != nil {
				slog.Warn("reconciling closed unproved vendor session failed",
					"session_id", id.SessionID,
					"error_code", string(errcode.CodeOf(err)))
			}
		}
	}
	return unreaped
}

func reapOneLeftoverProcess(ctx context.Context, id *vendorstore.ProcessIdentity, deps *HostDeps) bool {
	if id.PID <= 0 {
		return true
	}
	identity := process.Identity{PID: int(id.PID), StartToken: id.StartToken, ScopeUnit: id.ScopeUnit}
	proof, err := process.Reap(ctx, identity, &process.ReapOptions{Clock: deps.Clock})
	if err == nil && process.TreeConfirmedGone(proof) {
		return true
	}
	// On uncontained platforms (macOS), ErrIdentityMismatch means the recorded
	// PID+StartToken no longer exists or was reused, so the old process is gone.
	if errors.Is(err, process.ErrIdentityMismatch) && id.ScopeUnit == "" && id.StartToken != "" {
		return true
	}
	slog.Warn("reaping a leftover vendor process failed",
		"session_id", id.SessionID,
		"proof_reason", proof.Reason,
		"error_code", string(errcode.CodeOf(err)))
	return false
}
