package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// recordProfile writes a decided model or effort into a session record (nil
// leaves a value alone). It changes the record only: a running process takes
// the values at its next resume. A live session is written by its actor, a
// stopped one directly.
func (m *VendorSessions) recordProfile(ctx context.Context, sessionID string, model, effort *string) error {
	if actor := m.actor(sessionID); actor != nil {
		err := actor.call(ctx, &actorCommand{kind: commandControl, control: &actorControl{
			op: controlOpRecordProfile, recordModel: model, recordEffort: effort,
		}})
		if !errors.Is(err, vendor.ErrSessionClosed) {
			return err
		}
	}
	info, err := m.deps.Store.Snapshot(ctx, sessionID)
	if err != nil {
		return safeActorError(err)
	}
	if err = m.deps.Transcripts.RegisterSession(sessionID); err != nil {
		return safeActorError(err)
	}
	next, err := m.deps.Store.Append(ctx, sessionID, info.LastSequence, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, Model: model, Effort: effort,
	})
	if err != nil {
		return safeActorError(err)
	}
	if err = m.deps.Transcripts.PublishCommittedEvent(ctx, sessionID, next); err != nil {
		return safeActorError(err)
	}
	return nil
}

func (a *vendorSessionActor) runRecordProfile(ctx context.Context, c *actorControl) error {
	state, waiting := stateToStore(a.state)
	if err := a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: state, WaitingReason: waiting,
		Model: c.recordModel, Effort: c.recordEffort,
	}); err != nil {
		return err
	}
	if c.recordModel != nil {
		a.info.Model = *c.recordModel
	}
	if c.recordEffort != nil {
		a.info.Effort = *c.recordEffort
	}
	return nil
}
