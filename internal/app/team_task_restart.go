package app

import (
	"context"
	"errors"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// RestartByUser applies the local user's restart to one stopped or failed task
// (host-api §5.3): the source is superseded and a fresh attempt (<root>~r<n>,
// attempt incremented, retry_of linked, identical sealed spec) is queued and
// handed to the dispatcher. The caller's expected revision gates the write and
// the retry model's attempt cap applies unchanged.
func (s *teamTaskService) RestartByUser(ctx context.Context, teamID, taskID string, expectedRevision int64, reason string) (string, error) {
	target, maxAgents, err := s.resolveRestartTarget(ctx, teamID, taskID, expectedRevision)
	if err != nil {
		return "", err
	}
	newID, err := s.restartTaskAttempt(ctx, teamID, target, maxAgents, expectedRevision, reason)
	if err != nil {
		return "", err
	}
	s.dispatchAfterChange(ctx, teamID)
	return newID, nil
}

// resolveRestartTarget reads the team and validates the restart's target and
// the caller's expected revision; it also resolves the §11 agent cap so the
// store transaction enforces it atomically.
func (s *teamTaskService) resolveRestartTarget(ctx context.Context, teamID, taskID string, expectedRevision int64) (*vendorstore.TaskRecord, int, error) {
	rec, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		if errors.Is(err, vendorstore.ErrTeamNotFound) {
			return nil, 0, errcode.New(errcode.TasksTeamNotFound, "the team does not exist")
		}
		return nil, 0, boundaryError("read the team", err)
	}
	if rec.State != vendorstore.TeamStateActive {
		return nil, 0, errcode.New(errcode.TasksTeamEnded, "the team is not active")
	}
	target, ok := findTask(tasks, taskID)
	if !ok {
		return nil, 0, errcode.New(errcode.TasksTaskNotFound, "the team task does not exist in this team")
	}
	if target.State != vendorstore.TaskStateStopped && target.State != vendorstore.TaskStateFailed {
		return nil, 0, errcode.New(errcode.TasksTaskNotRestartable, "the team task is not stopped or failed and cannot be restarted")
	}
	// A user restart is not bound by MaxTaskRetries (FUG-28): the automatic
	// retries may be exhausted and the user still restarts, up to the generous
	// manual ceiling.
	if target.Attempt >= 1+vendorstore.MaxManualRestarts {
		return nil, 0, errcode.New(errcode.FailedPrecondition, "restart limit reached; this task cannot be restarted again")
	}
	if rec.LastSeq != expectedRevision {
		return nil, 0, revisionConflict(rec.LastSeq)
	}
	return target, resolveTeamAgentCap(ctx, s.store, s.teamsCfg, &rec), nil
}

// restartTaskAttempt supersedes the source and queues the fresh attempt in one
// store transaction at the caller's revision.
func (s *teamTaskService) restartTaskAttempt(ctx context.Context, teamID string, target *vendorstore.TaskRecord, maxAgents int, expectedRevision int64, reason string) (string, error) {
	payload, err := controlReasonPayload(reason)
	if err != nil {
		return "", err
	}
	supID, err := s.ids.NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "generate superseded event ID", err)
	}
	creID, err := s.ids.NewID()
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "generate restart created event ID", err)
	}
	res, retryErr := s.store.RestartTask(ctx, teamID, target.TaskID, &vendorstore.TaskRetryInput{
		ExpectedSeq:       expectedRevision,
		SupersededEventID: supID,
		CreatedEventID:    creID,
		SupersededPayload: payload,
		MaxTeamAgents:     maxAgents,
		UserRestart:       true,
	})
	if retryErr != nil {
		return "", restartAppendError(ctx, s.store, teamID, retryErr)
	}
	return res.NewTask.TaskID, nil
}

// restartAppendError maps one failed restart transaction: a sequence conflict
// is a typed stale-revision refusal that names the team's current revision,
// and an exhausted attempt cap or an existing retry child is a typed refusal.
func restartAppendError(ctx context.Context, store *vendorstore.Store, teamID string, retryErr error) error {
	switch {
	case errors.Is(retryErr, vendorstore.ErrSequenceConflict):
		rec, _, snapErr := store.TeamSnapshot(ctx, teamID)
		if snapErr != nil {
			return boundaryError("re-read the team after a revision conflict", retryErr)
		}
		return revisionConflict(rec.LastSeq)
	case errors.Is(retryErr, vendorstore.ErrTaskExists):
		return errcode.New(errcode.TasksTaskNotRestartable, "the team task already has a retry attempt")
	case errors.Is(retryErr, vendorstore.ErrTeamAgentCapReached):
		return errcode.New(errcode.FailedPrecondition, "team agent cap reached; raise the team's capacity before restarting")
	case errors.Is(retryErr, vendorstore.ErrRetryLimitReached):
		return errcode.New(errcode.FailedPrecondition, "restart limit reached; this task cannot be restarted again")
	default:
		return boundaryError("restart the task", retryErr)
	}
}
