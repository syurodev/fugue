package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func (m *VendorSessions) installStartedActor(
	ctx context.Context,
	info *vendorstore.Session,
	started vendor.Session,
	observations <-chan vendor.Observation,
	pending *pendingOwner,
	tap process.FrameTap,
	cwd string,
	storedTurns ...string,
) (*vendorSessionActor, error) {
	setProcessIdentity(info, started)
	actor := newVendorSessionActor(m, info, started, observations)
	actor.traceTap = tap
	actor.cwd = cwd
	// A resumed subagent writes children under the turn of its first run. A
	// vendor-origin turn the store already holds must not be started again (its
	// row exists, and the store refuses a second one), so it counts as closed.
	for _, id := range storedTurns {
		actor.closedVendorTurns[id] = true
	}
	if err := m.installActor(info.ID, actor, pending); err != nil {
		m.closeAndSettlePending(ctx, started, pending)
		if tap != nil {
			tap.Close()
		}
		return nil, err
	}
	return actor, nil
}

func (m *VendorSessions) startAdapter(ctx context.Context, vendorName string, spec *vendor.StartSpec) (vendor.Session, <-chan vendor.Observation, *pendingOwner, process.FrameTap, error) {
	adapter, err := m.adapterFor(vendorName)
	if err != nil {
		return nil, nil, nil, nil, err
	}
	finishSpawn := m.beginInflightSpawn()
	defer finishSpawn()
	var pending *pendingOwner
	specCopy := *spec
	if specCopy.Logger == nil {
		specCopy.Logger = m.deps.Logger
	}
	tap := m.maybeTraceTap(ctx, &specCopy, vendorName)
	origOnSpawned := spec.OnSpawned
	specCopy.OnSpawned = func(owner vendor.PeerOwner) {
		if m.deps.TestDelaySpawnRegistration != nil {
			m.deps.TestDelaySpawnRegistration(ctx)
		}
		pending = m.addPendingOwner(owner)
		finishSpawn()
		if origOnSpawned != nil {
			origOnSpawned(owner)
		}
	}
	session, err := adapter.Start(ctx, &specCopy)
	if err != nil {
		finishSpawn()
		m.retirePendingOwner(pending)
		if tap != nil {
			tap.Close()
		}
		m.deps.Logger.ErrorContext(ctx, "vendor adapter start failed",
			"session_id", spec.SessionID,
			"error_code", string(errcode.CodeOf(err)),
		)
		return nil, nil, nil, nil, safeActorError(err)
	}
	finishSpawn()
	observations, ok := observationsOf(session)
	if !ok {
		m.closeAndSettlePending(ctx, session, pending)
		if tap != nil {
			tap.Close()
		}
		return nil, nil, nil, nil, errcode.New(errcode.FailedPrecondition, "adapter session does not expose observations")
	}
	return session, observations, pending, tap, nil
}
