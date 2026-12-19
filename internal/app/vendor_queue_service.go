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
	return runCapableExtra(s, ctx, principal, cmd.SessionID, cmd.CommandID, VendorUnaryLimit, capCannotSteer,
		[]string{vendorOpQueue, cmd.SessionID, cmd.Text}, func(opCtx context.Context) (QueuedPromptView, error) {
			return s.sessions.QueuePrompt(opCtx, cmd.SessionID, input, len(cmd.Attachments), cmd.Text)
		})
}

// CancelQueuedPrompts drops one held prompt, or every one when promptID is
// empty, and returns how many it dropped. It is idempotent, so it needs no
// command id.
func (s *VendorService) CancelQueuedPrompts(ctx context.Context, principal, sessionID, promptID string) (int, error) {
	if err := authorizeVendor(principal); err != nil {
		return 0, err
	}
	if _, err := s.store.Snapshot(ctx, sessionID); err != nil {
		return 0, publicVendorError(err)
	}
	return s.sessions.prompts.Cancel(sessionID, promptID), nil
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
		view:  QueuedPromptView{ID: id, Preview: vendor.QueuePreview(text, attachments), AttachmentCount: attachments},
		input: input,
	}
	if err := m.call(ctx, sessionID, &actorCommand{kind: commandQueuePrompt, queued: &item}); err != nil {
		return QueuedPromptView{}, err
	}
	return item.view, nil
}
