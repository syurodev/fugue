package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// capCannotSteer selects a vendor that takes one turn at a time: only it needs
// the host's prompt queue.
func capCannotSteer(c *vendor.Capability) bool { return !c.Steer }

// QueuePrompt holds a prompt for a session whose vendor cannot steer, to be sent
// when the running turn ends. It refuses with turn_not_running when no turn
// runs (the caller sends instead) and with failed_precondition when the queue
// is full. The text follows the same rules as Send and never reaches a log.
func (s *VendorService) QueuePrompt(ctx context.Context, principal string, cmd VendorInput) (QueuedPromptView, error) {
	view, err := s.queuePrompt(ctx, principal, &cmd)
	s.logRefusal(ctx, vendorOpQueue, "", "", cmd.SessionID, err)
	return view, err
}

func (s *VendorService) queuePrompt(ctx context.Context, principal string, cmd *VendorInput) (QueuedPromptView, error) {
	if err := authorizeVendor(principal); err != nil {
		return QueuedPromptView{}, err
	}
	if commandErr := fugueCommandError(cmd.Text); commandErr != nil {
		return QueuedPromptView{}, commandErr
	}
	input, err := userInput(cmd)
	if err != nil {
		return QueuedPromptView{}, err
	}
	// Like Send, refuse at once what the vendor cannot take natively, so a
	// prompt that would fail at the end of the turn is not held.
	caps, err := s.sessionCapability(ctx, principal, cmd.SessionID, capCannotSteer)
	if err != nil {
		return QueuedPromptView{}, err
	}
	if nativeErr := vendor.RequireNative(input.Attachments, &caps); nativeErr != nil {
		return QueuedPromptView{}, errcode.Wrap(errcode.CodeOf(nativeErr), "check native attachments", nativeErr)
	}
	return runCapableExtra(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorInputRunLimit, capCannotSteer,
		[]string{vendorOpQueue, cmd.SessionID, cmd.Text}, func(opCtx context.Context) (QueuedPromptView, error) {
			times := &deliveryTimes{}
			started := s.ops.clock.Now()
			view, err := s.sessions.QueuePrompt(context.WithValue(opCtx, deliveryTimesKey{}, times), cmd.SessionID, input, len(cmd.Attachments), cmd.Text)
			logSlowDelivery(context.WithoutCancel(opCtx), s.log(), vendorOpQueue, cmd.SessionID, s.ops.clock.Now().Sub(started), times, "queued", err == nil)
			return view, err
		})
}

// CancelQueuedResult is what a cancel did: how many prompts it dropped and,
// when none, a host-worded line for the user.
type CancelQueuedResult struct {
	Cancelled int
	Message   string
}

// CancelQueuedPrompts drops one held prompt, or every one when promptID is
// empty. It is deduplicated by command id like QueuePrompt, so a late retry
// does not drop prompts queued after the first try. Any cancel also dismisses
// the session's notice. A prompt the turn's end sent first is not
// there to drop; the message says so.
func (s *VendorService) CancelQueuedPrompts(ctx context.Context, principal, commandID, sessionID, promptID string) (CancelQueuedResult, error) {
	if err := authorizeVendor(principal); err != nil {
		return CancelQueuedResult{}, err
	}
	if _, err := s.store.Snapshot(ctx, sessionID); err != nil {
		return CancelQueuedResult{}, publicVendorError(err)
	}
	_, extra, done, err := s.ops.runExtra(ctx, commandID, []string{vendorOpCancelQueued, sessionID, promptID}, VendorUnaryLimit,
		func(context.Context) (VendorSessionView, any, error) {
			res := CancelQueuedResult{Cancelled: s.sessions.prompts.Cancel(sessionID, promptID)}
			s.sessions.prompts.ClearNotice(sessionID)
			switch {
			case res.Cancelled > 0:
			case promptID != "":
				res.Message = "That message was already sent."
			default:
				res.Message = "No messages were queued."
			}
			return VendorSessionView{}, res, nil
		})
	if err != nil {
		return CancelQueuedResult{}, err
	}
	if !done {
		return CancelQueuedResult{}, errcode.New(errcode.DeadlineExceeded, "the vendor operation is still running; retry with the same command_id")
	}
	res, ok := extra.(CancelQueuedResult)
	if !ok {
		return CancelQueuedResult{}, errcode.New(errcode.Internal, "unexpected vendor control result")
	}
	return res, nil
}

// QueuePrompt adds a prompt to the session's queue through its actor, so the
// check that a turn runs and the add cannot interleave with the turn's end.
func (m *VendorSessions) QueuePrompt(ctx context.Context, sessionID string, input vendor.Input, attachments int, text string) (QueuedPromptView, error) {
	if err := vendor.ValidateInput(input); err != nil {
		return QueuedPromptView{}, errcode.Wrap(errcode.CodeOf(err), "validate vendor input", err)
	}
	id, err := m.deps.IDs.NewID()
	if err != nil {
		return QueuedPromptView{}, errcode.New(errcode.Internal, "could not allocate a queued prompt id")
	}
	item := queuedPrompt{
		bytes: inputBytes(&input),
		view:  QueuedPromptView{ID: id, Preview: vendor.QueuePreview(text, attachments), AttachmentCount: attachments},
		input: input,
	}
	if err := m.call(ctx, sessionID, &actorCommand{kind: commandQueuePrompt, queued: &item}); err != nil {
		return QueuedPromptView{}, err
	}
	return item.view, nil
}
