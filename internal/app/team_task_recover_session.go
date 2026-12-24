package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// refuseUnprovedChain applies refuseUnprovedStop to every unknown task an
// answer to topTaskID would move, along the chain the question was forwarded.
// The card asks this before it resolves, so a refused answer can be given
// again.
func (s *teamTaskService) refuseUnprovedChain(ctx context.Context, teamID string, tasks []vendorstore.TaskRecord, topTaskID string) error {
	seen := make(map[string]bool, 4)
	for id := topTaskID; id != "" && !seen[id]; {
		seen[id] = true
		cur, ok := findTask(tasks, id)
		if !ok || !s.taskAcceptsQuestionAnswer(ctx, teamID, cur) {
			break
		}
		if cur.State == vendorstore.TaskStateUnknown {
			if err := s.refuseUnprovedStop(ctx, cur.SessionID); err != nil {
				return err
			}
		}
		next, err := s.forwardedFromTaskID(ctx, teamID, id)
		if err != nil {
			return err
		}
		id = next
	}
	return nil
}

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
		return errcode.New(errcode.FailedPrecondition, "the previous process of this task may still be running; restart the Fugue host, then try again")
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
