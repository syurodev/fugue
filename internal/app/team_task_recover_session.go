package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// refuseUnprovedStop refuses to put an agent back on a task while the process
// of its last session may still run. Resuming it would give the conversation a
// second writer, and a fresh session would put a second agent in the same
// worktree, so neither happens: the user restarts the host, or cancels or keeps
// the diff of the task.
func (s *teamTaskService) refuseUnprovedStop(ctx context.Context, sessionID string) error {
	if sessionID == "" || s.sessions == nil {
		return nil
	}
	info, err := s.store.Snapshot(ctx, sessionID)
	if errors.Is(err, vendorstore.ErrSessionNotFound) {
		return nil
	}
	if err != nil {
		return boundaryError("read the task session", err)
	}
	if s.sessions.StopUnproved(&info) {
		return errcode.New(errcode.FailedPrecondition, "the previous process of this task may still be running; restart the Fugue host, then recover the task again")
	}
	return nil
}

func (s *teamTaskService) canResumeSession(ctx context.Context, sessionID string) bool {
	if sessionID == "" {
		return false
	}
	info, err := s.store.Snapshot(ctx, sessionID)
	return err == nil && info.State == vendorstore.StateDetached && info.ResumeHandle != ""
}
