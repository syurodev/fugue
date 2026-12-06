package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// stoppableTaskState reports whether a stop may end a task in s (§3.1): the
// active states whose stop transition lands in stopped. A queued task never
// ran and is refused.
func stoppableTaskState(s vendorstore.TaskState) bool {
	switch s {
	case vendorstore.TaskStateStarting, vendorstore.TaskStateRunning,
		vendorstore.TaskStateAsking, vendorstore.TaskStateChecking:
		return true
	case vendorstore.TaskStateQueued, vendorstore.TaskStateReview, vendorstore.TaskStateIntegrating,
		vendorstore.TaskStateDone, vendorstore.TaskStateFailed, vendorstore.TaskStateStopped,
		vendorstore.TaskStateCancelled, vendorstore.TaskStateUnknown:
		return false
	}
	return false
}

// StopByUser applies the local user's stop to one active task (host-api
// §5.3): the task ends as stopped under the caller's expected revision, its
// non-terminal descendants are cancelled, and every affected vendor session is
// closed with a stop reason so the mid-turn death path never marks the task
// unknown. The task's worktree and diff are never touched; only the §9
// retention pruning reclaims them later.
func (s *teamTaskService) StopByUser(ctx context.Context, teamID, taskID string, expectedRevision int64, reason string) (string, error) {
	target, err := s.resolveStopTarget(ctx, teamID, taskID, expectedRevision)
	if err != nil {
		return "", err
	}
	return target.TaskID, s.stopTaskAtRevision(ctx, teamID, target, expectedRevision, reason)
}

// resolveStopTarget reads the team and validates the stop's target and the
// caller's expected revision.
func (s *teamTaskService) resolveStopTarget(ctx context.Context, teamID, taskID string, expectedRevision int64) (*vendorstore.TaskRecord, error) {
	rec, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		if errors.Is(err, vendorstore.ErrTeamNotFound) {
			return nil, errcode.New(errcode.TasksTeamNotFound, "the team does not exist")
		}
		return nil, boundaryError("read the team", err)
	}
	if rec.State != vendorstore.TeamStateActive {
		return nil, errcode.New(errcode.TasksTeamEnded, "the team is not active")
	}
	target, ok := findTask(tasks, taskID)
	if !ok {
		return nil, errcode.New(errcode.TasksTaskNotFound, "the team task does not exist in this team")
	}
	if !stoppableTaskState(target.State) {
		return nil, errcode.New(errcode.TasksTaskNotRunning, "the team task is not active and cannot be stopped")
	}
	if rec.LastSeq != expectedRevision {
		return nil, revisionConflict(rec.LastSeq)
	}
	return target, nil
}

// stopTaskAtRevision appends the stop event at the caller's revision and then
// settles the subtree and sessions.
func (s *teamTaskService) stopTaskAtRevision(ctx context.Context, teamID string, target *vendorstore.TaskRecord, expectedRevision int64, reason string) error {
	payload, err := controlReasonPayload(reason)
	if err != nil {
		return err
	}
	evID, err := s.ids.NewID()
	if err != nil {
		return errcode.Wrap(errcode.Internal, "generate stop event ID", err)
	}
	ev := &vendorstore.AppendTeamEventInput{
		EventID: evID, TaskID: target.TaskID, EventType: vendorstore.EventTaskEnded,
		Outcome: string(vendorstore.TaskStateStopped), FailureCode: stopFailureCode,
		ProtectedPayload: payload,
	}
	// One append at the caller's revision: a user control is an explicit CAS,
	// so a concurrent mutation is a conflict, never a silent retry.
	if _, appendErr := s.store.AppendTeamEvent(ctx, teamID, expectedRevision, ev); appendErr != nil {
		return stopAppendError(ctx, s.store, teamID, appendErr)
	}
	descSessions := s.cancelSubtreeDescendantsByTeam(ctx, teamID, target.TaskID, payload)
	sessions := make([]string, 0, 1+len(descSessions))
	if target.SessionID != "" {
		sessions = append(sessions, target.SessionID)
	}
	sessions = append(sessions, descSessions...)
	s.closeCancelledSessions(ctx, sessions)
	return nil
}

// stopAppendError maps one failed stop append: a sequence conflict is a typed
// stale-revision refusal that names the team's current revision.
func stopAppendError(ctx context.Context, store *vendorstore.Store, teamID string, appendErr error) error {
	if !errors.Is(appendErr, vendorstore.ErrSequenceConflict) {
		return boundaryError("append the stop event", appendErr)
	}
	rec, _, snapErr := store.TeamSnapshot(ctx, teamID)
	if snapErr != nil {
		return boundaryError("re-read the team after a revision conflict", appendErr)
	}
	return revisionConflict(rec.LastSeq)
}
