package app

import (
	"context"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// queuePrompt holds a prompt while the turn runs. A session with no turn takes
// a Send instead, so the caller learns the queue is not the way. The rule is
// the one GetComposerState applies: only a state where Enter says queue holds a
// prompt (the service has checked that the vendor cannot steer).
func (a *vendorSessionActor) queuePrompt(p *queuedPrompt) error {
	if a.detaching {
		return vendor.ErrSessionClosed
	}
	if a.turnID == "" {
		return vendor.ErrTurnNotRunning
	}
	facts := vendor.ComposerFacts{State: string(a.state.Kind)}
	if vendor.DecideEnter(&facts).Action != vendor.EnterQueue {
		return errcode.New(errcode.FailedPrecondition, "the session state does not allow queueing a prompt")
	}
	return a.manager.prompts.Add(a.info.ID, p)
}

// afterFugueTurn runs when a Fugue turn has ended and the session is ready: a
// completed turn sends the next held prompt. Any other end has already dropped
// the queue (see append): the user stopped it or it failed, and the held
// prompts were written for a turn that went on.
func (a *vendorSessionActor) afterFugueTurn(ctx context.Context, outcome string) error {
	if outcome != vendorstore.OutcomeCompleted {
		return nil
	}
	return a.drainQueue(ctx)
}

// drainQueue sends the oldest held prompt as a new turn. A prompt the vendor
// refuses for what it holds (its attachments, its shape) is dropped alone and
// the next one is tried; a failure of the session itself (a locked vault, a
// closing session, an unavailable vendor) drops the rest too, since every
// prompt would meet it. Either way the notice says how many were not sent and
// why. Only error codes reach the log, never a prompt.
func (a *vendorSessionActor) drainQueue(ctx context.Context) error {
	dropped, reason := 0, ""
	for {
		next, ok := a.manager.prompts.Next(a.info.ID)
		if !ok {
			break
		}
		err := a.sendQueued(ctx, &next.input)
		if err == nil {
			break
		}
		if errors.Is(err, errVendorSilent) {
			a.noteUnanswered(dropped + a.manager.prompts.Cancel(a.info.ID, ""))
		}
		if errors.Is(err, ErrVendorActorFailed) {
			return err
		}
		a.logError(ctx, "queued prompt could not be sent", err)
		code := errcode.CodeOf(err)
		dropped++
		reason = queueDropReason(code)
		if !isPromptRefusal(code) {
			dropped += a.manager.prompts.Cancel(a.info.ID, "")
			break
		}
	}
	a.noteDropped(dropped, reason)
	return nil
}

// sendQueued is Send for a held prompt: it needs the unlocked vault like the
// service's Send does. The snapshot and the vendor call have their own bounds
// (TurnSnapshotCap, VendorDeliveryLimit); one bound over both would cut a slow
// vendor off with its turn started and unrecorded.
func (a *vendorSessionActor) sendQueued(ctx context.Context, in *vendor.Input) error {
	if err := a.requireVault(); err != nil {
		return err
	}
	var times deliveryTimes
	lap := a.stopwatch()
	err := a.syncAfter(ctx, a.send(ctx, *in, &times))
	logSlowDelivery(context.WithoutCancel(ctx), a.manager.deps.Logger, "queue_drain", a.info.ID, lap(), &times, "delivered", times.delivered)
	return err
}

// isPromptRefusal reports a refusal that belongs to one prompt's content.
func isPromptRefusal(code errcode.Code) bool {
	return code == errcode.InvalidArgument || code == errcode.VendorUnsupported
}

// dropQueueAfter drops the held prompts when the turn ended any way but
// completed: a stop, a failure or an unknown end. They were written for a turn
// that went on, so sending them into the next one would surprise the user.
func (a *vendorSessionActor) dropQueueAfter(end *vendorstore.Event) {
	if end.TurnID != a.turnID || end.Outcome == vendorstore.OutcomeCompleted {
		return
	}
	reason := "the turn was stopped"
	if end.Outcome == vendorstore.OutcomeFailed {
		reason = "the turn failed"
	}
	a.dropQueue(reason)
}

// dropQueue drops every held prompt and tells the user.
func (a *vendorSessionActor) dropQueue(reason string) {
	a.noteDropped(a.manager.prompts.Cancel(a.info.ID, ""), reason)
}

// noteDropped records the host's notice for prompts it did not send. The words
// come from the reason alone, never from a prompt.
func (a *vendorSessionActor) noteDropped(n int, reason string) {
	if n == 0 {
		return
	}
	noun := "messages were"
	if n == 1 {
		noun = "message was"
	}
	a.manager.prompts.SetNotice(a.info.ID, fmt.Sprintf("%d queued %s not sent: %s.", n, noun, reason))
}

// noteUnanswered records the notice for a prompt the vendor never answered,
// which it may have taken, and the unsent ones behind it.
func (a *vendorSessionActor) noteUnanswered(unsent int) {
	notice := "The vendor did not answer in time. One queued message may have been sent."
	if unsent > 0 {
		verb := "were"
		if unsent == 1 {
			verb = "was"
		}
		notice = fmt.Sprintf("The vendor did not answer in time. One queued message may have been sent; %d more %s not.", unsent, verb)
	}
	a.manager.prompts.SetNotice(a.info.ID, notice)
}

// queueDropReason words an error code for the notice.
func queueDropReason(code errcode.Code) string {
	switch {
	case code == errcode.VendorVaultLocked:
		return "the vault is locked"
	case isPromptRefusal(code):
		return "the vendor refused it"
	case code == errcode.DeadlineExceeded:
		return "the vendor did not answer in time"
	}
	return "the session could not take it"
}
