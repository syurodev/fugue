package app

import (
	"math"

	"github.com/syurodev/fugue/internal/vendorstore"
)

func summarizeTeam(rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord) TeamSummaryView {
	var running, asking, failed int
	for i := range tasks {
		switch tasks[i].State {
		case vendorstore.TaskStateStarting, vendorstore.TaskStateRunning,
			vendorstore.TaskStateChecking, vendorstore.TaskStateReview, vendorstore.TaskStateIntegrating:
			running++
		case vendorstore.TaskStateAsking:
			asking++
		case vendorstore.TaskStateFailed:
			failed++
		case vendorstore.TaskStateQueued, vendorstore.TaskStateDone,
			vendorstore.TaskStateStopped, vendorstore.TaskStateCancelled, vendorstore.TaskStateUnknown:
		}
	}
	return TeamSummaryView{
		TeamID:        rec.TeamID,
		WorkspaceID:   rec.WorkspaceID,
		SessionID:     rec.SessionID,
		State:         string(rec.State),
		WaitingReason: rec.WaitingReason,
		TaskCount:     clampUint32(rec.TaskCount),
		RunningCount:  clampUint32(running),
		AskingCount:   clampUint32(asking),
		FailedCount:   clampUint32(failed),
		LastSeq:       rec.LastSeq,
		CreatedAt:     rec.CreatedAt,
		UpdatedAt:     rec.UpdatedAt,
		EndedAt:       rec.EndedAt,
	}
}

func clampUint32(n int) uint32 {
	if n <= 0 {
		return 0
	}
	if n > math.MaxUint32 {
		return math.MaxUint32
	}
	return uint32(n)
}
