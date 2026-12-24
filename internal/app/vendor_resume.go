package app

import (
	"context"
	"fmt"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// Refusal messages of a resume (vendor-runtime §10.1). They are fixed text:
// nothing from the vendor or the filesystem is copied in.
const (
	msgResumeNotStopped  = "The session is still active; only a stopped session can be resumed."
	msgResumeNoHandle    = "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session."
	msgResumeNoVendorCap = "This vendor cannot resume a session. Start a new session."
	msgResumeProofUnk    = "The previous process may still be running on this conversation. Restart the Fugue host, then resume."
	msgResumeCwdMissing  = "The working directory of this session no longer exists. Restore it or start a new session."
)

// Resume block codes, in the order the host reports them when several
// conditions are missing (host-api v0.29 resume_block).
const (
	resumeBlockNoHandle     = "no_handle"
	resumeBlockVendorCannot = "vendor_cannot"
	resumeBlockStopUnproved = "stop_unproved"
)

// resumeBlockCode names the first reason a stored session cannot continue in
// a new process, judged from its record and its vendor's capability alone: an
// id to resume, a vendor that can, and a previous process known to be stopped.
// Empty means none. The Resumable flag, the resume_block field and Resume all
// read it, so the button, the explanation and the refusal agree (vendor-runtime §10.1).
func (m *VendorSessions) resumeBlockCode(ctx context.Context, info *vendorstore.Session) string {
	switch {
	case info.ResumeHandle == "":
		return resumeBlockNoHandle
	case !m.vendorSupportsResume(ctx, info.Vendor):
		return resumeBlockVendorCannot
	case m.StopUnproved(info):
		return resumeBlockStopUnproved
	}
	return ""
}

// StopUnproved reports whether the process of a stopped session may still run:
// its stop is recorded unknown, or it was left detached by a crash and startup
// could not reap it. A detached row cannot record unknown, so the second case is
// held in memory and rebuilt on every start.
func (m *VendorSessions) StopUnproved(info *vendorstore.Session) bool {
	if info.StopProof == vendorstore.StopUnknown {
		return true
	}
	if info.State != vendorstore.StateDetached {
		return false
	}
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.unreaped[info.ID]
}

func (m *VendorSessions) holdUnreaped(sessionIDs []string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, id := range sessionIDs {
		m.unreaped[id] = true
	}
}

// resumeBlockError is the refusal for a block code. It is the session-state
// code with fixed text, never text from a vendor.
func resumeBlockError(code string) error {
	switch code {
	case "":
		return nil
	case resumeBlockNoHandle:
		return errcode.NewUser(errcode.VendorSessionState, msgResumeNoHandle)
	case resumeBlockVendorCannot:
		return errcode.NewUser(errcode.VendorSessionState, msgResumeNoVendorCap)
	default:
		return errcode.NewUser(errcode.VendorSessionState, msgResumeProofUnk)
	}
}

// Resumable reports whether the host could resume the session now, apart from
// the vault, the working directory and the session cap, which only the call checks.
func (m *VendorSessions) Resumable(ctx context.Context, info *vendorstore.Session) bool {
	return m.resumeBlockCode(ctx, info) == ""
}

// ResumeBlock is the resume_block of a session: empty unless it is stopped and
// cannot resume.
func (m *VendorSessions) ResumeBlock(ctx context.Context, info *vendorstore.Session) string {
	if !isStoppedState(info.State) {
		return ""
	}
	return m.resumeBlockCode(ctx, info)
}

func isStoppedState(state string) bool {
	return state == vendorstore.StateDetached || state == vendorstore.StateClosed
}

// resumeRefusal adds the state check: only a stopped session resumes.
func (m *VendorSessions) resumeRefusal(ctx context.Context, info *vendorstore.Session) error {
	if !isStoppedState(info.State) {
		return errcode.NewUser(errcode.VendorSessionState, msgResumeNotStopped)
	}
	return resumeBlockError(m.resumeBlockCode(ctx, info))
}

// resumeCwdError turns a missing workspace root into the resume refusal.
func resumeCwdError(err error) error {
	if errcode.CodeOf(err) == errcode.WorkspaceRootMissing {
		return errcode.NewUser(errcode.VendorSessionState, msgResumeCwdMissing)
	}
	return err
}

// resumeSubagentLimit bounds the stored subagents a resume hands the adapter;
// it matches what the adapter keeps for a later resume.
const resumeSubagentLimit = 128

// storedSubagents reads the session's stored Subagent items for the resume
// spec. Reading them is best effort: without them only the frames of a
// subagent resumed after this restart are lost, as before, so a failure is
// logged and never blocks the resume (FUG-333).
func (m *VendorSessions) storedSubagents(ctx context.Context, sessionID string) []transcript.Item {
	items, err := m.deps.Transcripts.SubagentItems(ctx, sessionID, resumeSubagentLimit)
	if err != nil {
		m.deps.Logger.WarnContext(ctx, "resume: the stored subagents could not be read",
			"session_id", sessionID, "code", errcode.CodeOf(err))
		return nil
	}
	return items
}

// subagentTurnIDs lists the turns the stored subagents belong to.
func subagentTurnIDs(items []transcript.Item) []string {
	turns := make([]string, 0, len(items))
	for i := range items {
		turns = append(turns, items[i].TurnID)
	}
	return turns
}

// CloseByUser is the user's close: it stops a live session as Close does and
// closes a stopped one that has no actor. The team paths keep calling Close,
// which leaves a detached session detached (team wake resumes only those).
//
// A close racing a resume needs no lock: both write with the expected
// sequence they read, so the loser fails with a sequence conflict and the row
// is not changed by it.
func (m *VendorSessions) CloseByUser(ctx context.Context, sessionID string, reason vendor.CloseReason) error {
	if m.actor(sessionID) != nil {
		return m.Close(ctx, sessionID, reason)
	}
	return m.closeStopped(ctx, sessionID, reason)
}

// closeStopped closes a session that has no live actor because its process is
// already gone (detached after a host restart or an actor failure). The
// transcript and the stored resume id stay, so a later Resume works. The stop
// is recorded proved only when the recorded process is confirmed gone (reaped
// now, or none recorded); otherwise it is recorded unknown, so startup reaps it
// again and Resume is refused until then. A session that is not stopped has no
// actor only by a race with its start, so it is reported as not found; a closed
// one stays as it is.
func (m *VendorSessions) closeStopped(ctx context.Context, sessionID string, reason vendor.CloseReason) error {
	info, err := m.deps.Store.Snapshot(ctx, sessionID)
	if err != nil {
		return safeActorError(err)
	}
	switch info.State {
	case vendorstore.StateClosed:
		return nil
	case vendorstore.StateDetached:
	default:
		return vendorstore.ErrSessionNotFound
	}
	// No actor owns the topic of a stopped session, so make sure it exists
	// (registering is idempotent) before anything is written.
	if err = m.deps.Transcripts.RegisterSession(sessionID); err != nil {
		return safeActorError(err)
	}
	proof := vendorstore.StopUnknown
	identity := vendorstore.ProcessIdentity{SessionID: sessionID, PID: info.ProcessPID, StartToken: info.ProcessStartToken, ScopeUnit: info.ProcessScopeUnit}
	if reapOneLeftoverProcess(ctx, &identity, &HostDeps{Clock: m.deps.Clock}) {
		proof = vendorstore.StopProved
	}
	sequence := info.LastSequence
	write := func(ctx context.Context, event *vendorstore.Event) error {
		next, appendErr := m.deps.Store.Append(ctx, sessionID, sequence, event)
		if appendErr != nil {
			return fmt.Errorf("append to the stopped session: %w", appendErr)
		}
		sequence = next
		if publishErr := m.deps.Transcripts.PublishCommittedEvent(context.WithoutCancel(ctx), sessionID, next); publishErr != nil {
			return fmt.Errorf("publish for the stopped session: %w", publishErr)
		}
		return nil
	}
	// A detached session whose process went without a settle (a host crash, or
	// a build that had none) is settled now: a closed one takes no more writes.
	if err := m.settleLostRuns(ctx, sessionID, write); err != nil {
		return safeActorError(err)
	}
	if err := write(ctx, &vendorstore.Event{
		Type: vendorstore.VendorSessionClosed, State: vendorstore.StateClosed, CloseReason: string(reason), StopProof: proof,
	}); err != nil {
		return safeActorError(err)
	}
	return nil
}
