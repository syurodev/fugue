package app

import (
	"context"
	"encoding/json"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// decideFollowUpMode picks the path of §5.5. The same agent resumes when its
// session can resume (an id, a vendor that can, a stop proof), its account is
// still enabled and its worktree directory is there and clean; any missing
// condition gives a fresh agent and the code of the first one missing.
func (s *teamTaskService) decideFollowUpMode(ctx context.Context, fc *followUpContext) (mode, reason, wtPath string) {
	fresh := func(code string) (string, string, string) { return vendorstore.FollowUpFresh, code, "" }
	old := fc.target
	if old.SessionID == "" || s.sessions == nil {
		return fresh(freshNoHandle)
	}
	info, err := s.store.Snapshot(ctx, old.SessionID)
	if err != nil {
		return fresh(freshNoHandle)
	}
	if !isStoppedState(info.State) {
		return fresh(freshSessionActive)
	}
	switch s.sessions.ResumeBlock(ctx, &info) {
	case resumeBlockNoHandle:
		return fresh(freshNoHandle)
	case resumeBlockVendorCannot:
		return fresh(freshVendorCannot)
	case resumeBlockStopUnproved:
		return fresh(freshStopUnproved)
	}
	if s.accounts != nil {
		if _, ok := s.accounts.AccountHomeFor(info.Vendor, info.AccountID); !ok {
			return fresh(freshAccountGone)
		}
	}
	dir, code := s.reusableWorktree(ctx, &fc.team, old)
	if code != "" {
		return fresh(code)
	}
	return vendorstore.FollowUpResumed, "", dir
}

// reusableWorktree returns the worktree directory of the old task when it
// still exists and is clean, or the fresh code that says why not.
func (s *teamTaskService) reusableWorktree(ctx context.Context, rec *vendorstore.TeamRecord, old *vendorstore.TaskRecord) (string, string) {
	if s.git == nil || s.roots == nil {
		return "", freshWorktreeMiss
	}
	dir, err := s.taskWorktreeDir(ctx, rec, old)
	if err != nil {
		return "", freshWorktreeMiss
	}
	st, err := s.git.WorktreeStatus(ctx, dir)
	if err != nil {
		return "", freshWorktreeMiss
	}
	if st.Dirty {
		return "", freshWorktreeDirty
	}
	return dir, ""
}

// followUpChainRoot walks follow_up_of from a task to the task without one.
func followUpChainRoot(tasks []vendorstore.TaskRecord, taskID string) string {
	byID := make(map[string]*vendorstore.TaskRecord, len(tasks))
	for i := range tasks {
		byID[tasks[i].TaskID] = &tasks[i]
	}
	cur := taskID
	for range len(tasks) + 1 {
		t, ok := byID[cur]
		if !ok || t.FollowUpOf == "" {
			return cur
		}
		cur = t.FollowUpOf
	}
	return cur
}

// followUpChainLimit is the follow-ups an agent may start in the chain of
// taskID: the default, or the limit a user-approved amend set for the chain.
func (s *teamTaskService) followUpChainLimit(ctx context.Context, rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord, taskID string) int {
	limit := defaultFollowUpChainLimit
	root := followUpChainRoot(tasks, taskID)
	for _, l := range amendedFollowUpLimits(ctx, s.store, rec.TeamID) {
		if l.TaskID == root && l.Limit > limit {
			limit = l.Limit
		}
	}
	return limit
}

// followUpLimitEdit is one amend entry that raises the follow-up limit of a
// chain; task_id names any task of the chain (§5.5, §11).
type followUpLimitEdit struct {
	TaskID string `json:"task_id"`
	Limit  int    `json:"limit"`
}

// amendedFollowUpLimits reads the follow-up limits every approved amend of
// the team sealed, with the chain root as TaskID.
func amendedFollowUpLimits(ctx context.Context, store *vendorstore.Store, teamID string) []followUpLimitEdit {
	if store == nil {
		return nil
	}
	events, err := store.TeamEventsSince(ctx, teamID, 0, teamEventScanLimit)
	if err != nil {
		return nil
	}
	var out []followUpLimitEdit
	for i := range events {
		if events[i].EventType != vendorstore.EventTeamAmended {
			continue
		}
		raw, openErr := store.OpenTeamEventPayload(ctx, teamID, events[i].Sequence)
		if openErr != nil {
			continue
		}
		var payload teamAmendPayload
		if json.Unmarshal(raw, &payload) == nil {
			out = append(out, payload.FollowUpLimits...)
		}
	}
	return out
}

// validateFollowUpLimitEdits checks the shape of the limits an amend asks for.
func validateFollowUpLimitEdits(edits []followUpLimitEdit) error {
	if len(edits) > teamAmendTaskLimit {
		return errcode.New(errcode.InvalidArgument, "an amendment carries at most 64 follow-up limits")
	}
	for i := range edits {
		if edits[i].TaskID == "" {
			return errcode.New(errcode.InvalidArgument, "the follow-up limit names a task")
		}
		if edits[i].Limit <= defaultFollowUpChainLimit || edits[i].Limit > maxFollowUpChainLimit {
			return errcode.New(errcode.InvalidArgument, fmt.Sprintf("a follow-up limit is %d..%d", defaultFollowUpChainLimit+1, maxFollowUpChainLimit))
		}
	}
	return nil
}

// normalizeFollowUpLimits names each limit by its chain root and requires the
// task to exist in the team.
func normalizeFollowUpLimits(edits []followUpLimitEdit, tasks []vendorstore.TaskRecord) ([]followUpLimitEdit, error) {
	out := make([]followUpLimitEdit, 0, len(edits))
	for i := range edits {
		if _, ok := findTask(tasks, edits[i].TaskID); !ok {
			return nil, errcode.New(errcode.NotFound, "the follow-up limit names a task the team does not have")
		}
		out = append(out, followUpLimitEdit{TaskID: followUpChainRoot(tasks, edits[i].TaskID), Limit: edits[i].Limit})
	}
	return out, nil
}
