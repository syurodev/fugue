package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// stoppedSession returns the record of a session that has no live process, or
// nil when it runs, is unknown or cannot be read.
func (s *VendorService) stoppedSession(ctx context.Context, sessionID string) *vendorstore.Session {
	if s.sessions.actor(sessionID) != nil {
		return nil
	}
	info, err := s.store.Snapshot(ctx, sessionID)
	if err != nil || !isStoppedState(info.State) {
		return nil
	}
	return &info
}

// resumeForSend is the resume half of a Send on a stopped session. Send is an
// explicit user action, so it resumes the vendor's own conversation and then
// the prompt is delivered; typing alone never reaches here (vendor-runtime
// §10.1). It runs inside the Send command, so the command_id covers both steps:
// a retry attaches to the same operation and neither resumes nor sends twice.
// It does nothing for a live session. Any refusal (stop_unproved, no handle,
// capacity, missing directory) leaves the session stopped and the prompt unsent.
// A team member session keeps following orchestration and never resumes here.
func (s *VendorService) resumeForSend(ctx context.Context, sessionID string) error {
	info := s.stoppedSession(ctx, sessionID)
	if info == nil {
		return nil
	}
	if isTeamSubTaskRole(info.Role) {
		return errcode.New(errcode.VendorSessionState, "the vendor session is stopped; resume it to continue")
	}
	return s.resumeStopped(ctx, info, VendorProfile{})
}
