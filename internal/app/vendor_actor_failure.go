package app

import (
	"context"
	"errors"
	"fmt"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Operation names an actor write reports when it fails. They are fixed words
// of this package, so the failure log can carry them.
const (
	opAppend          = "append"
	opPublishEvent    = "publish_event"
	opRecordItem      = "record_item"
	opUpdateItem      = "update_item"
	opCreateSession   = "create_session"
	opRegisterSession = "register_session"
	opSettle          = "settle"
	opUnknown         = "unknown"
)

// actorWriteError is a failed actor write: which operation, which event or item
// kind, and the code the store gave. It carries no wire content, so the failure
// log may print every field.
type actorWriteError struct {
	op, kind  string
	storeCode errcode.Code
	cause     error
}

func (e *actorWriteError) Error() string { return e.cause.Error() }
func (e *actorWriteError) Unwrap() error { return e.cause }

// actorWriteFailure wraps a store or transcript error as the safe actor
// failure. Only the typed code of err survives; its text can hold vendor output.
func actorWriteFailure(op, kind string, err error) error {
	return &actorWriteError{
		op: op, kind: kind, storeCode: errcode.CodeOf(err),
		cause: fmt.Errorf("%w: %w", ErrVendorActorFailed, safeActorError(err)),
	}
}

func (a *vendorSessionActor) logActorFailure(ctx context.Context, msg string, cause error) {
	op, kind, code := opUnknown, "", errcode.CodeOf(cause)
	var write *actorWriteError
	if errors.As(cause, &write) {
		op, kind, code = write.op, write.kind, write.storeCode
	}
	a.manager.deps.Logger.ErrorContext(ctx, msg,
		"session_id", a.info.ID,
		"operation", op,
		"kind", kind,
		"error_code", string(code),
	)
}

// recordFailureState writes what a failed actor leaves behind so the stored
// session stops saying it is live: open turns end unknown, then the session is
// detached (a proved stop and a handle to resume) or closed with the reason
// actor_failure. It is best effort: when the store cannot take these writes
// either, vendorstore.Recover detaches the session at the next host start, the
// same recovery a host crash gets.
func (a *vendorSessionActor) recordFailureState(ctx context.Context, proof process.StopProof, closeErr error) {
	if err := a.persistFailureState(ctx, proof, closeErr); err != nil {
		a.logActorFailure(ctx, "vendor session state after actor failure not recorded", err)
	}
}

func (a *vendorSessionActor) persistFailureState(ctx context.Context, proof process.StopProof, closeErr error) error {
	// A turn that cannot be ended must not keep the session stored as live
	// either; startup recovery ends any turn left open.
	if err := a.endOpenTurnsUnknown(ctx); err != nil {
		a.logActorFailure(ctx, "turns of the stopped process not ended", err)
	}
	// A settle that fails must not keep the session stored as live.
	if err := a.settle(ctx); err != nil {
		a.logActorFailure(ctx, "runs of the stopped process not settled", err)
	}
	proved := closeErr == nil && proof.Status == process.StopProofProved
	status := string(process.StopProofUnknown)
	if proved {
		status = string(process.StopProofProved)
	}
	if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorProcessExited, StopProof: status}); err != nil {
		return err
	}
	if proved && a.info.ResumeHandle != "" && a.manager.vendorSupportsResume(ctx, a.info.Vendor) {
		a.state = vendor.State{Kind: vendor.StateDetached}
		return a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached})
	}
	a.state = vendor.State{Kind: vendor.StateClosed}
	return a.append(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionClosed, StopProof: status, State: vendorstore.StateClosed,
		CloseReason: string(vendor.CloseActorFailure),
	})
}

func (a *vendorSessionActor) endOpenTurnsUnknown(ctx context.Context) error {
	open := make([]string, 0, len(a.turns)+1)
	for id := range a.turns {
		open = append(open, id)
	}
	if a.turnID != "" && !a.turns[a.turnID] {
		open = append(open, a.turnID)
	}
	slices.Sort(open)
	var failures []error
	for _, id := range open {
		if err := a.append(ctx, &vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: id, Outcome: vendorstore.OutcomeUnknown}); err != nil {
			// Its end may be committed already with only the publish failed.
			failures = append(failures, err)
			continue
		}
		a.logTurnEnd(ctx, id, vendorstore.OutcomeUnknown)
		delete(a.turns, id)
	}
	a.turnID = ""
	return errors.Join(failures...)
}

// isUnknownItemUpdate tells an update the store refuses because the item it
// names was never stored (the vendor sent a result for output the host did not
// record) from a store failure. Only the first is survivable.
func isUnknownItemUpdate(err error) bool {
	code := errcode.CodeOf(err)
	return code == errcode.NotFound || code == errcode.InvalidArgument
}

func (a *vendorSessionActor) logSkippedUpdate(ctx context.Context, kind string, err error) {
	a.manager.deps.Logger.WarnContext(ctx, "vendor item update skipped: the item was never stored",
		"session_id", a.info.ID,
		"operation", opUpdateItem,
		"kind", kind,
		"error_code", string(errcode.CodeOf(err)),
	)
}
